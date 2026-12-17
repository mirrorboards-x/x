//! The effect of the files port's write, the same on every host.

use serde::Serialize;
use x_core::{CallContext, EffectKind, PortName};

pub const FILE_WRITTEN: EffectKind = EffectKind {
    port: PortName::Files,
    kind: "file_written",
    description: "A file was written at the path and holds `bytes` bytes now: a write put the \
                  whole file in place of what it held, a write from an offset changed a part \
                  file, a promotion put a part file in the target's place.",
};

pub const FILE_REMOVED: EffectKind = EffectKind {
    port: PortName::Files,
    kind: "file_removed",
    description: "A file or a link was removed at the path: nothing lies there now, and what a \
                  link pointed at is as it was.",
};

/// Every kind above.
pub const ALL: &[EffectKind] = &[FILE_WRITTEN, FILE_REMOVED];

/// The facts of [`FILE_WRITTEN`]: the path as the call gave it and the size of the file now. A
/// write is all or nothing, so there is no effect for a write that failed, and none that says
/// "partly"; a write from an offset into a part file does change the part before it ends, so
/// that one reports the part's size also when it ended early, as the part now is.
#[derive(Debug, Serialize)]
pub struct FileWrittenFacts<'a> {
    pub path: &'a str,
    pub bytes: u64,
}

/// Reports [`FILE_WRITTEN`] to `context`. Every implementation of [`crate::files::Files`]
/// calls it once per write, as soon as the target is in place, once per promotion, as soon as
/// the part is in the target's place, and once per write from an offset that changed the part.
pub fn report_file_written(context: &CallContext, path: &str, bytes: u64) {
    context.report_effect(FILE_WRITTEN.effect(&FileWrittenFacts { path, bytes }));
}

/// The facts of [`FILE_REMOVED`]: the path as the call gave it. A removal has no size, which is
/// why it is no [`FILE_WRITTEN`] of a file of no bytes: such a file would still be there.
#[derive(Debug, Serialize)]
pub struct FileRemovedFacts<'a> {
    pub path: &'a str,
}

/// Reports [`FILE_REMOVED`] to `context`. Every implementation of [`crate::files::Files`] calls it
/// once per removal, as soon as the file or link is gone.
pub fn report_file_removed(context: &CallContext, path: &str) {
    context.report_effect(FILE_REMOVED.effect(&FileRemovedFacts { path }));
}
