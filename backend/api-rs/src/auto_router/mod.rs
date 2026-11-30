//! Native HTTP adapters over the shared board engine.
mod api;
pub(crate) use api::*;
pub(crate) use board_engine_rs::auto_router::*;
