//! C-2: routing / edge model.
//!
//! Spec: `docs/superpowers/specs/2026-05-26-bevy-subsystem-c2-routing-design.md` v0.2.
//! Constitution: `docs/umwelt_design_constitution.md` §1–§5.

pub mod ids;
pub mod path_tree;
pub mod edge;
pub mod routes;
pub mod ops;
pub mod plugin;
pub mod render;
pub mod cost;
pub mod export;
pub mod pathfind;

pub use ids::{EdgeId, PathEndpoint};
pub use path_tree::{PathTree, PathTreeError};
pub use edge::{
    Edge, PlaceEdgeError, NeuronRemovalImpact, PrunedBranch, DemoteRecord, KindReplaceImpact,
};
pub use routes::Routes;
pub use ops::{EdgeOps, KindReplaceError, NeuronPlaceError, NeuronRemoveError};
pub use plugin::{RoutesPlugin, RoutesRes};
pub use render::RoutesRenderPlugin;
pub use cost::OrganStatic;
pub use export::{to_module_json, SCHEMA_VERSION};
pub use pathfind::route_same_layer;
