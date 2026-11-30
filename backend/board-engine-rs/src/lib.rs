//! Shared native/browser board algorithms. HTTP and persistence adapters stay in api-rs.

pub mod library_state;
pub use library_state::*;
pub mod kicad_symbol;
mod project_archive {
    pub fn hash(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(bytes))
    }
}
pub mod auto_router;
pub mod board;
pub mod common;
pub mod move_assist;
mod projects {
    pub use crate::board::candidate_diff::board_copper_diff_operations;
}

pub mod compute_jobs;
