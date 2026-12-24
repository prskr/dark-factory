//! Code shared by the forge plugins (`forgejo`, `github`): title prefixes, timestamps, the stderr
//! warning log, the blocking `wasi:http` transport, webhook parsing helpers and the issue cursor. It has no WIT bindings of its own; the
//! plugins map its types to theirs.

pub mod contents;
pub mod cursor;
pub mod draft;
pub mod http;
pub mod log;
pub mod log_tail;
pub mod open_filter;
pub mod timestamp;
pub mod url;
pub mod webhook;
