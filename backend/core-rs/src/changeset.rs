//! Atomic project edits. Operation serialization, application, undo generation,
//! and domain validation live in separate modules behind this public API.

mod apply;
mod board_validation;
mod inverse;
mod operations;
mod schematic;

pub use apply::{apply_changeset, apply_changeset_with_previous};
pub use inverse::invert_change_set;
pub use operations::{ChangeSet, ChangeSetError, ChangeSetOperation, NetStyle, ReplacePartPayload};

#[cfg(test)]
mod tests;
