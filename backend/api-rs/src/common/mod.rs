pub mod assembly_dfm;
pub mod connectivity;
#[cfg(test)]
mod connectivity_tests;
pub mod diff_pair_route;
pub mod drc;
pub(crate) mod fabrication_gate;
pub mod footprint;
pub mod geometry;
pub mod reference_plane;
pub(crate) mod routing_quality;
pub mod signal_power;
pub mod usb_hub;

pub mod board_graphics;

pub(crate) mod pour_geometry;

pub(crate) mod board_artwork;
#[cfg(test)]
mod board_artwork_tests;
pub(crate) mod copper_graphics;
pub(crate) mod imported_zones;
#[cfg(test)]
mod imported_zones_tests;

pub(crate) mod measurements;
pub(crate) mod pad_geometry;

#[cfg(test)]
mod copper_graphics_tests;

#[cfg(test)]
mod dfm_geometry;
