//! One JSON line each way.

use std::io::{self, BufRead, Read};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
/// The longest request line, newline included.
pub const MAX_REQUEST: usize = 64 * 1024;
/// The longest answer text the server forwards.
pub const MAX_ANSWER: usize = 8 * 1024 * 1024;
/// The longest reply line: an answer, its JSON escaping and the envelope.
pub const MAX_REPLY: usize = 2 * MAX_ANSWER + 4096;

/// The verbs a client may ask. Each maps to one fixed engine tool; no client names a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verb {
    Uses,
    Impact,
    Slice,
    Callers,
    Callees,
}

impl Verb {
    /// The engine tool behind the verb. These five read the index; the engine's tools that
    /// edit files are never named here. `find_referencing_symbols` has no direction, so
    /// callees come from `find_symbol` (its `calls` array).
    pub fn tool(self) -> &'static str {
        match self {
            Verb::Uses => "uses",
            Verb::Impact => "impact",
            Verb::Slice => "slice",
            Verb::Callers => "find_referencing_symbols",
            Verb::Callees => "find_symbol",
        }
    }
}

/// A query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub v: u32,
    pub root: String,
    pub verb: Verb,
    pub symbol: String,
}

/// `status` and `stop`, which carry no query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub v: u32,
    pub op: Op,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Status,
    Stop,
}

/// One engine as `serve status` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineInfo {
    pub root: String,
    /// `starting`, `warm` or `declined`.
    pub state: String,
    pub rss_bytes: Option<u64>,
    pub idle_s: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "lowercase")]
pub enum Reply {
    /// The engine's text, unchanged.
    Answer {
        v: u32,
        text: String,
    },
    /// No warm engine for this root yet; run one-shot.
    Cold {
        v: u32,
    },
    /// Not answered; run one-shot. `why` is a short word, never engine text.
    Declined {
        v: u32,
        why: String,
    },
    Status {
        v: u32,
        pid: u32,
        engines: Vec<EngineInfo>,
    },
    Stopping {
        v: u32,
    },
}

impl Reply {
    pub fn declined(why: &str) -> Self {
        Reply::Declined {
            v: VERSION,
            why: why.into(),
        }
    }
}

/// Read one line of at most `max` bytes, newline included. `Ok(None)` at end of input;
/// an error when the line is longer or the input ends inside a line.
pub fn read_line(r: &mut impl BufRead, max: usize) -> io::Result<Option<Vec<u8>>> {
    let mut buf = Vec::new();
    let n = r.take(max as u64 + 1).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            if buf.len() > max {
                "line too long"
            } else {
                "unterminated line"
            },
        ));
    }
    buf.pop();
    Ok(Some(buf))
}

/// A line to send: compact JSON and a newline.
pub fn line(value: &impl Serialize) -> Vec<u8> {
    let mut v = serde_json::to_vec(value).expect("serializable");
    v.push(b'\n');
    v
}
