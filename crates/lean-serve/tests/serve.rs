//! The server with a fake engine and a test-only pin table: the start rule, the fixed tool
//! list, request checks, the memory ceiling, the engine limit, the lock and the runtime
//! directory (criteria 6 to 9).

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener, net::UnixStream},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use lean_engine::{Context, PinTable, PlatformPin};
use lean_serve::{
    Config, Ended, Paths, Reply, Request, Verb,
    client::{self, NoReply},
    server,
};
use sha2::{Digest, Sha256};

/// A short base: a Unix socket path must stay under about 100 bytes.
fn short_dir(name: &str) -> PathBuf {
    let p = PathBuf::from(format!("/tmp/als-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p.canonicalize().unwrap()
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A fake engine speaking line JSON-RPC. It logs each `tools/call` line to `calls`, makes
/// the directory `live` while it runs (and logs `overlap` when another one holds it), and
/// answers each call with a text naming the tool and, like the real tools, the direction
/// it lists: `find_referencing_symbols` the callers (`calledBy`), `find_symbol` the callees
/// (`calls`). The symbol `slow` takes half a second, `grow` holds 40 MB first, `growerr`
/// does that and then answers with an error, the warm-up never answers while `$LOG/hang`
/// exists, and every `RIPWIRE_*` variable the engine sees is logged to `env`.
const FAKE: &str = r#"#!/bin/sh
LOG="__LOG__"
if ! mkdir "$LOG/live" 2>/dev/null; then echo overlap >> "$LOG/overlap"; fi
echo $$ > "$LOG/live/pid"
echo start >> "$LOG/starts"
env | grep '^RIPWIRE_' >> "$LOG/env"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
    *'__alean_warmup__'*)
      if [ -e "$LOG/hang" ]; then sleep 30; fi
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"not found"}}\n' "$id" ;;
    *'"method":"tools/call"'*)
      printf '%s\n' "$line" >> "$LOG/calls"
      tool=$(printf '%s' "$line" | sed -n 's/.*"name":"\([a-z_]*\)".*/\1/p')
      case "$line" in *'"symbol":"slow"'*) sleep 0.5 ;; esac
      case "$line" in *'"symbol":"grow'*) GROW=$(head -c 40000000 /dev/zero | tr '\000' a) ;; esac
      case "$line" in *'"symbol":"growerr"'*)
        printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"not found"}}\n' "$id"; continue ;;
      esac
      case "$tool" in
        find_referencing_symbols) dir='calledBy=[top]' ;;
        find_symbol) dir='calls=[leaf]' ;;
        *) dir='' ;;
      esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"answer from %s%s"}]}}\n' "$id" "$tool" "${dir:+ $dir}" ;;
  esac
done
rm -rf "$LOG/live"
"#;

struct Setup {
    _tmp: Dir,
    base: PathBuf,
    log: PathBuf,
    cfg: Config,
}

fn setup(name: &str) -> Setup {
    let base = short_dir(name);
    let log = base.join("log");
    let bin = base.join("bin");
    fs::create_dir_all(&log).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let script = FAKE.replace("__LOG__", log.to_str().unwrap());
    fs::write(bin.join("ripwire"), &script).unwrap();
    fs::set_permissions(bin.join("ripwire"), fs::Permissions::from_mode(0o755)).unwrap();
    let sha: String = Sha256::digest(script.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let sha: &'static str = Box::leak(sha.into_boxed_str());
    let table = PinTable {
        version: "9.9.9",
        platforms: Box::leak(Box::new([PlatformPin {
            platform: "test-os",
            archive_sha256: "unused",
            binary_sha256: sha,
        }])),
    };
    let ctx = Context {
        data_dir: Some(base.join("data")),
        path_var: Some(bin.into_os_string()),
        cwd: base.clone(),
        platform: "test-os".into(),
    };
    let paths = Paths::new(&base.join("data"), "0.0.0-test", sha).expect("short path");
    let mut cfg = Config::new(paths, table, ctx);
    cfg.engine_timeout = Duration::from_secs(10);
    for r in ["r1", "r2", "r3"] {
        fs::create_dir_all(base.join(r)).unwrap();
    }
    Setup {
        _tmp: Dir(base.clone()),
        base,
        log,
        cfg,
    }
}

impl Setup {
    fn root(&self, r: &str) -> String {
        self.base.join(r).display().to_string()
    }

    fn start(&self) -> thread::JoinHandle<std::io::Result<Ended>> {
        let cfg = self.cfg.clone();
        let h = thread::spawn(move || server::run(cfg));
        wait_until(|| UnixStream::connect(&self.cfg.paths.socket).is_ok());
        h
    }

    fn ask(&self, root: &str, verb: Verb, symbol: &str) -> Reply {
        let req = Request {
            v: 1,
            root: root.into(),
            verb,
            symbol: symbol.into(),
        };
        client::ask(&self.cfg.paths, &req, Duration::from_secs(15)).unwrap()
    }

    /// Ask until the engine for `root` is warm and answers.
    fn warm(&self, root: &str) -> Reply {
        let mut last = None;
        wait_until(|| {
            let r = self.ask(root, Verb::Uses, "f");
            let done = matches!(r, Reply::Answer { .. });
            last = Some(r);
            done
        });
        last.unwrap()
    }

    fn raw(&self, bytes: &[u8]) -> String {
        let mut s = UnixStream::connect(&self.cfg.paths.socket).unwrap();
        let _ = s.write_all(bytes);
        let mut l = String::new();
        BufReader::new(&s).read_line(&mut l).unwrap();
        l
    }

    fn stop(&self, h: thread::JoinHandle<std::io::Result<Ended>>) {
        assert!(matches!(
            client::stop(&self.cfg.paths),
            Ok(Reply::Stopping { .. })
        ));
        assert_eq!(h.join().unwrap().unwrap(), Ended::Served);
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.log.join(name)).unwrap_or_default()
    }

    fn live(&self) -> bool {
        self.log.join("live").exists()
    }
}

fn wait_until(mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < end, "timed out");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_second_request_starts_the_engine_and_a_warm_one_answers() {
    let s = setup("start");
    let h = s.start();
    let r1 = s.root("r1");
    assert_eq!(s.ask(&r1, Verb::Uses, "f"), Reply::Cold { v: 1 });
    // Only noted: no engine for a single query.
    thread::sleep(Duration::from_millis(200));
    assert_eq!(s.file("starts"), "");
    assert_eq!(s.ask(&r1, Verb::Uses, "f"), Reply::Cold { v: 1 });
    let Reply::Answer { text, .. } = s.warm(&r1) else {
        unreachable!()
    };
    assert_eq!(text, "answer from uses");
    assert_eq!(s.file("starts").lines().count(), 1);
    let Ok(Reply::Status { engines, .. }) = client::status(&s.cfg.paths) else {
        panic!()
    };
    assert_eq!(engines.len(), 1);
    assert_eq!(engines[0].state, "warm");
    assert!(engines[0].rss_bytes.is_some());
    s.stop(h);
    assert!(!s.cfg.paths.socket.exists());
    wait_until(|| !s.live());
}

#[test]
fn verbs_reach_only_the_four_fixed_tools() {
    let s = setup("tools");
    let h = s.start();
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    s.warm(&r1);
    for (verb, tool) in [
        (Verb::Uses, "uses"),
        (Verb::Slice, "slice"),
        (Verb::Callers, "find_referencing_symbols calledBy=[top]"),
        (Verb::Callees, "find_symbol calls=[leaf]"),
    ] {
        assert_eq!(
            s.ask(&r1, verb, "f"),
            Reply::Answer {
                v: 1,
                text: format!("answer from {tool}")
            }
        );
    }
    // An unknown verb, a named tool and an extra field are refused before any engine call.
    let root = serde_json::to_string(&r1).unwrap();
    for bad in [
        format!(r#"{{"v":1,"root":{root},"verb":"replace_symbol_body","symbol":"f"}}"#),
        format!(
            r#"{{"v":1,"root":{root},"verb":"uses","symbol":"f","tool":"replace_symbol_body"}}"#
        ),
        format!(
            r#"{{"v":1,"root":{root},"verb":"uses","symbol":"f","name":"insert_after_symbol"}}"#
        ),
        r#"{"v":1,"root":"relative/dir","verb":"uses","symbol":"f"}"#.to_string(),
        format!(r#"{{"v":2,"root":{root},"verb":"uses","symbol":"f"}}"#),
        format!(r#"{{"v":1,"root":{root},"verb":"uses","symbol":""}}"#),
    ] {
        let reply = s.raw(format!("{bad}\n").as_bytes());
        assert!(reply.contains(r#""reply":"declined""#), "{bad}: {reply}");
    }
    let tools: Vec<String> = s
        .file("calls")
        .lines()
        .map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            v["params"]["name"].as_str().unwrap().to_string()
        })
        .collect();
    assert!(!tools.is_empty());
    for t in &tools {
        assert!(
            [
                "uses",
                "slice",
                "find_referencing_symbols",
                "find_symbol"
            ]
            .contains(&t.as_str()),
            "{t}"
        );
    }
    s.stop(h);
}

#[test]
fn an_oversized_request_is_declined() {
    let s = setup("oversized");
    let h = s.start();
    let big = format!(
        r#"{{"v":1,"root":"/","verb":"uses","symbol":"{}"}}"#,
        "a".repeat(70 * 1024)
    );
    let reply = s.raw(format!("{big}\n").as_bytes());
    assert!(reply.contains(r#""why":"bad-request""#), "{reply}");
    // The server goes on.
    assert!(matches!(
        client::status(&s.cfg.paths),
        Ok(Reply::Status { .. })
    ));
    assert_eq!(s.file("calls"), "");
    s.stop(h);
}

#[test]
fn an_engine_over_the_ceiling_is_stopped_and_its_root_declined() {
    let mut s = setup("ceiling");
    s.cfg.ceiling_bytes = 30 * 1024 * 1024;
    let h = s.start();
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    s.warm(&r1);
    // The query that crosses the ceiling still gets its answer.
    assert_eq!(
        s.ask(&r1, Verb::Uses, "grow"),
        Reply::Answer {
            v: 1,
            text: "answer from uses".into()
        }
    );
    wait_until(|| !s.live());
    assert_eq!(s.ask(&r1, Verb::Uses, "f"), Reply::declined("memory"));
    assert_eq!(s.ask(&r1, Verb::Uses, "f"), Reply::declined("memory"));
    assert_eq!(s.file("starts").lines().count(), 1);
    // Another root is unaffected.
    let r2 = s.root("r2");
    assert_eq!(s.ask(&r2, Verb::Uses, "f"), Reply::Cold { v: 1 });
    s.stop(h);
}

#[test]
fn an_engine_over_the_ceiling_after_a_refused_query_is_stopped_too() {
    let mut s = setup("ceilerr");
    s.cfg.ceiling_bytes = 30 * 1024 * 1024;
    let h = s.start();
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    s.warm(&r1);
    assert_eq!(
        s.ask(&r1, Verb::Uses, "growerr"),
        Reply::declined("engine-refused")
    );
    wait_until(|| !s.live());
    assert_eq!(s.ask(&r1, Verb::Uses, "f"), Reply::declined("memory"));
    s.stop(h);
}

#[test]
fn a_missing_engine_is_not_remembered() {
    let s = setup("missing");
    let engine = s.base.join("bin").join("ripwire");
    let kept = s.base.join("ripwire.kept");
    fs::rename(&engine, &kept).unwrap();
    let h = s.start();
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    // The start fails; the root goes back to cold instead of being declined.
    thread::sleep(Duration::from_millis(300));
    assert_eq!(s.ask(&r1, Verb::Uses, "f"), Reply::Cold { v: 1 });
    // After an install the same server warms the root.
    fs::rename(&kept, &engine).unwrap();
    let Reply::Answer { text, .. } = s.warm(&r1) else {
        unreachable!()
    };
    assert_eq!(text, "answer from uses");
    s.stop(h);
}

#[test]
fn no_ripwire_variable_of_the_server_reaches_its_engine() {
    let s = setup("env");
    // A server process started from a shell that sets an engine variable.
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper_server_process", "--nocapture"])
        .env("LEAN_SERVE_TEST_HELPER", "env")
        .env("LEAN_SERVE_TEST_PARENT", std::process::id().to_string())
        .env("RIPWIRE_ALEAN_TEST", "1")
        .spawn()
        .unwrap();
    wait_until(|| UnixStream::connect(&s.cfg.paths.socket).is_ok());
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    s.warm(&r1);
    assert_eq!(s.file("starts").lines().count(), 1);
    assert_eq!(s.file("env"), "");
    assert!(matches!(
        client::stop(&s.cfg.paths),
        Ok(Reply::Stopping { .. })
    ));
    child.wait().unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_root_that_is_not_utf8_is_declined() {
    use std::os::unix::ffi::OsStrExt;
    let s = setup("utf8");
    let odd = s.base.join(std::ffi::OsStr::from_bytes(b"r\xff"));
    fs::create_dir_all(&odd).unwrap();
    let link = s.base.join("rl");
    std::os::unix::fs::symlink(&odd, &link).unwrap();
    let h = s.start();
    let root = link.display().to_string();
    assert_eq!(s.ask(&root, Verb::Uses, "f"), Reply::declined("bad-root"));
    s.stop(h);
}

#[test]
fn an_engine_over_the_ceiling_after_its_warm_up_is_never_used() {
    let mut s = setup("ceilwarm");
    s.cfg.ceiling_bytes = 1;
    let h = s.start();
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    wait_until(|| s.ask(&r1, Verb::Uses, "f") == Reply::declined("memory"));
    wait_until(|| !s.live());
    assert_eq!(s.file("calls"), "");
    assert_eq!(s.file("starts").lines().count(), 1);
    s.stop(h);
}

#[test]
fn a_warm_up_that_times_out_declines_the_root() {
    let mut s = setup("hang");
    s.cfg.engine_timeout = Duration::from_millis(500);
    fs::write(s.log.join("hang"), "").unwrap();
    let h = s.start();
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    wait_until(|| s.ask(&r1, Verb::Uses, "f") == Reply::declined("engine-timeout"));
    // Not restarted: one start, and the child was reaped (its pipe closed).
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        s.ask(&r1, Verb::Uses, "f"),
        Reply::declined("engine-timeout")
    );
    // At most one: under load the handshake can time out before the script logs its start.
    assert!(s.file("starts").lines().count() <= 1);
    s.stop(h);
}

#[test]
fn status_and_stop_answer_while_every_query_slot_is_taken() {
    let s = Arc::new(setup("busy"));
    let h = s.start();
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    s.warm(&r1);
    let slow: Vec<_> = (0..8)
        .map(|_| {
            let s = Arc::clone(&s);
            let r1 = r1.clone();
            thread::spawn(move || s.ask(&r1, Verb::Uses, "slow"))
        })
        .collect();
    thread::sleep(Duration::from_millis(200));
    // A ninth query is refused, control requests are not.
    assert_eq!(s.ask(&r1, Verb::Uses, "f"), Reply::declined("busy"));
    assert!(matches!(
        client::status(&s.cfg.paths),
        Ok(Reply::Status { .. })
    ));
    for t in slow {
        t.join().unwrap();
    }
    s.stop(h);
}

#[test]
fn three_roots_never_run_more_than_one_engine() {
    let s = Arc::new(setup("limit"));
    let h = s.start();
    // Until every root had its engine at least once, past 2 s, at most 30 s.
    let begin = Instant::now();
    let workers: Vec<_> = (0..6)
        .map(|i| {
            let s = Arc::clone(&s);
            thread::spawn(move || {
                let mut answers = 0;
                let mut n = i;
                while begin.elapsed() < Duration::from_secs(30)
                    && (begin.elapsed() < Duration::from_secs(2)
                        || s.file("starts").lines().count() < 3)
                {
                    let r = s.root(["r1", "r2", "r3"][n % 3]);
                    if matches!(s.ask(&r, Verb::Uses, "f"), Reply::Answer { .. }) {
                        answers += 1;
                    }
                    n += 1;
                    // Gaps between queries: an engine with a query running is never
                    // stopped, so constant load on one root would keep the others cold.
                    thread::sleep(Duration::from_millis(10));
                }
                answers
            })
        })
        .collect();
    let answers: usize = workers.into_iter().map(|w| w.join().unwrap()).sum();
    assert_eq!(s.file("overlap"), "", "two engines ran at once");
    assert!(s.file("starts").lines().count() >= 3, "roots were switched");
    assert!(answers > 0);
    s.stop(h);
}

#[test]
fn one_server_holds_the_lock_and_replaces_a_stale_socket() {
    let s = setup("lock");
    fs::create_dir_all(&s.cfg.paths.dir).unwrap();
    fs::set_permissions(&s.cfg.paths.dir, fs::Permissions::from_mode(0o700)).unwrap();
    // A socket file left by a killed server.
    drop(UnixListener::bind(&s.cfg.paths.socket).unwrap());
    assert!(matches!(
        client::status(&s.cfg.paths),
        Err(NoReply::NoServer)
    ));
    let h = s.start();
    assert_eq!(server::run(s.cfg.clone()).unwrap(), Ended::AlreadyRunning);
    assert!(matches!(
        client::status(&s.cfg.paths),
        Ok(Reply::Status { .. })
    ));
    s.stop(h);
    // The lock file stays; the socket goes.
    assert!(s.cfg.paths.lock.exists());
    assert!(!s.cfg.paths.socket.exists());
}

#[test]
fn a_symbolic_link_or_open_runtime_directory_is_refused() {
    let s = setup("symlink");
    let real = s.base.join("elsewhere");
    fs::create_dir_all(&real).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(s.cfg.paths.dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &s.cfg.paths.dir).unwrap();
    assert!(server::run(s.cfg.clone()).is_err());
    assert!(matches!(
        client::status(&s.cfg.paths),
        Err(NoReply::Refused(_))
    ));
    fs::remove_file(&s.cfg.paths.dir).unwrap();
    fs::create_dir_all(&s.cfg.paths.dir).unwrap();
    fs::set_permissions(&s.cfg.paths.dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(server::run(s.cfg.clone()).is_err());
    assert!(matches!(
        client::status(&s.cfg.paths),
        Err(NoReply::Refused(_))
    ));
}

#[test]
fn an_idle_server_exits_and_ends_its_engine() {
    let mut s = setup("idle");
    s.cfg.idle_exit = Duration::from_millis(1500);
    let h = s.start();
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    s.warm(&r1);
    assert!(s.live());
    assert_eq!(h.join().unwrap().unwrap(), Ended::Served);
    wait_until(|| !s.live());
    assert!(!s.cfg.paths.socket.exists());
}

/// Runs the server in a child process for the kill test: this test binary again, with the
/// setup's name in the environment.
#[test]
fn helper_server_process() {
    let Ok(name) = std::env::var("LEAN_SERVE_TEST_HELPER") else {
        return;
    };
    let s = setup_existing(&name);
    let _ = server::run(s);
}

fn setup_existing(name: &str) -> Config {
    // Same layout as `setup`, without clearing the directory the parent made.
    let base = PathBuf::from(format!(
        "/tmp/als-{}-{name}",
        std::env::var("LEAN_SERVE_TEST_PARENT").unwrap()
    ));
    let script = fs::read(base.join("bin/ripwire")).unwrap();
    let sha: String = Sha256::digest(&script)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let sha: &'static str = Box::leak(sha.into_boxed_str());
    let table = PinTable {
        version: "9.9.9",
        platforms: Box::leak(Box::new([PlatformPin {
            platform: "test-os",
            archive_sha256: "unused",
            binary_sha256: sha,
        }])),
    };
    let ctx = Context {
        data_dir: Some(base.join("data")),
        path_var: Some(base.join("bin").into_os_string()),
        cwd: base.clone(),
        platform: "test-os".into(),
    };
    let paths = Paths::new(&base.join("data"), "0.0.0-test", sha).unwrap();
    Config::new(paths, table, ctx)
}

#[test]
fn a_killed_server_leaves_no_engine_and_the_next_one_starts() {
    let s = setup("kill9");
    let spawn = || {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "helper_server_process", "--nocapture"])
            .env("LEAN_SERVE_TEST_HELPER", "kill9")
            .env("LEAN_SERVE_TEST_PARENT", std::process::id().to_string())
            .spawn()
            .unwrap()
    };
    let mut child = spawn();
    wait_until(|| UnixStream::connect(&s.cfg.paths.socket).is_ok());
    let r1 = s.root("r1");
    s.ask(&r1, Verb::Uses, "f");
    s.ask(&r1, Verb::Uses, "f");
    s.warm(&r1);
    let engine_pid = s.file("live/pid").trim().to_string();
    assert!(!engine_pid.is_empty());
    child.kill().unwrap();
    child.wait().unwrap();
    // The pipe closed with the server, so the engine ends by itself.
    wait_until(|| !s.live());
    let gone = Command::new("kill")
        .args(["-0", &engine_pid])
        .status()
        .unwrap();
    assert!(!gone.success(), "engine {engine_pid} still runs");
    // The stale socket is replaced without cleanup.
    assert!(s.cfg.paths.socket.exists());
    let mut child = spawn();
    wait_until(|| matches!(client::status(&s.cfg.paths), Ok(Reply::Status { .. })));
    assert!(matches!(
        client::stop(&s.cfg.paths),
        Ok(Reply::Stopping { .. })
    ));
    child.wait().unwrap();
}

#[test]
fn a_socket_path_too_long_gives_no_paths() {
    let long = Path::new("/tmp").join("d".repeat(120));
    assert!(Paths::new(&long, "0.1.0", &"a".repeat(64)).is_none());
    assert!(Paths::new(Path::new("/tmp/x"), "0.1.0", &"a".repeat(64)).is_some());
    assert!(Paths::new(Path::new("/tmp/x"), "../x", &"a".repeat(64)).is_none());
}
