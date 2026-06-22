//! Pure inspector decision: `Selection + Grid + Routes + FixedPins` → display state.
//! `ui_inspector` (the Bevy/egui system) renders this; it owns NO judgment.

use crate::build_ui::fixture::FixedPinSet;
use crate::build_ui::viewer::state::{movability_reason, Selection};
use crate::{CellContents, EdgeId, Grid, NeuronKind, PathEndpoint, Routes};

/// What the inspector panel displays for the current selection.
/// `Collapsed` ⇒ panel is not drawn (§5.3 — empty selection returns the space).
#[derive(Debug, Clone, PartialEq)]
pub enum InspectorState {
    Collapsed,
    NeuronGone,
    EdgeGone,
    FixedPin {
        kind: NeuronKind,
        channel: String,
        layer: i32,
        x: i32,
        y: i32,
    },
    FreeNeuron {
        kind: NeuronKind,
        layer: i32,
        x: i32,
        y: i32,
        incident_edge_count: usize,
        movability: Movability,
        tau: f32,
        g_rebound: f32,
    },
    Edge {
        eid: EdgeId,
        plastic: bool,
        thickness_d: f32,
        weight: f32,
        weight_lo: f32,
        weight_hi: f32,
        mod_source: Option<PathEndpoint>,
    },
}

/// Whether a free neuron may be moved, and (if not) the human-readable reason.
#[derive(Debug, Clone, PartialEq)]
pub enum Movability {
    Movable,
    Blocked(String),
}

/// Pure decision. No I/O, no Bevy resources, no egui calls.
pub fn inspector_state(
    selection: Option<Selection>,
    grid: &Grid,
    routes: &Routes,
    fixed: &FixedPinSet,
) -> InspectorState {
    use crate::constants::eval as e;

    let Some(sel) = selection else {
        return InspectorState::Collapsed;
    };
    match sel {
        Selection::Neuron(coord) => match grid.get(coord) {
            CellContents::Neuron(k) if fixed.contains(coord) => {
                let channel = crate::build_ui::fixture::pin_channel(coord)
                    .unwrap_or("(unknown channel)")
                    .to_string();
                InspectorState::FixedPin {
                    kind: k,
                    channel,
                    layer: coord.layer,
                    x: coord.x,
                    y: coord.y,
                }
            }
            CellContents::Neuron(k) => {
                let incident_edge_count = routes.edges_at_endpoint(coord).len();
                let movability = match movability_reason(routes, coord) {
                    None => Movability::Movable,
                    Some(reason) => Movability::Blocked(reason),
                };
                let (tau, g_rebound) = match k {
                    NeuronKind::SensorOn => (e::DEFAULT_TAU_SENSOR, e::DEFAULT_G_REBOUND),
                    NeuronKind::InterExc => (e::DEFAULT_TAU_INTER_EXC, e::DEFAULT_G_REBOUND),
                    NeuronKind::InterInh => (e::DEFAULT_TAU_INTER_INH, e::DEFAULT_G_REBOUND),
                    NeuronKind::Modulator => (e::DEFAULT_TAU_MOD, e::DEFAULT_G_REBOUND),
                    NeuronKind::Motor => (e::DEFAULT_TAU_MOTOR, e::DEFAULT_G_REBOUND),
                };
                InspectorState::FreeNeuron {
                    kind: k,
                    layer: coord.layer,
                    x: coord.x,
                    y: coord.y,
                    incident_edge_count,
                    movability,
                    tau,
                    g_rebound,
                }
            }
            _ => InspectorState::NeuronGone,
        },
        Selection::Edge(eid) => match routes.get(eid) {
            None => InspectorState::EdgeGone,
            Some(edge) => {
                let (weight_lo, weight_hi) = if edge.plastic { (0.0, 1.0) } else { (0.1, 1.0) };
                InspectorState::Edge {
                    eid,
                    plastic: edge.plastic,
                    thickness_d: edge.thickness_d,
                    weight: edge.weight,
                    weight_lo,
                    weight_hi,
                    mod_source: edge.mod_source,
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_ui::fixture::build_whole_ant;
    use crate::{CellContents, CellCoord, EdgeOps, Grid, NeuronKind, PathTree, Routes};

    fn fresh_world() -> (Grid, Routes, FixedPinSet) {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        let fixed = build_whole_ant(&mut grid, &mut routes);
        (grid, routes, fixed)
    }

    /// First sensor pin coord (whole-ant fixture guarantees ≥1 sensor).
    fn first_sensor(grid: &Grid) -> CellCoord {
        let mut cs: Vec<CellCoord> = grid
            .occupied_cells()
            .filter(|(_, ct)| matches!(ct, CellContents::Neuron(NeuronKind::SensorOn)))
            .map(|(c, _)| c)
            .collect();
        cs.sort_by_key(|c| (c.layer, c.x, c.y));
        cs.into_iter().next().expect("whole-ant has sensors")
    }

    fn first_motor(grid: &Grid) -> CellCoord {
        let mut cs: Vec<CellCoord> = grid
            .occupied_cells()
            .filter(|(_, ct)| matches!(ct, CellContents::Neuron(NeuronKind::Motor)))
            .map(|(c, _)| c)
            .collect();
        cs.sort_by_key(|c| (c.layer, c.x, c.y));
        cs.into_iter().next().expect("whole-ant has motors")
    }

    /// Deterministic offset from `near`. Asserts the target is empty so a test
    /// failure here surfaces a fixture change, not an unintended overwrite.
    fn empty_near(grid: &Grid, near: CellCoord, off: (i32, i32)) -> CellCoord {
        let c = CellCoord::new(near.layer, near.x + off.0, near.y + off.1);
        assert!(matches!(grid.get(c), CellContents::Empty), "expected empty at {:?}", c);
        c
    }

    #[test]
    fn none_selection_collapses_panel() {
        let (grid, routes, fixed) = fresh_world();
        assert_eq!(inspector_state(None, &grid, &routes, &fixed), InspectorState::Collapsed);
    }

    #[test]
    fn fixed_sensor_pin_reports_hardware_identity() {
        let (grid, routes, fixed) = fresh_world();
        let cell = first_sensor(&grid);
        match inspector_state(Some(Selection::Neuron(cell)), &grid, &routes, &fixed) {
            InspectorState::FixedPin { kind, channel, layer, x, y } => {
                assert_eq!(kind, NeuronKind::SensorOn);
                assert!(!channel.is_empty());
                assert_eq!((layer, x, y), (cell.layer, cell.x, cell.y));
            }
            other => panic!("expected FixedPin sensor, got {:?}", other),
        }
    }

    #[test]
    fn fixed_motor_pin_reports_hardware_identity() {
        let (grid, routes, fixed) = fresh_world();
        let cell = first_motor(&grid);
        match inspector_state(Some(Selection::Neuron(cell)), &grid, &routes, &fixed) {
            InspectorState::FixedPin { kind, .. } => assert_eq!(kind, NeuronKind::Motor),
            other => panic!("expected FixedPin motor, got {:?}", other),
        }
    }

    #[test]
    fn free_inter_exc_reports_movable_and_edge_count() {
        let (mut grid, mut routes, fixed) = fresh_world();
        let sensor = first_sensor(&grid);
        let free = empty_near(&grid, sensor, (3, 0));
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_neuron(free, NeuronKind::InterExc).expect("place");
        }
        match inspector_state(Some(Selection::Neuron(free)), &grid, &routes, &fixed) {
            InspectorState::FreeNeuron { kind, incident_edge_count, movability, .. } => {
                assert_eq!(kind, NeuronKind::InterExc);
                assert_eq!(incident_edge_count, 0);
                assert_eq!(movability, Movability::Movable);
            }
            other => panic!("expected FreeNeuron, got {:?}", other),
        }
    }

    #[test]
    fn free_inter_inh_with_one_edge_reports_count_1() {
        let (mut grid, mut routes, fixed) = fresh_world();
        let sensor = first_sensor(&grid);
        let inh = empty_near(&grid, sensor, (3, 0));
        let exc = empty_near(&grid, sensor, (5, 0)); // same row → 6-neighbor path through (4, 0)
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_neuron(inh, NeuronKind::InterInh).expect("inh");
            ops.place_neuron(exc, NeuronKind::InterExc).expect("exc");
            let path = PathTree::from_path(vec![inh, CellCoord::new(inh.layer, inh.x + 1, inh.y), exc]).expect("path");
            ops.place_edge(path, 1.0, 1.0, false, None).expect("edge");
        }
        match inspector_state(Some(Selection::Neuron(inh)), &grid, &routes, &fixed) {
            InspectorState::FreeNeuron { kind, incident_edge_count, .. } => {
                assert_eq!(kind, NeuronKind::InterInh);
                assert_eq!(incident_edge_count, 1);
            }
            other => panic!("expected FreeNeuron inh, got {:?}", other),
        }
    }

    #[test]
    fn free_modulator_reports_kind() {
        let (mut grid, mut routes, fixed) = fresh_world();
        let sensor = first_sensor(&grid);
        let modu = empty_near(&grid, sensor, (3, 0));
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_neuron(modu, NeuronKind::Modulator).expect("place modu");
        }
        match inspector_state(Some(Selection::Neuron(modu)), &grid, &routes, &fixed) {
            InspectorState::FreeNeuron { kind, .. } => assert_eq!(kind, NeuronKind::Modulator),
            other => panic!("expected FreeNeuron modulator, got {:?}", other),
        }
    }

    #[test]
    fn neuron_selection_at_empty_cell_yields_neuron_gone() {
        let (grid, routes, fixed) = fresh_world();
        let sensor = first_sensor(&grid);
        let empty = empty_near(&grid, sensor, (3, 0));
        assert_eq!(
            inspector_state(Some(Selection::Neuron(empty)), &grid, &routes, &fixed),
            InspectorState::NeuronGone
        );
    }

    #[test]
    fn edge_selection_returns_edge_state_with_correct_slider_range_for_non_plastic() {
        let (mut grid, mut routes, fixed) = fresh_world();
        let sensor = first_sensor(&grid);
        let exc = empty_near(&grid, sensor, (3, 0));
        let exc2 = empty_near(&grid, sensor, (5, 0));
        let eid;
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_neuron(exc, NeuronKind::InterExc).expect("exc1");
            ops.place_neuron(exc2, NeuronKind::InterExc).expect("exc2");
            let path = PathTree::from_path(vec![exc, CellCoord::new(exc.layer, exc.x + 1, exc.y), exc2]).expect("path");
            eid = ops.place_edge(path, 1.5, 0.7, false, None).expect("edge");
        }
        match inspector_state(Some(Selection::Edge(eid)), &grid, &routes, &fixed) {
            InspectorState::Edge { plastic, thickness_d, weight, weight_lo, weight_hi, .. } => {
                assert!(!plastic);
                assert!((thickness_d - 1.5).abs() < 1e-5);
                assert!((weight - 0.7).abs() < 1e-5);
                assert!((weight_lo - 0.1).abs() < 1e-5);
                assert!((weight_hi - 1.0).abs() < 1e-5);
            }
            other => panic!("expected Edge, got {:?}", other),
        }
    }

    #[test]
    fn nonexistent_edge_selection_yields_edge_gone() {
        let (mut grid, mut routes, fixed) = fresh_world();
        let sensor = first_sensor(&grid);
        let a = empty_near(&grid, sensor, (3, 0));
        let b = empty_near(&grid, sensor, (5, 0));
        let eid = {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_neuron(a, NeuronKind::InterExc).unwrap();
            ops.place_neuron(b, NeuronKind::InterInh).unwrap();
            let path = PathTree::from_path(vec![a, CellCoord::new(a.layer, a.x + 1, a.y), b]).unwrap();
            ops.place_edge(path, 1.0, 1.0, false, None).unwrap()
        };
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.remove_edge(eid);
        }
        assert!(routes.get(eid).is_none(), "edge should be gone");
        assert_eq!(
            inspector_state(Some(Selection::Edge(eid)), &grid, &routes, &fixed),
            InspectorState::EdgeGone
        );
    }
}
