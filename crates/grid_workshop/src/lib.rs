pub mod core;
pub mod plugin;
pub mod render;
pub mod debug;
pub mod routing;

pub use core::coord::{CellCoord, CELL_PITCH, LAYER_PITCH};
pub use core::grid::{Grid, PlaceError};
pub use core::kind::{CellContents, NeuronKind};
pub use plugin::{GridPlugin, GridRes};
