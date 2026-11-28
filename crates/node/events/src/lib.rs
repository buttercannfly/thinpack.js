use std::borrow::Cow;

use deno_core::{Extension, ExtensionFileSource};

// `fixed-queue` feature input: node-events.js loads the queue it adds.
use thinpack_node_internals as _;

#[must_use]
pub fn init() -> Extension {
    const BUILTINS: &[ExtensionFileSource] = &[
        ExtensionFileSource::new_compressed("node:events", thinpack_js::js!("node-events.js")),
        ExtensionFileSource::new_compressed(
            "node:thinpack/internal/events/symbols",
            thinpack_js::js!("events_symbols.js"),
        ),
    ];

    Extension {
        name: "thinpack_node_events",
        deps: &["thinpack_node_internals"],
        lazy_loaded_js_files: Cow::Borrowed(BUILTINS),
        ..Default::default()
    }
}
