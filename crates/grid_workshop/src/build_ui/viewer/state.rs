//! Viewer edit-side state (extracted from `examples/eval_viewer.rs`, PR1 Phase 1).
//! Pure data resources + the `movability_reason` invariant. No Bevy systems live here.
//! Depends on Bevy for `Resource` derive and `Vec2` field types only — no systems live here.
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

/// Modeless edit state (§2: no `Tool` enum, no edit/view mode — interaction is always
/// on the 2D surface; the 3D view is read-only). `place_kind` is the active rack
/// swatch; `hover` is the neuron the cursor is over (for the §8-A rim hover hint);
/// `layer` is the 2D build plane.
#[derive(Resource)]
pub struct EditState {
    pub layer: i32,
    pub place_kind: NeuronKind,
    pub selected: Option<Selection>,
    pub hover: Option<CellCoord>,
    pub cursor_cell: Option<CellCoord>, // 解析格(未过滤,over-egui/3D 时 None);喂高光 + 读数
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

/// Left-press bookkeeping for click-vs-drag disambiguation on a neuron body / wire /
/// empty cell. (Rim presses start a wire immediately and don't record here.)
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

/// Click-vs-drag screen-distance threshold (logical px).
pub const DRAG_PX: f32 = 6.0;

/// Live hand-draw routing state: the pure `RoutingFsm` plus the seams Phase D needs.
/// In Phase C `context` is always `Fresh`, `suppress_record` is always false, and
/// `redraw_queue` is empty — they exist so D3's move=relocate+hand-redraw can preserve
/// the original edge params (fix ①) and commit the whole move as one undo unit (fix ③)
/// without reshaping this resource later.
#[derive(Resource, Default)]
pub struct Routing {
    pub fsm: RoutingFsm,
    /// Params a finished wire adopts: Fresh ⇒ defaults; MoveRedraw ⇒ the moved edge's
    /// original params during a move's guided redraw (fix ①).
    pub context: RouteContext,
    /// True while a move's redraw queue drains, so per-finish `history.record` is
    /// skipped — the whole move stays one compound undo unit (fix ③).
    pub suppress_record: bool,
    /// Edges torn by a move, awaiting hand-redraw (fix ①/③); the front item's params
    /// are mirrored into `context`.
    pub redraw_queue: Vec<RedrawItem>,
}

/// What params a finished route adopts. `Fresh` = a brand-new edge (FSM defaults);
/// `MoveRedraw` = redrawing a relocated edge, carrying its ORIGINAL params so a moved
/// plastic/weighted/mod edge is not silently degraded to a default edge (fix ①, §4.2).
#[derive(Default)]
pub enum RouteContext {
    #[default]
    Fresh,
    MoveRedraw(EdgeParams),
}

/// Mirrors `place_edge`'s tail args so a route can be committed with non-default params.
#[derive(Debug, Clone, PartialEq)]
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

/// One edge the player must hand-redraw after a move; `from`/`to` are the endpoints
/// (the moved end already swapped to the destination), `params` the original edge's.
#[derive(Debug, Clone, PartialEq)]
pub struct RedrawItem {
    pub from: CellCoord,
    pub to: CellCoord,
    pub params: EdgeParams,
}

/// Split fraction: the 2D viewport takes this fraction of the window width, the 3D
/// viewport the rest (§5.3 — divider is draggable via `drag_divider`).
#[derive(Resource)]
pub struct Split {
    pub frac: f32,
}
impl Default for Split {
    fn default() -> Self {
        Self { frac: 0.6 }
    }
}

/// True while the user is dragging the 2D|3D divider (so `pointer_interaction` ignores
/// that drag).
#[derive(Resource, Default)]
pub struct DividerDrag(pub bool);

/// One-shot request to frame BOTH cameras on the current content (set by the Fit
/// button, the `F` key, on load, on layer change). Consumed by `apply_fit`.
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
