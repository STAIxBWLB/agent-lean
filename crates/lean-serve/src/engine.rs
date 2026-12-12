//! One engine child: `ripwire --mcp --mcp-legend=inline` on a pipe, asked over JSON-RPC.

use std::os::unix::process::CommandExt;
use std::{
    ffi::OsString,
    io::{BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Mutex,
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use lean_engine::{Context, PinTable, Status, capture::kill_group, engine_command, resolve};
use serde_json::{Value, json};

use crate::proto::{MAX_ANSWER, read_line};

/// The longest JSON-RPC line read from the engine: an answer, escaped, and its envelope.
const MAX_LINE: usize = 2 * MAX_ANSWER + 64 * 1024;

/// How one call ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Called {
    Answer(String),
    /// The engine answered with an error or a reply that is not a single text.
    Refused,
    TooLarge,
    /// No reply in time, or the engine went away: the engine is no longer usable.
    Broken(&'static str),
}

struct Io {
    stdin: ChildStdin,
    lines: Receiver<Option<Vec<u8>>>,
    next_id: u64,
}

pub struct Engine {
    pid: u32,
    child: Mutex<Child>,
    io: Mutex<Option<Io>>,
}

impl Engine {
    /// Resolve and verify the engine with `root` as the current directory and start it.
    /// The caller registers it, then calls [`Engine::handshake`].
    pub fn spawn(table: &PinTable, ctx: &Context, root: &Path) -> Result<Engine, &'static str> {
        let ctx = Context {
            cwd: root.to_path_buf(),
            ..ctx.clone()
        };
        let st = resolve(table, &ctx);
        if st.status != Status::Verified {
            return Err("engine-missing");
        }
        let args = [
            OsString::from("--mcp"),
            OsString::from("--mcp-legend=inline"),
        ];
        let mut cmd: Command = engine_command(&st, &args).ok_or("engine-missing")?;
        // The server outlives the shell that started it: none of that shell's engine
        // settings may change what a later query sees.
        for (k, _) in std::env::vars_os() {
            if k.as_encoded_bytes().starts_with(b"RIPWIRE_") {
                cmd.env_remove(k);
            }
        }
        cmd.current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = cmd.spawn().map_err(|_| "engine-failed")?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let (tx, rx) = mpsc::sync_channel(4);
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            // A line that is too long or unreadable ends the stream: the engine is broken.
            while let Ok(Some(l)) = read_line(&mut r, MAX_LINE) {
                if tx.send(Some(l)).is_err() {
                    return;
                }
            }
            let _ = tx.send(None);
        });
        Ok(Engine {
            pid: child.id(),
            child: Mutex::new(child),
            io: Mutex::new(Some(Io {
                stdin,
                lines: rx,
                next_id: 1,
            })),
        })
    }

    /// The MCP handshake within `timeout`. On an error the caller stops the engine.
    pub fn handshake(&self, timeout: Duration) -> Result<(), &'static str> {
        let init = json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "alean", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        let mut io = self.io.lock().unwrap();
        let io = io.as_mut().ok_or("engine-stopped")?;
        send(&mut io.stdin, &init)
            .and_then(|()| wait_for(&io.lines, 0, Instant::now() + timeout))
            .and_then(|v| v.get("result").map(|_| ()).ok_or("engine-failed"))
            .and_then(|()| {
                send(
                    &mut io.stdin,
                    &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                )
            })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Call one of the fixed tools for `symbol` in `root`.
    pub fn call(&self, tool: &'static str, root: &Path, symbol: &str, timeout: Duration) -> Called {
        let mut guard = self.io.lock().unwrap();
        let Some(io) = guard.as_mut() else {
            return Called::Broken("engine-stopped");
        };
        let id = io.next_id;
        io.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": tool, "arguments": { "path": root, "symbol": symbol } }
        });
        let reply = send(&mut io.stdin, &req)
            .and_then(|()| wait_for(&io.lines, id, Instant::now() + timeout));
        let v = match reply {
            Ok(v) => v,
            Err(why) => {
                // Killed while the pipe guard is held, so `stop` cannot reap the child (and
                // free its group id) in between.
                kill_group(self.pid);
                *guard = None;
                return Called::Broken(why);
            }
        };
        let Some(result) = v.get("result") else {
            return Called::Refused;
        };
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Called::Refused;
        }
        let content = result.get("content").and_then(Value::as_array);
        match content.map(Vec::as_slice) {
            Some([one]) if one.get("type").and_then(Value::as_str) == Some("text") => {
                match one.get("text").and_then(Value::as_str) {
                    Some(t) if t.len() > MAX_ANSWER => Called::TooLarge,
                    Some(t) => Called::Answer(t.to_string()),
                    None => Called::Refused,
                }
            }
            _ => Called::Refused,
        }
    }

    /// Close the pipe, which ends the engine; kill its process group when it has not
    /// exited within `grace`. Returns after the engine is reaped. The group is killed only
    /// before the reap, while its id cannot belong to anyone else.
    pub fn stop(&self, grace: Duration) {
        drop(self.io.lock().unwrap().take());
        let mut child = self.child.lock().unwrap();
        let deadline = Instant::now() + grace;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => {
                    kill_group(self.pid);
                    let _ = child.wait();
                    break;
                }
            }
        }
    }

    /// End the engine at server exit: close its pipe, or kill it when a call holds the
    /// pipe; then wait as `stop` does.
    pub fn shutdown(&self, grace: Duration) {
        match self.io.try_lock() {
            Ok(mut io) => drop(io.take()),
            Err(_) => kill_group(self.pid),
        }
        self.stop(grace);
    }
}

fn send(stdin: &mut ChildStdin, v: &Value) -> Result<(), &'static str> {
    let mut l = serde_json::to_vec(v).expect("serializable");
    l.push(b'\n');
    stdin
        .write_all(&l)
        .and_then(|()| stdin.flush())
        .map_err(|_| "engine-gone")
}

/// The reply with `id`; notifications and other ids are skipped.
fn wait_for(
    lines: &Receiver<Option<Vec<u8>>>,
    id: u64,
    deadline: Instant,
) -> Result<Value, &'static str> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match lines.recv_timeout(left) {
            Ok(Some(l)) => {
                let Ok(v) = serde_json::from_slice::<Value>(&l) else {
                    return Err("engine-output-unexpected");
                };
                if v.get("id").and_then(Value::as_u64) == Some(id) {
                    return Ok(v);
                }
            }
            Ok(None) | Err(RecvTimeoutError::Disconnected) => return Err("engine-gone"),
            Err(RecvTimeoutError::Timeout) => return Err("engine-timeout"),
        }
    }
}
