//! The warm engine server for `alean`: one process per user and version, at most one
//! engine child by default, a fixed list of read-only engine tools, a private Unix socket.
//!
//! The socket, runtime directory and peer-credential code follows `suite-mux`
//! (`peercred.rs`, `socket.rs`) in agent-suite (MIT, same owner).

pub mod client;
pub mod engine;
pub mod mem;
pub mod peercred;
pub mod proto;
pub mod runtime;
pub mod server;

pub use proto::{Reply, Request, Verb};
pub use runtime::Paths;
pub use server::{Config, Ended};
