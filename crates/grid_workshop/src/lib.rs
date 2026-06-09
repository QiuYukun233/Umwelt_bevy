pub mod core;
pub mod plugin;
pub mod render;
pub mod debug;
pub mod routing;
pub mod constants;
pub mod eval;
pub mod build_ui;

pub use core::coord::{CellCoord, CELL_PITCH, LAYER_PITCH};
pub use core::grid::{Grid, PlaceError};
pub use core::kind::{CellContents, NeuronKind};
pub use plugin::{GridPlugin, GridRes};
pub use routing::{
    DemoteRecord, Edge, EdgeId, EdgeOps, KindReplaceError, KindReplaceImpact,
    NeuronPlaceError, NeuronRemovalImpact, NeuronRemoveError, OrganStatic, PathEndpoint, PathTree,
    PathTreeError, PlaceEdgeError, PrunedBranch, Routes, RoutesPlugin, RoutesRenderPlugin, RoutesRes,
    to_module_json, route, SCHEMA_VERSION,
};
pub use eval::EvalTopology;
