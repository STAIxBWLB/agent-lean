//! The server: one per user and `alean` version, at most `max_engines` engine children.

use std::{
    collections::HashMap,
    fs,
    io::{self, BufReader, Write},
    os::unix::{
        fs::{FileTypeExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use lean_engine::{Context, PinTable};

use crate::{
    engine::{Called, Engine},
    mem,
    peercred::{effective_uid, peer_uid},
    proto::{Control, EngineInfo, MAX_REQUEST, Op, Reply, Request, VERSION, line, read_line},
    runtime::{Paths, ensure_dir},
};

/// Limits and the engine to run. `Config::new` gives the defaults of the contract.
#[derive(Debug, Clone)]
pub struct Config {
    pub paths: Paths,
    pub table: PinTable,
    /// Where the engine is searched; `cwd` is replaced by each root.
    pub ctx: Context,
    pub max_engines: usize,
    /// An engine whose resident memory goes above this after a reply is stopped and
    /// its root declined for the rest of the server's life.
    pub ceiling_bytes: u64,
    pub idle_exit: Duration,
    pub max_clients: usize,
    /// Startup handshake and one call.
    pub engine_timeout: Duration,
}

impl Config {
    pub fn new(paths: Paths, table: PinTable, ctx: Context) -> Self {
        Config {
            paths,
            table,
            ctx,
            max_engines: 1,
            ceiling_bytes: 512 * 1024 * 1024,
            idle_exit: Duration::from_secs(300),
            max_clients: 8,
            engine_timeout: Duration::from_secs(30),
        }
    }
}

/// How `run` ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// Stopped by `serve stop` or after `idle_exit` without a request.
    Served,
    /// Another server holds the lock.
    AlreadyRunning,
}

enum Slot {
    Starting,
    Warm(Arc<Engine>),
}

struct Entry {
    slot: Slot,
    busy: usize,
    last_used: Instant,
}

#[derive(Default)]
struct State {
    engines: HashMap<PathBuf, Entry>,
    /// Requests seen per root without an engine: the second one starts it.
    seen: HashMap<PathBuf, u32>,
    /// Roots stopped over the memory ceiling or whose engine cannot start.
    declined: HashMap<PathBuf, &'static str>,
    /// Engines taken out of `engines` that have not exited yet; they still count.
    stopping: usize,
}

/// Every engine child that has not been reaped, whatever its slot: starting, warm,
/// evicted or retired. Shutdown ends all of them before the lock is released.
#[derive(Default)]
struct Live {
    closed: bool,
    engines: Vec<Arc<Engine>>,
}

struct Shared {
    cfg: Config,
    state: Mutex<State>,
    live: Mutex<Live>,
    stop: AtomicBool,
    /// Open connections, queries or control.
    clients: AtomicUsize,
    /// Queries being served; `status` and `stop` do not take one.
    queries: AtomicUsize,
    last_request: Mutex<Instant>,
}

/// Connections beyond the query limit kept open for `status` and `stop`.
const CONTROL_HEADROOM: usize = 4;

/// Track a new child. `false` when the server is shutting down: the caller ends it.
fn register(sh: &Shared, e: &Arc<Engine>) -> bool {
    let mut live = sh.live.lock().unwrap();
    if live.closed {
        return false;
    }
    live.engines.push(Arc::clone(e));
    true
}

/// Stop and reap an engine, then forget it.
fn retire(sh: &Shared, e: &Arc<Engine>, grace: Duration) {
    e.stop(grace);
    sh.live
        .lock()
        .unwrap()
        .engines
        .retain(|x| !Arc::ptr_eq(x, e));
}

/// Run the server in this thread until it is stopped or idle. Returns
/// `Ended::AlreadyRunning` at once when another server holds the lock.
pub fn run(cfg: Config) -> io::Result<Ended> {
    ensure_dir(&cfg.paths.dir)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&cfg.paths.lock)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(Ended::AlreadyRunning),
        Err(fs::TryLockError::Error(e)) => return Err(e),
    }
    // Only the lock holder removes an old socket and binds a new one.
    match fs::symlink_metadata(&cfg.paths.socket) {
        Ok(m) if m.file_type().is_socket() => fs::remove_file(&cfg.paths.socket)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} is not a socket", cfg.paths.socket.display()),
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(&cfg.paths.socket)?;
    // The directory is private, so nobody reaches the socket before its mode is set.
    fs::set_permissions(&cfg.paths.socket, fs::Permissions::from_mode(0o600))?;

    let shared = Arc::new(Shared {
        cfg,
        state: Mutex::new(State::default()),
        live: Mutex::new(Live::default()),
        stop: AtomicBool::new(false),
        clients: AtomicUsize::new(0),
        queries: AtomicUsize::new(0),
        last_request: Mutex::new(Instant::now()),
    });
    let idle = Arc::clone(&shared);
    std::thread::spawn(move || idle_watch(&idle));

    let uid = effective_uid();
    for conn in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = conn else { continue };
        // Another user's connection is closed without a word.
        if peer_uid(&stream).ok() != Some(uid) {
            continue;
        }
        // The query limit is checked per query; this bounds threads and leaves room for
        // `status` and `stop` while every query slot is taken.
        if shared.clients.fetch_add(1, Ordering::SeqCst)
            >= shared.cfg.max_clients + CONTROL_HEADROOM
        {
            shared.clients.fetch_sub(1, Ordering::SeqCst);
            let mut s = stream;
            let _ = s.write_all(&line(&Reply::declined("busy")));
            continue;
        }
        let sh = Arc::clone(&shared);
        std::thread::spawn(move || {
            let _ = serve_client(&sh, stream);
            sh.clients.fetch_sub(1, Ordering::SeqCst);
        });
    }
    // Remove the socket while still holding the lock, then end every engine child,
    // starting, warm, evicted or retired, before the lock is released.
    let _ = fs::remove_file(&shared.cfg.paths.socket);
    shared.state.lock().unwrap().engines.clear();
    let engines = {
        let mut live = shared.live.lock().unwrap();
        live.closed = true;
        std::mem::take(&mut live.engines)
    };
    for e in engines {
        e.shutdown(Duration::from_secs(2));
    }
    drop(lock);
    Ok(Ended::Served)
}

/// Wake the accept loop so it sees the stop flag.
fn wake(sh: &Shared) {
    let _ = UnixStream::connect(&sh.cfg.paths.socket);
}

fn idle_watch(sh: &Shared) {
    let tick = (sh.cfg.idle_exit / 10).clamp(Duration::from_millis(10), Duration::from_secs(1));
    loop {
        std::thread::sleep(tick);
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        let quiet = sh.last_request.lock().unwrap().elapsed() >= sh.cfg.idle_exit;
        if quiet && sh.clients.load(Ordering::SeqCst) == 0 {
            sh.stop.store(true, Ordering::SeqCst);
            wake(sh);
            return;
        }
    }
}

fn serve_client(sh: &Arc<Shared>, stream: UnixStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut r = BufReader::new(&stream);
    let l = match read_line(&mut r, MAX_REQUEST) {
        Ok(Some(l)) => l,
        Ok(None) => return Ok(()),
        Err(_) => return (&stream).write_all(&line(&Reply::declined("bad-request"))),
    };
    if let Ok(c) = serde_json::from_slice::<Control>(&l) {
        let reply = match c.op {
            _ if c.v != VERSION => Reply::declined("bad-request"),
            Op::Status => status(sh),
            Op::Stop => Reply::Stopping { v: VERSION },
        };
        let sent = (&stream).write_all(&line(&reply));
        // The reply goes out before the server starts to exit.
        if c.v == VERSION && c.op == Op::Stop {
            sh.stop.store(true, Ordering::SeqCst);
            wake(sh);
        }
        return sent;
    }
    if sh.queries.fetch_add(1, Ordering::SeqCst) >= sh.cfg.max_clients {
        sh.queries.fetch_sub(1, Ordering::SeqCst);
        return (&stream).write_all(&line(&Reply::declined("busy")));
    }
    let reply = handle(sh, &l);
    sh.queries.fetch_sub(1, Ordering::SeqCst);
    (&stream).write_all(&line(&reply))
}

fn handle(sh: &Arc<Shared>, l: &[u8]) -> Reply {
    let Ok(req) = serde_json::from_slice::<Request>(l) else {
        return Reply::declined("bad-request");
    };
    *sh.last_request.lock().unwrap() = Instant::now();
    if req.v != VERSION
        || req.symbol.is_empty()
        || req.symbol.len() > 4096
        || req.symbol.chars().any(char::is_control)
    {
        return Reply::declined("bad-request");
    }
    let root = Path::new(&req.root);
    if !root.is_absolute() {
        return Reply::declined("bad-request");
    }
    let Ok(root) = fs::canonicalize(root) else {
        return Reply::declined("bad-root");
    };
    // The engine is given the root as a JSON string, which cannot carry other bytes.
    if root.to_str().is_none() || !root.is_dir() {
        return Reply::declined("bad-root");
    }
    query(sh, root, &req)
}

fn status(sh: &Shared) -> Reply {
    let st = sh.state.lock().unwrap();
    let mut engines: Vec<EngineInfo> = st
        .engines
        .iter()
        .map(|(root, e)| {
            let (state, rss) = match &e.slot {
                Slot::Starting => ("starting", None),
                Slot::Warm(en) => ("warm", mem::rss(en.pid())),
            };
            EngineInfo {
                root: root.display().to_string(),
                state: state.into(),
                rss_bytes: rss,
                idle_s: e.last_used.elapsed().as_secs(),
            }
        })
        .collect();
    engines.extend(st.declined.keys().map(|root| EngineInfo {
        root: root.display().to_string(),
        state: "declined".into(),
        rss_bytes: None,
        idle_s: 0,
    }));
    engines.sort_by(|a, b| a.root.cmp(&b.root));
    Reply::Status {
        v: VERSION,
        pid: std::process::id(),
        engines,
    }
}

fn query(sh: &Arc<Shared>, root: PathBuf, req: &Request) -> Reply {
    let engine = {
        let mut st = sh.state.lock().unwrap();
        if let Some(why) = st.declined.get(&root) {
            return Reply::declined(why);
        }
        match st.engines.get_mut(&root) {
            Some(Entry {
                slot: Slot::Warm(e),
                busy,
                last_used,
            }) => {
                *busy += 1;
                *last_used = Instant::now();
                Arc::clone(e)
            }
            Some(Entry {
                slot: Slot::Starting,
                ..
            }) => return Reply::Cold { v: VERSION },
            None => {
                let seen = st.seen.entry(root.clone()).or_insert(0);
                *seen += 1;
                if *seen >= 2 {
                    begin_start(sh, &mut st, root);
                }
                return Reply::Cold { v: VERSION };
            }
        }
    };
    let called = engine.call(req.verb.tool(), &root, &req.symbol, sh.cfg.engine_timeout);
    let broken = matches!(called, Called::Broken(_));
    // Every reply that leaves the engine running is followed by a memory reading: a
    // refused or oversized query can grow the engine as much as an answer.
    let over = !broken && mem::rss(engine.pid()).is_some_and(|r| r > sh.cfg.ceiling_bytes);
    let retiring = {
        let mut st = sh.state.lock().unwrap();
        if over {
            st.declined.insert(root.clone(), "memory");
        }
        // Touch only this engine's slot: it may have been replaced meanwhile.
        let ours = match st.engines.get_mut(&root) {
            Some(Entry {
                slot: Slot::Warm(e),
                busy,
                ..
            }) if Arc::ptr_eq(e, &engine) => {
                *busy -= 1;
                true
            }
            _ => false,
        };
        if (over || broken) && ours {
            st.engines.remove(&root);
            st.seen.remove(&root);
            st.stopping += 1;
            true
        } else {
            false
        }
    };
    if retiring {
        let sh2 = Arc::clone(sh);
        let e = Arc::clone(&engine);
        std::thread::spawn(move || {
            retire(&sh2, &e, Duration::from_secs(2));
            sh2.state.lock().unwrap().stopping -= 1;
        });
    }
    match called {
        // The client gets its answer even when the engine is stopped for memory.
        Called::Answer(text) => Reply::Answer { v: VERSION, text },
        Called::Refused => Reply::declined("engine-refused"),
        Called::TooLarge => Reply::declined("too-large"),
        Called::Broken(why) => Reply::declined(why),
    }
}

/// Claim a slot for `root` and start its engine in the background. With no free slot the
/// least recently used idle engine is stopped first; when every engine is busy nothing
/// starts and the next request tries again.
fn begin_start(sh: &Arc<Shared>, st: &mut State, root: PathBuf) {
    let mut evict = None;
    if st.engines.len() + st.stopping >= sh.cfg.max_engines {
        let lru = st
            .engines
            .iter()
            .filter(|(_, e)| e.busy == 0 && matches!(e.slot, Slot::Warm(_)))
            .min_by_key(|(_, e)| e.last_used)
            .map(|(r, _)| r.clone());
        // Nothing idle to stop, or an engine is still exiting: start nothing now.
        let Some(lru) = lru.filter(|_| st.stopping == 0) else {
            return;
        };
        if let Some(Entry {
            slot: Slot::Warm(e),
            ..
        }) = st.engines.remove(&lru)
        {
            st.seen.remove(&lru);
            evict = Some(e);
        }
    }
    st.seen.remove(&root);
    st.engines.insert(
        root.clone(),
        Entry {
            slot: Slot::Starting,
            busy: 0,
            last_used: Instant::now(),
        },
    );
    let sh = Arc::clone(sh);
    std::thread::spawn(move || {
        // The old engine is gone before the new one starts, so the count never goes over.
        if let Some(e) = evict {
            retire(&sh, &e, Duration::from_secs(2));
        }
        let started = warm_up(&sh, &root);
        let mut st = sh.state.lock().unwrap();
        let still_ours = matches!(
            st.engines.get(&root),
            Some(Entry {
                slot: Slot::Starting,
                ..
            })
        );
        match started {
            Ok(e) if still_ours && !sh.stop.load(Ordering::SeqCst) => {
                st.engines.insert(
                    root,
                    Entry {
                        slot: Slot::Warm(e),
                        busy: 0,
                        last_used: Instant::now(),
                    },
                );
            }
            Ok(e) => {
                if still_ours {
                    st.engines.remove(&root);
                }
                drop(st);
                retire(&sh, &e, Duration::ZERO);
            }
            Err(why) => {
                if still_ours {
                    st.engines.remove(&root);
                }
                // A root whose engine fails to start, index in time or stay under the
                // ceiling is not tried again for the rest of the server's life.
                // A missing engine is not remembered: `alean engine install` makes a
                // running server usable.
                if why != "shutting-down" && why != "engine-missing" {
                    st.declined.insert(root, why);
                }
            }
        }
    });
}

/// Spawn, register, handshake and index `root`. Any failure has reaped the child.
fn warm_up(sh: &Shared, root: &Path) -> Result<Arc<Engine>, &'static str> {
    let e = Arc::new(Engine::spawn(&sh.cfg.table, &sh.cfg.ctx, root)?);
    if !register(sh, &e) {
        e.stop(Duration::ZERO);
        return Err("shutting-down");
    }
    if let Err(why) = e.handshake(sh.cfg.engine_timeout) {
        retire(sh, &e, Duration::ZERO);
        return Err(why);
    }
    // Index the root now, with a fixed read-only tool, so a caller never waits for it.
    if let Called::Broken(why) = e.call("uses", root, "__alean_warmup__", sh.cfg.engine_timeout) {
        retire(sh, &e, Duration::ZERO);
        return Err(why);
    }
    if mem::rss(e.pid()).is_some_and(|r| r > sh.cfg.ceiling_bytes) {
        retire(sh, &e, Duration::from_secs(2));
        return Err("memory");
    }
    Ok(e)
}
