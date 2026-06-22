//! Viewer edit-side state (extracted from `examples/eval_viewer.rs`, PR1 Phase 1).
//! Pure data resources + the `movability_reason` invariant. No Bevy systems live here.
//!
//! NOTE: `Rack` stays in the example until PR2 because its `trash_rect: Option<egui::Rect>`
//! pulls `bevy_egui` (a dev-dep) into lib code, which won't compile.

use bevy::prelude::Resource;
use crate::build_ui::fixture::FixedPinSet;
use crate::build_ui::routing_fsm::RoutingFsm;
use crate::{CellCoord, EdgeId, NeuronKind, PathEndpoint, Routes};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Neuron(CellCoord),
    Edge(EdgeId),
}

#[derive(Resource)]
pub struct EditState {
    pub layer: i32,
    pub place_kind: NeuronKind,
    pub selected: Option<Selection>,
    pub hover: Option<CellCoord>,
    pub cursor_cell: Option<CellCoord>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            layer: 0,
            place_kind: NeuronKind::InterExc,
            selected: None,
            hover: None,
            cursor_cell: None,
        }
    }
}

#[derive(Resource, Default)]
pub struct Pointer {
    pub press: Option<Press>,
}

#[derive(Clone, Copy)]
pub struct Press {
    pub screen: bevy::math::Vec2,
    pub target: PressTarget,
}

#[derive(Clone, Copy)]
pub enum PressTarget {
    Body(CellCoord),
    Edge(EdgeId),
    Empty,
}

pub const DRAG_PX: f32 = 6.0;

#[derive(Resource, Default)]
pub struct Routing {
    pub fsm: RoutingFsm,
    pub context: RouteContext,
    pub suppress_record: bool,
    pub redraw_queue: Vec<RedrawItem>,
}

#[derive(Default)]
pub enum RouteContext {
    #[default]
    Fresh,
    MoveRedraw(EdgeParams),
}

#[derive(Clone)]
pub struct EdgeParams {
    pub d: f32,
    pub weight: f32,
    pub plastic: bool,
    pub mod_source: Option<PathEndpoint>,
}

impl EdgeParams {
    pub fn fresh() -> Self {
        Self { d: 1.0, weight: 1.0, plastic: false, mod_source: None }
    }
}

pub struct RedrawItem {
    pub from: CellCoord,
    pub to: CellCoord,
    pub params: EdgeParams,
}

#[derive(Resource)]
pub struct Split {
    pub frac: f32,
}
impl Default for Split {
    fn default() -> Self {
        Self { frac: 0.6 }
    }
}

#[derive(Resource, Default)]
pub struct DividerDrag(pub bool);

#[derive(Resource, Default)]
pub struct PendingFit(pub bool);

#[derive(Resource)]
pub struct FixedPins(pub FixedPinSet);

/// Limited-move guard (extracted verbatim from example, PR1 Phase 1).
/// A neuron is movable only when every incident edge is a simple single-leaf,
/// non-plastic edge, and it is not a modulator bound by any plastic edge.
/// Returns `Some(reason)` if NOT movable.
pub fn movability_reason(routes: &Routes, src: CellCoord) -> Option<String> {
    for (_eid, edge) in routes.edges() {
        if edge.mod_source.map(|m| m.coord()) == Some(src) {
            return Some("it is a modulator bound by a plastic edge".into());
        }
    }
    for &eid in routes.edges_at_endpoint(src) {
        let edge = routes.get(eid).expect("endpoint edge must exist");
        if edge.plastic {
            return Some("it has a plastic edge".into());
        }
        if edge.tree.leaves().count() != 1 {
            return Some("it has a fan-out (multi-leaf) edge".into());
        }
    }
    None
}
