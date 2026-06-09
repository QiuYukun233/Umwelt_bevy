//! Auto-router: 6-connected, single-target, weighted (Dijkstra) shortest physical
//! length, cross-layer capable.
//!
//! Spec: `docs/superpowers/specs/2026-06-03-cross-layer-connect-routing-design.md`.
//! See [`route`] for the full contract.

use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::core::kind::CellContents;
use crate::routing::path_tree::segment_length_um;
use crate::routing::routes::Routes;
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::ops::RangeInclusive;

/// How many cells to expand beyond the x/y bounding box of `from`/`to` when
/// bounding the search on the unbounded sparse grid.
const SEARCH_MARGIN: i32 = 12;

/// How many layers to expand beyond the `from`/`to` layer span, so "go up and
/// over an obstacle" detours exist. Layers are 2× the cost of same-layer steps
/// and the structure is functionally layered, so a small window suffices.
/// (spec §3: the one tunable; bump only if playtest finds an unroutable case.)
const LAYER_MARGIN: i32 = 1;

/// Dijkstra frontier entry. Total order = (cost, then (layer, x, y)) so the
/// priority-queue pop order is fully deterministic — half of what makes the
/// returned path reproducible (the other half is strict-`<` relaxation below).
#[derive(Clone, Copy)]
struct Frontier {
    cost: f32,
    cell: CellCoord,
}
impl PartialEq for Frontier {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Frontier {}
impl Ord for Frontier {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cost
            .total_cmp(&other.cost)
            .then(self.cell.layer.cmp(&other.cell.layer))
            .then(self.cell.x.cmp(&other.cell.x))
            .then(self.cell.y.cmp(&other.cell.y))
    }
}
impl PartialOrd for Frontier {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The six axis-aligned neighbours: ±x, ±y on the same layer, and ±1 layer.
fn six_neighbors(c: CellCoord) -> [CellCoord; 6] {
    [
        CellCoord::new(c.layer, c.x + 1, c.y),
        CellCoord::new(c.layer, c.x - 1, c.y),
        CellCoord::new(c.layer, c.x, c.y + 1),
        CellCoord::new(c.layer, c.x, c.y - 1),
        CellCoord::new(c.layer + 1, c.x, c.y),
        CellCoord::new(c.layer - 1, c.x, c.y),
    ]
}

/// Inclusive search window for the router, in cell coordinates. The front-end passes
/// the workshop work frame (Q5c-A); [`route`] derives it from the from/to bounding box
/// expanded by `SEARCH_MARGIN`/`LAYER_MARGIN`, preserving legacy behavior exactly.
#[derive(Debug, Clone)]
pub struct SearchBounds {
    pub x: RangeInclusive<i32>,
    pub y: RangeInclusive<i32>,
    pub layer: RangeInclusive<i32>,
}

impl SearchBounds {
    /// The legacy window: from/to bbox expanded by `m_xy` (x,y) and `m_l` (layer).
    pub fn from_endpoints_with_margins(from: CellCoord, to: CellCoord, m_xy: i32, m_l: i32) -> Self {
        SearchBounds {
            x: (from.x.min(to.x) - m_xy)..=(from.x.max(to.x) + m_xy),
            y: (from.y.min(to.y) - m_xy)..=(from.y.max(to.y) + m_xy),
            layer: (from.layer.min(to.layer) - m_l)..=(from.layer.max(to.layer) + m_l),
        }
    }
    #[inline]
    pub fn contains(&self, c: CellCoord) -> bool {
        self.x.contains(&c.x) && self.y.contains(&c.y) && self.layer.contains(&c.layer)
    }
}

/// Auto-route a wire between two neurons on any layers. Returns the full cell
/// path INCLUDING both endpoints (ready for `PathTree::from_path`), or `None` if
/// no route exists within the bounded search region.
///
/// 6-connected, single-target, **weighted shortest physical length** (Dijkstra):
/// each step's cost is its physical length via [`segment_length_um`] — same-layer
/// = `CELL_PITCH_UM`, cross-layer = `LAYER_HEIGHT_UM`. Weighting (not raw BFS) is
/// load-bearing: BFS minimises step count, and since a layer hop is 2× the cost,
/// in the presence of obstacles BFS would pick "fewer-steps-but-physically-longer"
/// cross-layer detours, yielding non-cost-optimal wire. Cost-optimal routing is
/// the core of the game, so the auto-router must preserve it. With equal weights
/// Dijkstra ≡ BFS, so same-layer results don't regress.
///
/// Intermediate cells must be free for wire (Empty in grid AND not already
/// carrying an edge); the target endpoint is always allowed. Search is bounded to
/// the `from`/`to` bounding box expanded by `SEARCH_MARGIN` (x, y) and
/// `LAYER_MARGIN` (layer), so it terminates on the unbounded grid.
///
/// Returns `None` when `from == to` (degenerate self-edge) or `to` is unreachable
/// within the bounded region.
pub fn route(
    grid: &Grid,
    routes: &Routes,
    from: CellCoord,
    to: CellCoord,
) -> Option<Vec<CellCoord>> {
    let bounds = SearchBounds::from_endpoints_with_margins(from, to, SEARCH_MARGIN, LAYER_MARGIN);
    route_within(grid, routes, from, to, &bounds)
}

/// As [`route`], but confined to a caller-supplied `bounds` (the workshop work frame,
/// Q5c-A) instead of the from/to bbox±margins. `route` is the legacy wrapper that
/// reconstructs the historical bounds, so existing callers are byte-identical.
pub fn route_within(
    grid: &Grid,
    routes: &Routes,
    from: CellCoord,
    to: CellCoord,
    bounds: &SearchBounds,
) -> Option<Vec<CellCoord>> {
    if from == to {
        return None;
    }

    let mut dist: HashMap<CellCoord, f32> = HashMap::new();
    let mut came_from: HashMap<CellCoord, CellCoord> = HashMap::new();
    let mut finalized: HashSet<CellCoord> = HashSet::new();
    let mut heap: BinaryHeap<Reverse<Frontier>> = BinaryHeap::new();

    dist.insert(from, 0.0);
    heap.push(Reverse(Frontier { cost: 0.0, cell: from }));

    while let Some(Reverse(Frontier { cost, cell })) = heap.pop() {
        if cell == to {
            // Reconstruct from `to` back to `from`.
            let mut path = vec![to];
            let mut node = to;
            while node != from {
                node = came_from[&node];
                path.push(node);
            }
            path.reverse();
            return Some(path);
        }
        if !finalized.insert(cell) {
            continue; // stale duplicate; already finalized at a lower cost
        }

        for nb in six_neighbors(cell) {
            if finalized.contains(&nb) {
                continue;
            }
            if !bounds.contains(nb) {
                continue;
            }
            // Traversability: the target endpoint is always allowed; every other
            // cell must be free for wire. (Unchanged from the same-layer router.)
            let traversable = if nb == to {
                true
            } else {
                grid.get(nb) == CellContents::Empty && routes.edge_at_wire_cell(nb).is_none()
            };
            if !traversable {
                continue;
            }
            let nd = cost + segment_length_um(cell, nb);
            // Strict-`<` relaxation: update the predecessor ONLY on strictly
            // smaller cost. On equal cost we must NOT overwrite — otherwise the
            // first-relaxer (i.e. insertion/processing order) wins from the back
            // door and the (layer,x,y) tie-break is defeated (spec §3).
            let better = match dist.get(&nb) {
                None => true,
                Some(&d) => nd < d,
            };
            if better {
                dist.insert(nb, nd);
                came_from.insert(nb, cell);
                heap.push(Reverse(Frontier { cost: nd, cell: nb }));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::kind::NeuronKind;
    use crate::routing::ops::EdgeOps;
    use crate::routing::path_tree::PathTree;
    use crate::routing::routes::Routes;

    fn c(layer: i32, x: i32, y: i32) -> CellCoord {
        CellCoord::new(layer, x, y)
    }

    /// Build a grid with neurons placed at the given coords.
    fn setup(coords: &[(CellCoord, NeuronKind)]) -> (Grid, Routes) {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            for (coord, kind) in coords {
                ops.place_neuron(*coord, *kind).unwrap();
            }
        }
        (grid, routes)
    }

    // -----------------------------------------------------------------------
    // route_within: frame-bounded search (Q5c-A)
    // -----------------------------------------------------------------------
    #[test]
    fn route_within_equals_route_when_bounds_are_default_margins() {
        // Parity: route_within with the SAME bbox±margins route() uses internally
        // returns the identical path. (Guards the wrapper refactor.)
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 4, 0), NeuronKind::Motor),
        ]);
        let from = c(0, 0, 0);
        let to = c(0, 4, 0);
        let bounds = SearchBounds::from_endpoints_with_margins(from, to, SEARCH_MARGIN, LAYER_MARGIN);
        assert_eq!(
            route(&grid, &routes, from, to),
            route_within(&grid, &routes, from, to, &bounds)
        );
    }

    #[test]
    fn route_within_tight_frame_excludes_detour() {
        // A wall at x=1..=3 on y=0 forces a y-detour; a frame pinned to y==0 cannot
        // contain it → None; loosening y by 1 lets it through.
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 4, 0), NeuronKind::Motor),
            (c(0, 1, 0), NeuronKind::InterExc),
            (c(0, 2, 0), NeuronKind::InterExc),
            (c(0, 3, 0), NeuronKind::InterExc),
        ]);
        let from = c(0, 0, 0);
        let to = c(0, 4, 0);
        let tight = SearchBounds { x: -1..=5, y: 0..=0, layer: 0..=0 };
        assert!(route_within(&grid, &routes, from, to, &tight).is_none());
        let loose = SearchBounds { x: -1..=5, y: -1..=1, layer: 0..=0 };
        assert!(route_within(&grid, &routes, from, to, &loose).is_some());
    }

    // -----------------------------------------------------------------------
    // Test 1: Straight clear path
    // -----------------------------------------------------------------------
    #[test]
    fn straight_clear_path() {
        // from=(0,0,0), to=(0,4,0) — 3 empty cells in between.
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 4, 0), NeuronKind::Motor),
        ]);

        let path = route(&grid, &routes, c(0, 0, 0), c(0, 4, 0))
            .expect("straight clear path must succeed");

        // Correct endpoints.
        assert_eq!(*path.first().unwrap(), c(0, 0, 0));
        assert_eq!(*path.last().unwrap(), c(0, 4, 0));

        // Expected length: 5 cells (0→1→2→3→4).
        assert_eq!(path.len(), 5);

        // Contiguity: each consecutive pair differs by exactly 1 in one axis.
        for w in path.windows(2) {
            let (a, b) = (w[0], w[1]);
            let dx = (a.x - b.x).abs();
            let dy = (a.y - b.y).abs();
            assert_eq!(dx + dy, 1, "path not contiguous between {:?} and {:?}", a, b);
            assert_eq!(a.layer, b.layer, "layer must not change");
        }

        // Every intermediate cell is Empty in the grid.
        for &cell in &path[1..path.len() - 1] {
            assert_eq!(
                grid.get(cell),
                CellContents::Empty,
                "intermediate cell {:?} is not Empty",
                cell
            );
        }
    }

    // -----------------------------------------------------------------------
    // Test 2: Detour around blocking neurons
    // -----------------------------------------------------------------------
    #[test]
    fn detour_around_blocking_neurons() {
        // Layout (layer 0, top-down view on y=0 row):
        //   from=(0,0,0), to=(0,4,0)
        //   obstacles at (0,1,0),(0,2,0),(0,3,0) — block the straight path on y=0
        //   gap left open at y=1 (so router goes (0,0,0)→(0,0,1)→…→(0,4,1)→(0,4,0))
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 4, 0), NeuronKind::Motor),
            (c(0, 1, 0), NeuronKind::InterExc),
            (c(0, 2, 0), NeuronKind::InterExc),
            (c(0, 3, 0), NeuronKind::InterExc),
        ]);

        let path = route(&grid, &routes, c(0, 0, 0), c(0, 4, 0))
            .expect("detour path must exist");

        assert_eq!(*path.first().unwrap(), c(0, 0, 0));
        assert_eq!(*path.last().unwrap(), c(0, 4, 0));

        // Straight path would be length 5; detour must be longer.
        assert!(path.len() > 5, "detour path should be longer than straight");

        // Contiguity.
        for w in path.windows(2) {
            let (a, b) = (w[0], w[1]);
            let dx = (a.x - b.x).abs();
            let dy = (a.y - b.y).abs();
            assert_eq!(dx + dy, 1);
            assert_eq!(a.layer, b.layer);
        }

        // All intermediate cells must be empty (not neurons).
        let obstacle_cells: HashSet<CellCoord> =
            [c(0, 1, 0), c(0, 2, 0), c(0, 3, 0)].into();
        for &cell in &path[1..path.len() - 1] {
            assert!(
                !obstacle_cells.contains(&cell),
                "path goes through obstacle neuron {:?}",
                cell
            );
            assert_eq!(
                grid.get(cell),
                CellContents::Empty,
                "intermediate cell {:?} is occupied",
                cell
            );
        }
    }

    // -----------------------------------------------------------------------
    // Test 3: Respects existing wire
    // -----------------------------------------------------------------------
    #[test]
    fn respects_existing_wire() {
        // Place an existing edge whose wire occupies the straight corridor on y=0.
        // Then route a second pair whose direct path would cross that wire.
        //
        // Existing edge: sensor1=(0,0,0) → wire (0,1,0),(0,2,0),(0,3,0) → motor1=(0,4,0)
        // New pair: sensor2=(0,0,2) → motor2=(0,4,2), straight path on y=2 is clear,
        // but to verify "respects wire" we place sensor2 at (0,0,0) same y=0… wait,
        // that conflicts. Let's use a cleaner layout:
        //
        // Existing edge occupies the y=0 corridor x=1,2,3.
        // New pair: from=(0,0,1), to=(0,4,1). Its "natural" straight path on y=1 is clear,
        // but we want to test that if the straight path were through wire cells it avoids them.
        //
        // Better layout: existing wire on x=2, y=0..2 occupies (0,2,1).
        // Route from=(0,0,1) to=(0,4,1): straight path goes through (0,2,1) which is a wire cell.
        //
        // Existing edge: sensor1=(0,0,0) — wire=[c(0,1,0),c(0,2,0),c(0,2,1)] — motor1=(0,2,2)
        // That would be a bend path.

        // Simpler: two sensors/motors; existing edge wire occupies (0,2,1).
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            // Existing edge participants.
            ops.place_neuron(c(0, 0, 0), NeuronKind::SensorOn).unwrap();
            ops.place_neuron(c(0, 4, 0), NeuronKind::Motor).unwrap();
            // New pair participants.
            ops.place_neuron(c(0, 0, 2), NeuronKind::SensorOn).unwrap();
            ops.place_neuron(c(0, 4, 2), NeuronKind::Motor).unwrap();

            // Existing edge: (0,0,0) → (0,1,0) → (0,2,0) → (0,2,1) → (0,2,2) → (0,3,2) → (0,4,2)
            // — wait that ends at a neuron we want for the new pair. Use (0,4,0) as the end.
            // Wire cells: (0,1,0),(0,2,0),(0,3,0) — straight path on y=0.
            let tree = PathTree::from_path(vec![
                c(0, 0, 0),
                c(0, 1, 0),
                c(0, 2, 0),
                c(0, 3, 0),
                c(0, 4, 0),
            ])
            .unwrap();
            ops.place_edge(tree, 1.0, 1.0, false, None).unwrap();
        }

        // Now place an extra obstacle so the straight y=2 path is the only short route,
        // and separately verify the existing wire isn't crossed by checking result cells.
        // Route new pair: from=(0,0,2) to=(0,4,2). Straight path on y=2 is clear.
        // But we also place neurons on y=1 (x=1,2,3) to force the path to stay on y=2.
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_neuron(c(0, 1, 1), NeuronKind::InterExc).unwrap();
            ops.place_neuron(c(0, 2, 1), NeuronKind::InterExc).unwrap();
            ops.place_neuron(c(0, 3, 1), NeuronKind::InterExc).unwrap();
        }

        let path = route(&grid, &routes, c(0, 0, 2), c(0, 4, 2))
            .expect("route for new pair must exist");

        assert_eq!(*path.first().unwrap(), c(0, 0, 2));
        assert_eq!(*path.last().unwrap(), c(0, 4, 2));

        // The wire cells of the existing edge.
        let existing_wire_cells: HashSet<CellCoord> = [
            c(0, 1, 0),
            c(0, 2, 0),
            c(0, 3, 0),
        ]
        .into();

        // None of the intermediate cells in the new path should be occupied wire cells.
        for &cell in &path[1..path.len() - 1] {
            assert!(
                !existing_wire_cells.contains(&cell),
                "new path crosses existing wire cell {:?}",
                cell
            );
            assert!(
                routes.edge_at_wire_cell(cell).is_none(),
                "new path cell {:?} is already occupied by a wire",
                cell
            );
        }

        // Contiguity check.
        for w in path.windows(2) {
            let (a, b) = (w[0], w[1]);
            assert_eq!((a.x - b.x).abs() + (a.y - b.y).abs(), 1);
            assert_eq!(a.layer, b.layer);
        }
    }

    // -----------------------------------------------------------------------
    // Test 4: No route when target is boxed in
    // -----------------------------------------------------------------------
    #[test]
    fn no_route_when_boxed_in() {
        // 6-connected: must fence all SIX neighbours of `to`, including ±layer,
        // else the router escapes over the top.
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),   // from
            (c(0, 5, 5), NeuronKind::Motor),       // to
            (c(0, 4, 5), NeuronKind::InterExc),
            (c(0, 6, 5), NeuronKind::InterExc),
            (c(0, 5, 4), NeuronKind::InterExc),
            (c(0, 5, 6), NeuronKind::InterExc),
            (c(1, 5, 5), NeuronKind::InterExc),    // +layer neighbour
            (c(-1, 5, 5), NeuronKind::InterExc),   // -layer neighbour
        ]);

        let result = route(&grid, &routes, c(0, 0, 0), c(0, 5, 5));
        assert!(
            result.is_none(),
            "fully boxed-in (6 neighbours) target must return None"
        );
    }

    // -----------------------------------------------------------------------
    // Test 5: Self-edge → None (cross-layer now routes — see cross_layer_* tests)
    // -----------------------------------------------------------------------
    #[test]
    fn from_equals_to_returns_none() {
        let (grid, routes) = setup(&[(c(0, 0, 0), NeuronKind::SensorOn)]);
        assert!(
            route(&grid, &routes, c(0, 0, 0), c(0, 0, 0)).is_none(),
            "from == to must return None"
        );
    }

    // -----------------------------------------------------------------------
    // Test 6: Returned path is valid for PathTree::from_path
    // -----------------------------------------------------------------------
    #[test]
    fn path_is_valid_for_path_tree() {
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 3, 0), NeuronKind::Motor),
        ]);
        let path = route(&grid, &routes, c(0, 0, 0), c(0, 3, 0))
            .expect("clear path must succeed");

        // Must not panic; confirms path is contiguous and forms a valid tree.
        let _tree = PathTree::from_path(path).unwrap();
    }

    // -----------------------------------------------------------------------
    // Cross-layer (6-connected, weighted) tests
    // -----------------------------------------------------------------------

    #[test]
    fn cross_layer_vertical_hop() {
        // Two neurons one layer apart, directly above each other.
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(1, 0, 0), NeuronKind::Motor),
        ]);
        let path = route(&grid, &routes, c(0, 0, 0), c(1, 0, 0))
            .expect("vertical hop must route");
        assert_eq!(path, vec![c(0, 0, 0), c(1, 0, 0)]);
    }

    #[test]
    fn cross_layer_through_intermediate_layer() {
        // from L0 to L2, passing through an empty cell on L1.
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(2, 0, 0), NeuronKind::Motor),
        ]);
        let path = route(&grid, &routes, c(0, 0, 0), c(2, 0, 0))
            .expect("two-layer hop must route");
        assert_eq!(path, vec![c(0, 0, 0), c(1, 0, 0), c(2, 0, 0)]);
    }

    #[test]
    fn weighted_prefers_same_layer_at_equal_step_count() {
        // from=(0,0,0) to=(0,2,0), direct x-path blocked at (0,1,0).
        // Same-layer detour: 4 steps = 20μm. Cross-layer detour
        // (0,0,0)->(1,0,0)->(1,1,0)->(1,2,0)->(0,2,0): also 4 steps but 30μm.
        // BFS (step count) would tie; weighted Dijkstra must pick the 20μm
        // same-layer path. This is the whole reason the router is weighted.
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
            (c(0, 1, 0), NeuronKind::InterExc), // blocks the direct x-path
        ]);
        let path = route(&grid, &routes, c(0, 0, 0), c(0, 2, 0))
            .expect("detour must route");
        assert!(
            path.windows(2).all(|w| w[0].layer == w[1].layer),
            "weighted router must take the cheaper same-layer detour, not cross layers: {path:?}"
        );
        assert_eq!(path.len(), 5);
    }

    #[test]
    fn cross_layer_taken_when_same_layer_detour_is_longer() {
        // A wall on L0 at x=1 spanning y in [-2,2] forces any same-layer path to
        // detour out to y=±3 (>= 40μm). Going up to L1 (open), across, and back
        // down is 10+5+5+10 = 30μm. Dijkstra must take the cross-layer route.
        let (grid, routes) = setup(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
            (c(0, 1, -2), NeuronKind::InterExc),
            (c(0, 1, -1), NeuronKind::InterExc),
            (c(0, 1, 0), NeuronKind::InterExc),
            (c(0, 1, 1), NeuronKind::InterExc),
            (c(0, 1, 2), NeuronKind::InterExc),
        ]);
        let path = route(&grid, &routes, c(0, 0, 0), c(0, 2, 0))
            .expect("cross-layer route must exist");
        assert_eq!(*path.first().unwrap(), c(0, 0, 0));
        assert_eq!(*path.last().unwrap(), c(0, 2, 0));
        assert!(
            path.windows(2).any(|w| w[0].layer != w[1].layer),
            "expected a cross-layer hop when the same-layer go-around is longer: {path:?}"
        );
    }
}
