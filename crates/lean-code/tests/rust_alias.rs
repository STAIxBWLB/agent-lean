use lean_code::{Lang, read};
use std::time::{Duration, Instant};

#[test]
fn rust_renames_keep_the_written_call_and_only_hint_at_the_imported_leaf() {
    let source = "
use work as direct;
use crate::api::run as start;
pub(crate) use crate::lib::{send as put, nested::{inner::get as pull, self as module}, *};
use {a::first as both, b::second as both};
use other::hidden as _;
mod child { use other::thing as child_fn; }
fn call() {
    use other::task as local;
    direct(); start::<u8>(); put(); pull();
    object.put(); other::start(); module(); both(); local(); child_fn(); ordinary();
}
";
    let file = read(
        Lang::Rust,
        source,
        true,
        Instant::now() + Duration::from_secs(5),
    )
    .unwrap();
    let calls: Vec<_> = file
        .calls
        .iter()
        .map(|c| (c.name.as_str(), file.imported(c)))
        .collect();
    assert_eq!(
        calls,
        [
            ("direct", Some("work")),
            ("start", Some("run")),
            ("put", Some("send")),
            ("pull", Some("get")),
            ("put", None),
            ("start", None),
            ("module", None),
            ("both", None),
            ("local", None),
            ("child_fn", None),
            ("ordinary", None),
        ]
    );
}
