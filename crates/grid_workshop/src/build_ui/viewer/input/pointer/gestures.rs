//! Pure gesture decisions: `(world state, gesture input) → Outcome enum`.
//! The Bevy dispatcher in the example matches on the outcome and applies it.
//!
//! Honest-test discipline: these functions take refs/values (no `Res`/`World`)
//! so unit tests construct the inputs directly. They MUTATE NOTHING — every
//! intended side effect is encoded in the returned variant.

use crate::build_ui::fixture::FixedPinSet;
use crate::build_ui::kind_policy::{swap_action, SwapAction};
use crate::build_ui::viewer::state::{movability_reason, EdgeParams, RedrawItem};
use crate::{CellContents, CellCoord, Grid, NeuronKind, Routes};

/// What a body-press release means when the user drags from a neuron onto another cell.
#[derive(Debug, Clone, PartialEq)]
pub enum MoveOutcome {
    /// Press → release without crossing the drag threshold; this was a click, not a move.
    Click,
    /// Drag ended off the 2D grid (no cell under the release cursor).
    OffGrid,
    /// `src` is a fixed I/O pin — pins are connectable, not relocatable.
    RejectedPin,
    /// `src` is not a free neuron (was deleted mid-drag, etc.).
    RejectedNotNeuron,
    /// `src` has a property that blocks the limited-move guard.
    RejectedMovability { reason: String },
    /// Destination cell is occupied by a neuron.
    RejectedDestOccupied { dest: CellCoord },
    /// Destination cell is grid-empty but has a wire running through it (mirrors
    /// the original `dest_free = grid.empty && routes.edge_at_wire_cell.is_none()`
    /// guard at eval_viewer.rs:1333-1334; placing a neuron on a wire cell would
    /// corrupt routing).
    RejectedDestWireOccupied { dest: CellCoord },
    /// Destination equals source — no-op.
    NoopSameCell,
    /// Relocate `src → dest`, replay the listed edges with original params after.
    Relocate {
        src: CellCoord,
        dest: CellCoord,
        kind: NeuronKind,
        items: Vec<RedrawItem>,
    },
}

/// Decide what a body-drag release means. **Mutates nothing.**
///
/// - `moved`: whether the cursor crossed the click-vs-drag threshold.
/// - `src`: the neuron the press started on.
/// - `dest`: the cell the release landed on (`None` if off-grid).
pub fn try_move(
    moved: bool,
    src: CellCoord,
    dest: Option<CellCoord>,
    grid: &Grid,
    routes: &Routes,
    fixed: &FixedPinSet,
) -> MoveOutcome {
    if !moved {
        return MoveOutcome::Click;
    }
    if fixed.contains(src) {
        return MoveOutcome::RejectedPin;
    }
    let kind = match grid.get(src) {
        CellContents::Neuron(k) => k,
        _ => return MoveOutcome::RejectedNotNeuron,
    };
    if let Some(reason) = movability_reason(routes, src) {
        return MoveOutcome::RejectedMovability { reason };
    }
    let Some(dest) = dest else { return MoveOutcome::OffGrid; };
    if dest == src {
        return MoveOutcome::NoopSameCell;
    }
    if !matches!(grid.get(dest), CellContents::Empty) {
        return MoveOutcome::RejectedDestOccupied { dest };
    }
    if routes.edge_at_wire_cell(dest).is_some() {
        return MoveOutcome::RejectedDestWireOccupied { dest };
    }
    let mut items: Vec<RedrawItem> = Vec::new();
    for &eid in routes.edges_at_endpoint(src) {
        let edge = routes.get(eid).expect("endpoint edge exists");
        let root = edge.tree.root();
        let leaf = edge.tree.leaves().next().expect("movable => single leaf").1;
        let src_is_root = root == src;
        let other = if src_is_root { leaf } else { root };
        let (from, to) = if src_is_root { (dest, other) } else { (other, dest) };
        items.push(RedrawItem {
            from,
            to,
            params: EdgeParams {
                d: edge.thickness_d,
                weight: edge.weight,
                plastic: edge.plastic,
                mod_source: edge.mod_source,
            },
        });
    }
    MoveOutcome::Relocate { src, dest, kind, items }
}

/// What the Delete key means in the current selection / mode state.
/// Mirrors the original `handle_delete_key` (eval_viewer.rs pre-Task-8): no
/// "neuron-gone" / "edge-gone" distinction — if the selection points at
/// something that's not there anymore, the dispatcher just calls the real
/// op (`EdgeOps::remove_neuron` / `Routes::remove_edge`) and logs its Err.
#[derive(Debug, Clone, PartialEq)]
pub enum DeleteOutcome {
    /// Routing chain active or redraw queue draining — Delete is ignored.
    GatedByRouting,
    /// Nothing is selected.
    NoSelection,
    /// Selected cell is a fixed I/O pin — pop a reject toast.
    RejectedFixedPin,
    /// Delete this neuron (cascades its incident edges). If the neuron is gone,
    /// the dispatcher's `remove_neuron` call will Err and warn — matches original.
    DeleteNeuron { cell: CellCoord },
    /// Delete this edge. If the edge is gone, `remove_edge` returns `None` — matches original.
    DeleteEdge { eid: crate::EdgeId },
}

pub fn try_delete(
    selection: Option<crate::build_ui::viewer::state::Selection>,
    routing_active: bool,
    redraw_queue_nonempty: bool,
    fixed: &FixedPinSet,
) -> DeleteOutcome {
    if routing_active || redraw_queue_nonempty {
        return DeleteOutcome::GatedByRouting;
    }
    use crate::build_ui::viewer::state::Selection;
    match selection {
        None => DeleteOutcome::NoSelection,
        Some(Selection::Neuron(cell)) => {
            if fixed.contains(cell) {
                DeleteOutcome::RejectedFixedPin
            } else {
                DeleteOutcome::DeleteNeuron { cell }
            }
        }
        Some(Selection::Edge(eid)) => DeleteOutcome::DeleteEdge { eid },
    }
}

/// What a rack-swatch drop on `dest` means. Mirrors `kind_policy::swap_action`'s
/// reality: only `InPlace` / `RejectFixedPin` exist as kind-policy decisions;
/// the `replace_kind` side effect (plastic-edge demotion) is observed *after*
/// the mutation in the dispatcher, not pre-decided here.
#[derive(Debug, Clone, PartialEq)]
pub enum RackDropOutcome {
    /// `dest` is None — released over egui / off-grid.
    OffGrid,
    /// Drop on a fixed I/O pin (cell already holds a fixed pin, or `swap_action`
    /// said `RejectFixedPin` for an occupied fixed-pin cell).
    RejectedFixedPin { dest: CellCoord },
    /// Drop on an empty cell that has a wire running through it — can't paint.
    OnWire { dest: CellCoord },
    /// Drop on a free empty cell — place this kind there.
    PlaceFree { dest: CellCoord, kind: NeuronKind },
    /// Drop on an existing free neuron — `replace_kind` in place. `from_kind == to_kind`
    /// is allowed; the dispatcher records history unconditionally (no short-circuit).
    SwapInPlace { dest: CellCoord, from_kind: NeuronKind, to_kind: NeuronKind },
}

pub fn try_rack_drop(
    armed: NeuronKind,
    dest: Option<CellCoord>,
    grid: &Grid,
    routes: &Routes,
    fixed: &FixedPinSet,
) -> RackDropOutcome {
    let Some(dest) = dest else { return RackDropOutcome::OffGrid; };
    match grid.get(dest) {
        CellContents::Neuron(existing) => match try_swap(existing, armed, fixed.contains(dest)) {
            SwapOutcome::RejectFixedPin => RackDropOutcome::RejectedFixedPin { dest },
            SwapOutcome::InPlace => RackDropOutcome::SwapInPlace {
                dest,
                from_kind: existing,
                to_kind: armed,
            },
        },
        CellContents::Empty => {
            if routes.edge_at_wire_cell(dest).is_some() {
                RackDropOutcome::OnWire { dest }
            } else {
                RackDropOutcome::PlaceFree { dest, kind: armed }
            }
        }
    }
}

/// Resolved swap decision for a rack-swatch drop on an OCCUPIED cell.
/// Thin wrapper over `kind_policy::swap_action(old, new, is_fixed_pin)`.
#[derive(Debug, Clone, PartialEq)]
pub enum SwapOutcome {
    /// Drop is on a fixed I/O pin — refuse.
    RejectFixedPin,
    /// Apply `replace_kind(dest, to_kind)` in place. The dispatcher records history
    /// and reads `impact.demoted_plastic` for the toast (mirrors original behavior).
    InPlace,
}

pub fn try_swap(
    from_kind: NeuronKind,
    to_kind: NeuronKind,
    is_fixed_pin: bool,
) -> SwapOutcome {
    match swap_action(from_kind, to_kind, is_fixed_pin) {
        SwapAction::RejectFixedPin => SwapOutcome::RejectFixedPin,
        SwapAction::InPlace => SwapOutcome::InPlace,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_ui::fixture::build_whole_ant;
    use crate::{CellContents, EdgeOps, Grid, NeuronKind, PathEndpoint, PathTree, Routes};

    fn world() -> (Grid, Routes, FixedPinSet) {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        let fixed = build_whole_ant(&mut grid, &mut routes);
        (grid, routes, fixed)
    }

    fn first_sensor(grid: &Grid) -> CellCoord {
        let mut cs: Vec<CellCoord> = grid
            .occupied_cells()
            .filter(|(_, ct)| matches!(ct, CellContents::Neuron(NeuronKind::SensorOn)))
            .map(|(c, _)| c)
            .collect();
        cs.sort_by_key(|c| (c.layer, c.x, c.y));
        cs.into_iter().next().expect("whole-ant has sensors")
    }

    fn empty_near(grid: &Grid, near: CellCoord, off: (i32, i32)) -> CellCoord {
        let c = CellCoord::new(near.layer, near.x + off.0, near.y + off.1);
        assert!(matches!(grid.get(c), CellContents::Empty), "expected empty at {:?}", c);
        c
    }

    fn place(grid: &mut Grid, routes: &mut Routes, c: CellCoord, k: NeuronKind) {
        let mut ops = EdgeOps::new(grid, routes);
        ops.place_neuron(c, k).expect("place");
    }

    #[test]
    fn no_drag_classifies_as_click() {
        let (mut g, mut r, fx) = world();
        let c = empty_near(&g, first_sensor(&g), (3, 0));
        place(&mut g, &mut r, c, NeuronKind::InterExc);
        let dest = empty_near(&g, c, (1, 0));
        assert_eq!(try_move(false, c, Some(dest), &g, &r, &fx), MoveOutcome::Click);
    }

    #[test]
    fn release_off_grid_returns_off_grid() {
        let (mut g, mut r, fx) = world();
        let c = empty_near(&g, first_sensor(&g), (3, 0));
        place(&mut g, &mut r, c, NeuronKind::InterExc);
        assert_eq!(try_move(true, c, None, &g, &r, &fx), MoveOutcome::OffGrid);
    }

    #[test]
    fn drag_from_fixed_pin_is_rejected() {
        let (g, r, fx) = world();
        let pin = first_sensor(&g);
        let dest = empty_near(&g, pin, (2, 0));
        assert_eq!(try_move(true, pin, Some(dest), &g, &r, &fx), MoveOutcome::RejectedPin);
    }

    #[test]
    fn drag_from_empty_cell_is_rejected_not_neuron() {
        let (g, r, fx) = world();
        let empty = empty_near(&g, first_sensor(&g), (3, 0));
        let dest = empty_near(&g, empty, (1, 0));
        assert_eq!(
            try_move(true, empty, Some(dest), &g, &r, &fx),
            MoveOutcome::RejectedNotNeuron
        );
    }

    #[test]
    fn drag_to_same_cell_is_noop() {
        let (mut g, mut r, fx) = world();
        let c = empty_near(&g, first_sensor(&g), (3, 0));
        place(&mut g, &mut r, c, NeuronKind::InterExc);
        assert_eq!(try_move(true, c, Some(c), &g, &r, &fx), MoveOutcome::NoopSameCell);
    }

    #[test]
    fn drag_to_occupied_cell_is_rejected() {
        let (mut g, mut r, fx) = world();
        let a = empty_near(&g, first_sensor(&g), (3, 0));
        let b = empty_near(&g, a, (1, 0));
        place(&mut g, &mut r, a, NeuronKind::InterExc);
        place(&mut g, &mut r, b, NeuronKind::InterInh);
        assert_eq!(
            try_move(true, a, Some(b), &g, &r, &fx),
            MoveOutcome::RejectedDestOccupied { dest: b }
        );
    }

    #[test]
    fn drag_to_wire_occupied_cell_is_rejected() {
        // Preserves original eval_viewer.rs:1333-1334 guard: empty-in-grid but
        // wire-occupied cells are NOT valid move destinations.
        let (mut g, mut r, fx) = world();
        let sensor = first_sensor(&g);
        let a = empty_near(&g, sensor, (3, 0));
        let b = empty_near(&g, sensor, (5, 0));
        let mid = CellCoord::new(a.layer, a.x + 1, a.y); // wire cell between a and b
        let mover = empty_near(&g, sensor, (3, 2));
        place(&mut g, &mut r, a, NeuronKind::InterExc);
        place(&mut g, &mut r, b, NeuronKind::InterInh);
        place(&mut g, &mut r, mover, NeuronKind::InterExc);
        let path = PathTree::from_path(vec![a, mid, b]).unwrap();
        {
            let mut ops = EdgeOps::new(&mut g, &mut r);
            ops.place_edge(path, 1.0, 1.0, false, None).unwrap();
        }
        assert!(matches!(g.get(mid), CellContents::Empty));
        assert!(r.edge_at_wire_cell(mid).is_some(), "mid must be wire-occupied");
        assert_eq!(
            try_move(true, mover, Some(mid), &g, &r, &fx),
            MoveOutcome::RejectedDestWireOccupied { dest: mid }
        );
    }

    #[test]
    fn drag_free_neuron_no_edges_relocates_with_empty_items() {
        let (mut g, mut r, fx) = world();
        let a = empty_near(&g, first_sensor(&g), (3, 0));
        let dest = empty_near(&g, a, (1, 0));
        place(&mut g, &mut r, a, NeuronKind::InterExc);
        match try_move(true, a, Some(dest), &g, &r, &fx) {
            MoveOutcome::Relocate { src, dest: d, kind, items } => {
                assert_eq!(src, a);
                assert_eq!(d, dest);
                assert_eq!(kind, NeuronKind::InterExc);
                assert!(items.is_empty(), "no edges yet");
            }
            other => panic!("expected Relocate, got {:?}", other),
        }
    }

    #[test]
    fn drag_neuron_with_single_leaf_edge_relocates_and_captures_redraw_item() {
        let (mut g, mut r, fx) = world();
        let a = empty_near(&g, first_sensor(&g), (3, 0));
        let b = empty_near(&g, a, (2, 0));
        let dest = empty_near(&g, a, (0, 2));
        place(&mut g, &mut r, a, NeuronKind::InterExc);
        place(&mut g, &mut r, b, NeuronKind::InterInh);
        let path = PathTree::from_path(vec![a, CellCoord::new(a.layer, a.x + 1, a.y), b]).unwrap();
        {
            let mut ops = EdgeOps::new(&mut g, &mut r);
            ops.place_edge(path, 1.0, 1.0, false, None).unwrap();
        }
        match try_move(true, a, Some(dest), &g, &r, &fx) {
            MoveOutcome::Relocate { items, .. } => {
                assert_eq!(items.len(), 1);
                // The moved end swaps to `dest`; the OTHER endpoint stays as b.
                assert!(items[0].from == dest || items[0].to == dest);
                assert!(items[0].from == b || items[0].to == b);
            }
            other => panic!("expected Relocate, got {:?}", other),
        }
    }

    #[test]
    fn drag_neuron_with_plastic_edge_is_rejected_by_movability() {
        // Engine invariant (routes.rs:131-137): `plastic == mod_source.is_some()`.
        // To build a plastic edge we need a Modulator at some cell + pass it as mod_source.
        let (mut g, mut r, fx) = world();
        let sensor = first_sensor(&g);
        let a = empty_near(&g, sensor, (3, 0));
        let b = empty_near(&g, sensor, (5, 0));
        let modu = empty_near(&g, sensor, (7, 0));
        place(&mut g, &mut r, a, NeuronKind::InterExc);
        place(&mut g, &mut r, b, NeuronKind::InterInh);
        place(&mut g, &mut r, modu, NeuronKind::Modulator);
        let path = PathTree::from_path(vec![a, CellCoord::new(a.layer, a.x + 1, a.y), b]).unwrap();
        {
            let mut ops = EdgeOps::new(&mut g, &mut r);
            ops.place_edge(path, 1.0, 1.0, /* plastic */ true, Some(PathEndpoint(modu))).unwrap();
        }
        let dest = empty_near(&g, a, (0, 2));
        match try_move(true, a, Some(dest), &g, &r, &fx) {
            MoveOutcome::RejectedMovability { reason } => {
                assert!(reason.contains("plastic"), "reason was {:?}", reason);
            }
            other => panic!("expected RejectedMovability, got {:?}", other),
        }
    }

    use crate::build_ui::viewer::state::Selection;

    #[test]
    fn delete_during_routing_is_gated() {
        let (_g, _r, fx) = world();
        assert_eq!(try_delete(None, true, false, &fx), DeleteOutcome::GatedByRouting);
        assert_eq!(try_delete(None, false, true, &fx), DeleteOutcome::GatedByRouting);
    }

    #[test]
    fn delete_with_no_selection_is_no_selection() {
        let (_g, _r, fx) = world();
        assert_eq!(try_delete(None, false, false, &fx), DeleteOutcome::NoSelection);
    }

    #[test]
    fn delete_on_fixed_pin_rejects() {
        let (g, _r, fx) = world();
        let pin = first_sensor(&g);
        assert_eq!(
            try_delete(Some(Selection::Neuron(pin)), false, false, &fx),
            DeleteOutcome::RejectedFixedPin
        );
    }

    #[test]
    fn delete_on_free_neuron_returns_delete_neuron() {
        let (g, _r, fx) = world();
        let c = empty_near(&g, first_sensor(&g), (3, 0));
        // try_delete does NOT inspect grid state — it trusts the dispatcher to call
        // the real op and surface its Err if the neuron is gone. Matches original
        // handle_delete_key behavior.
        assert_eq!(
            try_delete(Some(Selection::Neuron(c)), false, false, &fx),
            DeleteOutcome::DeleteNeuron { cell: c }
        );
    }

    #[test]
    fn delete_on_edge_selection_returns_delete_edge() {
        let (_g, _r, fx) = world();
        let bogus = crate::EdgeId::default();
        // Same trust model: classifier doesn't care if the edge exists; dispatcher's
        // `remove_edge(eid)` returns `Option<Edge>` which is None on stale ids.
        assert_eq!(
            try_delete(Some(Selection::Edge(bogus)), false, false, &fx),
            DeleteOutcome::DeleteEdge { eid: bogus }
        );
    }

    #[test]
    fn rack_drop_off_grid_returns_off_grid() {
        let (g, r, fx) = world();
        assert_eq!(
            try_rack_drop(NeuronKind::InterExc, None, &g, &r, &fx),
            RackDropOutcome::OffGrid
        );
    }

    #[test]
    fn rack_drop_on_fixed_pin_is_rejected() {
        let (g, r, fx) = world();
        let pin = first_sensor(&g);
        assert_eq!(
            try_rack_drop(NeuronKind::InterExc, Some(pin), &g, &r, &fx),
            RackDropOutcome::RejectedFixedPin { dest: pin }
        );
    }

    #[test]
    fn rack_drop_on_empty_cell_places_free() {
        let (g, r, fx) = world();
        let c = empty_near(&g, first_sensor(&g), (3, 0));
        assert_eq!(
            try_rack_drop(NeuronKind::InterInh, Some(c), &g, &r, &fx),
            RackDropOutcome::PlaceFree { dest: c, kind: NeuronKind::InterInh }
        );
    }

    #[test]
    fn rack_drop_on_wire_cell_rejects() {
        // Place two free neurons + connect with an edge whose interior cell is
        // empty-in-grid but wire-occupied. Drop a rack swatch on that wire cell.
        let (mut g, mut r, fx) = world();
        let sensor = first_sensor(&g);
        let a = empty_near(&g, sensor, (3, 0));
        let b = empty_near(&g, sensor, (5, 0));
        place(&mut g, &mut r, a, NeuronKind::InterExc);
        place(&mut g, &mut r, b, NeuronKind::InterInh);
        let mid = CellCoord::new(a.layer, a.x + 1, a.y);
        let path = PathTree::from_path(vec![a, mid, b]).unwrap();
        {
            let mut ops = EdgeOps::new(&mut g, &mut r);
            ops.place_edge(path, 1.0, 1.0, false, None).unwrap();
        }
        assert!(matches!(g.get(mid), CellContents::Empty), "mid must be empty-in-grid");
        assert!(r.edge_at_wire_cell(mid).is_some(), "mid must be wire-occupied");
        assert_eq!(
            try_rack_drop(NeuronKind::InterExc, Some(mid), &g, &r, &fx),
            RackDropOutcome::OnWire { dest: mid }
        );
    }

    #[test]
    fn rack_drop_on_free_neuron_is_swap_in_place() {
        let (mut g, mut r, fx) = world();
        let c = empty_near(&g, first_sensor(&g), (3, 0));
        place(&mut g, &mut r, c, NeuronKind::InterExc);
        assert_eq!(
            try_rack_drop(NeuronKind::InterInh, Some(c), &g, &r, &fx),
            RackDropOutcome::SwapInPlace {
                dest: c,
                from_kind: NeuronKind::InterExc,
                to_kind: NeuronKind::InterInh,
            }
        );
    }

    #[test]
    fn rack_drop_same_kind_on_existing_free_neuron_still_returns_swap_in_place() {
        let (mut g, mut r, fx) = world();
        let c = empty_near(&g, first_sensor(&g), (3, 0));
        place(&mut g, &mut r, c, NeuronKind::InterExc);
        assert_eq!(
            try_rack_drop(NeuronKind::InterExc, Some(c), &g, &r, &fx),
            RackDropOutcome::SwapInPlace {
                dest: c,
                from_kind: NeuronKind::InterExc,
                to_kind: NeuronKind::InterExc,
            }
        );
    }

    #[test]
    fn try_swap_same_kind_among_free_is_in_place() {
        assert_eq!(
            try_swap(NeuronKind::InterExc, NeuronKind::InterExc, false),
            SwapOutcome::InPlace
        );
    }

    #[test]
    fn try_swap_different_free_kinds_is_in_place() {
        assert_eq!(
            try_swap(NeuronKind::InterExc, NeuronKind::InterInh, false),
            SwapOutcome::InPlace
        );
        assert_eq!(
            try_swap(NeuronKind::Modulator, NeuronKind::InterExc, false),
            SwapOutcome::InPlace
        );
    }

    #[test]
    fn try_swap_on_fixed_pin_rejects() {
        assert_eq!(
            try_swap(NeuronKind::SensorOn, NeuronKind::InterExc, true),
            SwapOutcome::RejectFixedPin
        );
        assert_eq!(
            try_swap(NeuronKind::Motor, NeuronKind::InterExc, true),
            SwapOutcome::RejectFixedPin
        );
    }
}
