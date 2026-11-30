mod ops;

pub use ops::{AsyncReadWrite, ServerAcceptor, TakeError, take_connection};

use std::borrow::Cow;

use deno_core::{Extension, ExtensionFileSource};

// `net-address` feature input: tls.js loads the parser it adds.
use thinpack_node_internals as _;

#[must_use]
pub fn init() -> Extension {
    const BUILTINS: &[ExtensionFileSource] = &[ExtensionFileSource::new_compressed(
        "node:tls",
        thinpack_js::js!("tls.js"),
    )];

    Extension {
        name: "thinpack_node_tls",
        deps: &[
            "thinpack_node_internals",
            "thinpack_node_stream",
            "thinpack_node_net",
        ],
        ops: Cow::Borrowed(ops::OPS),
        lazy_loaded_js_files: Cow::Borrowed(BUILTINS),
        ..Default::default()
    }
}
