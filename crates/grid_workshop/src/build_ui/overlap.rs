//! No-overlap segment check for hand-drawn wiring: an interior cell collides with a
//! neuron, an existing wire cell, or a cell already on the in-progress chain
//! (one-edge-per-cell + no self-crossing, §3④ / no-same-layer-overlap, fix ②).

use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::core::kind::CellContents;
use crate::routing::routes::Routes;

/// True if any INTERIOR cell of the candidate path collides with a neuron, an existing
/// wire cell, or a cell already on the in-progress `chain` (one-edge-per-cell + no
/// self-crossing, §3④, fix ②). Endpoints excluded (they are the connected neurons/pins).
/// `chain` = the cells already committed in this routing pass.
pub fn segment_blocked(path: &[CellCoord], grid: &Grid, routes: &Routes, chain: &[CellCoord]) -> bool {
    if path.len() < 2 {
        return false;
    }
    path[1..path.len() - 1].iter().any(|&cell| {
        matches!(grid.get(cell), CellContents::Neuron(_))
            || routes.edge_at_wire_cell(cell).is_some()
            || chain.contains(&cell)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::kind::NeuronKind;
    use crate::routing::path_tree::PathTree;
    fn c(x: i32, y: i32) -> CellCoord {
        CellCoord::new(0, x, y)
    }

    #[test]
    fn clear_when_interior_cells_empty() {
        let (grid, routes) = (Grid::new(), Routes::new());
        let path = vec![c(0, 0), c(1, 0), c(2, 0)];
        assert!(!segment_blocked(&path, &grid, &routes, &[]));
    }
    #[test]
    fn blocked_by_occupied_neuron_in_interior() {
        let mut grid = Grid::new();
        grid.place(c(1, 0), CellContents::Neuron(NeuronKind::InterExc)).unwrap();
        let routes = Routes::new();
        assert!(segment_blocked(&vec![c(0, 0), c(1, 0), c(2, 0)], &grid, &routes, &[]));
    }
    #[test]
    fn blocked_by_existing_wire_cell() {
        let mut grid = Grid::new();
        grid.place(c(0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        grid.place(c(2, 0), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        let mut routes = Routes::new();
        let t = PathTree::from_path(vec![c(0, 0), c(1, 0), c(2, 0)]).unwrap();
        routes.place_edge(&grid, t, 1.0, 1.0, false, None).unwrap();
        // a new candidate crossing the occupied wire cell c(1,0)
        assert!(segment_blocked(&vec![c(1, 1), c(1, 0), c(1, -1)], &grid, &routes, &[]));
    }
    #[test]
    fn blocked_by_self_crossing_chain() {
        // fix ②: live segment's interior re-enters a cell already on the chain → blocked
        let (grid, routes) = (Grid::new(), Routes::new());
        let chain = vec![c(0, 0), c(1, 0), c(2, 0)]; // already laid this pass
        let path = vec![c(2, 0), c(1, 0), c(1, 1)]; // curls back through chain cell (1,0)
        assert!(segment_blocked(&path, &grid, &routes, &chain));
    }
}
