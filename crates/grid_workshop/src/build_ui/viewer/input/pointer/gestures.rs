//! Pure gesture decisions: `(world state, gesture input) → Outcome enum`.
//! The Bevy dispatcher in the example matches on the outcome and applies it.
//!
//! Honest-test discipline: these functions take refs/values (no `Res`/`World`)
//! so unit tests construct the inputs directly. They MUTATE NOTHING — every
//! intended side effect is encoded in the returned variant.

use crate::build_ui::fixture::FixedPinSet;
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
    let Some(dest) = dest else { return MoveOutcome::OffGrid; };
    if fixed.contains(src) {
        return MoveOutcome::RejectedPin;
    }
    let kind = match grid.get(src) {
        CellContents::Neuron(k) => k,
        _ => return MoveOutcome::RejectedNotNeuron,
    };
    if dest == src {
        return MoveOutcome::NoopSameCell;
    }
    if !matches!(grid.get(dest), CellContents::Empty) {
        return MoveOutcome::RejectedDestOccupied { dest };
    }
    if routes.edge_at_wire_cell(dest).is_some() {
        return MoveOutcome::RejectedDestWireOccupied { dest };
    }
    if let Some(reason) = movability_reason(routes, src) {
        return MoveOutcome::RejectedMovability { reason };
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
}
