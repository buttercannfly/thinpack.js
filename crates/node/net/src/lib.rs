mod ops;

use std::borrow::Cow;

use deno_core::{Extension, ExtensionFileSource};

// `net-address` feature input: net.js loads the parser it adds.
use thinpack_node_internals as _;

pub use ops::{TakeStreamError, take_stream};

#[must_use]
pub fn init() -> Extension {
    const BUILTINS: &[ExtensionFileSource] = &[ExtensionFileSource::new_compressed(
        "node:net",
        thinpack_js::js!("net.js"),
    )];

    Extension {
        name: "thinpack_node_net",
        deps: &["thinpack_node_internals", "thinpack_node_stream"],
        ops: Cow::Borrowed(ops::OPS),
        lazy_loaded_js_files: Cow::Borrowed(BUILTINS),
        ..Default::default()
    }
}
