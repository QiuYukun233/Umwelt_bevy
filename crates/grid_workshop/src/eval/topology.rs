//! `EvalTopology` — flat tensors compiled from a `Grid` + `Routes`.
//!
//! Spec §7 Q5 LOCKED: no cache. `compile()` is a pure function rebuilt
//! every `run_puzzle`. Spec §7 Q2 LOCKED: non-sensor evaluation order is
//! `(layer, x, y)` lex — stable, deterministic, semantically meaningless;
//! correctness comes from structural double-buffering in `step.rs`,
//! not from any property of this order.

use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::core::kind::{CellContents, NeuronKind};
use crate::routing::routes::Routes;

/// Node-type code (mirrors JS `batch.js:19-23`).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeTypeCode {
    Sensor = 0,
    InterExc = 1,
    InterInh = 2,
    Modulator = 3,
    Motor = 4,
}

impl NodeTypeCode {
    pub fn from_neuron_kind(k: NeuronKind) -> Self {
        match k {
            NeuronKind::SensorOn => NodeTypeCode::Sensor,
            NeuronKind::InterExc => NodeTypeCode::InterExc,
            NeuronKind::InterInh => NodeTypeCode::InterInh,
            NeuronKind::Modulator => NodeTypeCode::Modulator,
            NeuronKind::Motor => NodeTypeCode::Motor,
        }
    }
}

/// Edge-kind code derived from the source neuron's kind (Dale's Law:
/// sign carried by node type, not edge). Mirrors JS `batch.js:34-36`.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKindCode {
    Exc = 0,
    Inh = 1,
    Mod = 2,
}

impl EdgeKindCode {
    pub fn from_source_kind(k: NeuronKind) -> Self {
        match k {
            NeuronKind::InterInh => EdgeKindCode::Inh,
            NeuronKind::Modulator => EdgeKindCode::Mod,
            // SensorOn / InterExc / Motor source → excitatory contribution.
            _ => EdgeKindCode::Exc,
        }
    }

    pub fn from_node_type(t: NodeTypeCode) -> Self {
        match t {
            NodeTypeCode::InterInh => EdgeKindCode::Inh,
            NodeTypeCode::Modulator => EdgeKindCode::Mod,
            _ => EdgeKindCode::Exc,
        }
    }
}

/// Flat compiled topology. Indices stable for one `EvalTopology`;
/// nodes laid out as [sensors..., non-sensors...].
#[derive(Debug, Clone)]
pub struct EvalTopology {
    pub node_count: usize,
    pub sensor_count: usize,
    pub node_coord: Vec<CellCoord>,
    pub node_kind: Vec<NodeTypeCode>,
    pub tau: Vec<f32>,
    pub tau_adapt: Vec<f32>,
    /// PIR discharge time-constant per node (JS `tauDischarge[i]`,
    /// batch.js:128,487). Inter-inh nodes can override this from the JS side
    /// (`addNeuronNode(..., { tau_discharge })`); used in step.rs PIR path.
    pub tau_discharge: Vec<f32>,
    /// Per-node g_rebound multiplier (JS `gRebound[i]`, batch.js:130,490).
    /// Inter-inh nodes can override this too; used as the coefficient on
    /// `next_h` in the inter-inh drive term.
    pub g_rebound: Vec<f32>,

    pub eval_order: Vec<usize>,

    pub edge_count: usize,
    pub edge_from: Vec<usize>,
    pub edge_to: Vec<usize>,
    pub edge_kind: Vec<EdgeKindCode>,
    pub edge_weight: Vec<f32>,
    pub edge_attenuation: Vec<f32>,
    pub edge_delay_ticks: Vec<i32>,
    pub edge_plastic: Vec<bool>,
    pub edge_mod_src: Vec<usize>,
    pub edge_init_w: Vec<f32>,

    pub ring_size: usize,

    pub incoming_start: Vec<usize>,
    pub incoming_list: Vec<usize>,
}

impl EvalTopology {
    pub fn compile(grid: &Grid, routes: &Routes) -> Self {
        let mut sensors: Vec<(CellCoord, NeuronKind)> = Vec::new();
        let mut others: Vec<(CellCoord, NeuronKind)> = Vec::new();
        for (coord, contents) in grid.occupied_cells() {
            if let CellContents::Neuron(k) = contents {
                if k == NeuronKind::SensorOn {
                    sensors.push((coord, k));
                } else {
                    others.push((coord, k));
                }
            }
        }
        // Stable, semantically-meaningless lex order on the coord.
        // CellCoord has fields (layer, x, y) — see core/coord.rs.
        let lex_key = |c: &CellCoord| (c.layer, c.x, c.y);
        sensors.sort_by_key(|(c, _)| lex_key(c));
        others.sort_by_key(|(c, _)| lex_key(c));

        let sensor_count = sensors.len();
        let total = sensors.len() + others.len();
        let mut node_coord: Vec<CellCoord> = Vec::with_capacity(total);
        let mut node_kind: Vec<NodeTypeCode> = Vec::with_capacity(total);
        let mut tau: Vec<f32> = Vec::with_capacity(total);
        let mut tau_adapt: Vec<f32> = Vec::with_capacity(total);
        let mut tau_discharge: Vec<f32> = Vec::with_capacity(total);
        let mut g_rebound: Vec<f32> = Vec::with_capacity(total);

        for (c, k) in sensors.iter().chain(others.iter()) {
            let kc = NodeTypeCode::from_neuron_kind(*k);
            let t = default_tau_for(*k);
            node_coord.push(*c);
            node_kind.push(kc);
            tau.push(t);
            tau_adapt.push(crate::constants::eval::tau_adapt_for(t));
            // C-2 NeuronKind doesn't carry per-node PIR overrides yet; use
            // global defaults. JS dumper exposes per-node tau_discharge /
            // g_rebound; oracle tests fill these slots directly.
            // TODO(future Bevy UI / C-4-extension): wire per-neuron tau_discharge /
            // g_rebound from Grid metadata once authored neuron overrides exist.
            // Currently only the oracle test loader fills non-default values
            // (tests/eval_oracle.rs::build_topo).
            tau_discharge.push(crate::constants::eval::DEFAULT_TAU_DISCHARGE);
            g_rebound.push(crate::constants::eval::DEFAULT_G_REBOUND);
        }

        let node_count = node_coord.len();
        let coord_to_idx: std::collections::HashMap<CellCoord, usize> =
            node_coord.iter().enumerate().map(|(i, c)| (*c, i)).collect();

        let eval_order: Vec<usize> = (sensor_count..node_count).collect();

        let mut edge_from = Vec::new();
        let mut edge_to = Vec::new();
        let mut edge_kind = Vec::new();
        let mut edge_weight = Vec::new();
        let mut edge_attenuation = Vec::new();
        let mut edge_delay_ticks = Vec::new();
        let mut edge_plastic = Vec::new();
        let mut edge_mod_src = Vec::new();
        let mut edge_init_w = Vec::new();

        for (_eid, edge) in routes.edges() {
            let root = edge.tree.root();
            let from_idx = *coord_to_idx
                .get(&root)
                .expect("edge root must be a known neuron (I-1)");
            let kind_code = EdgeKindCode::from_node_type(node_kind[from_idx]);

            let mod_src_idx = if edge.plastic {
                let m = edge
                    .mod_source
                    .expect("plastic edge must have mod_source (spec invariant)");
                *coord_to_idx
                    .get(&m.0)
                    .expect("mod_source cell must be a known neuron")
            } else {
                usize::MAX
            };

            for (leaf_idx, leaf_coord) in edge.tree.leaves() {
                let to_idx = *coord_to_idx
                    .get(&leaf_coord)
                    .expect("edge leaf must be a known neuron (I-1)");
                let atten = edge.attenuation_to_leaf(leaf_idx);
                let delay_ms = edge.delay_ms_to_leaf(leaf_idx);
                let dticks = crate::constants::eval::delay_ms_to_ticks(delay_ms);
                edge_from.push(from_idx);
                edge_to.push(to_idx);
                edge_kind.push(kind_code);
                // 单一授权值同时充当固定权重 / 可塑 baseline(edge_weight)与可塑 tick-0 起点
                // (edge_init_w)。两者发散仅是 test/save-state seam(oracle override),非授权旋钮。
                edge_weight.push(edge.weight);
                edge_attenuation.push(atten);
                edge_delay_ticks.push(dticks);
                edge_plastic.push(edge.plastic);
                edge_mod_src.push(mod_src_idx);
                edge_init_w.push(edge.weight);
            }
        }

        let edge_count = edge_from.len();

        let max_delay_ticks = edge_delay_ticks.iter().copied().max().unwrap_or(0).max(0);
        let ring_size = (max_delay_ticks as usize) + 1;

        let mut counts = vec![0usize; node_count];
        for &to in &edge_to {
            counts[to] += 1;
        }
        let mut incoming_start = vec![0usize; node_count + 1];
        for i in 0..node_count {
            incoming_start[i + 1] = incoming_start[i] + counts[i];
        }
        let mut cursor = vec![0usize; node_count];
        let mut incoming_list = vec![0usize; edge_count];
        for (e, &to) in edge_to.iter().enumerate() {
            incoming_list[incoming_start[to] + cursor[to]] = e;
            cursor[to] += 1;
        }

        EvalTopology {
            node_count,
            sensor_count,
            node_coord,
            node_kind,
            tau,
            tau_adapt,
            tau_discharge,
            g_rebound,
            eval_order,
            edge_count,
            edge_from,
            edge_to,
            edge_kind,
            edge_weight,
            edge_attenuation,
            edge_delay_ticks,
            edge_plastic,
            edge_mod_src,
            edge_init_w,
            ring_size,
            incoming_start,
            incoming_list,
        }
    }
}

fn default_tau_for(k: NeuronKind) -> f32 {
    use crate::constants::eval::*;
    match k {
        NeuronKind::SensorOn => DEFAULT_TAU_SENSOR,
        NeuronKind::InterExc => DEFAULT_TAU_INTER_EXC,
        NeuronKind::InterInh => DEFAULT_TAU_INTER_INH,
        NeuronKind::Modulator => DEFAULT_TAU_MOD,
        NeuronKind::Motor => DEFAULT_TAU_MOTOR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::coord::CellCoord;
    use crate::core::kind::NeuronKind;
    use crate::routing::{EdgeOps, PathTree};

    #[test]
    fn empty_grid_compiles_to_empty_topology() {
        let grid = Grid::default();
        let routes = Routes::new();
        let topo = EvalTopology::compile(&grid, &routes);
        assert_eq!(topo.node_count, 0);
        assert_eq!(topo.sensor_count, 0);
        assert_eq!(topo.edge_count, 0);
        assert_eq!(topo.ring_size, 1);
        assert!(topo.eval_order.is_empty());
    }

    #[test]
    fn sensors_come_first_in_node_layout() {
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(CellCoord::new(5, 0, 0), NeuronKind::Motor)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
            .unwrap();
        let topo = EvalTopology::compile(&grid, &routes);
        assert_eq!(topo.node_count, 2);
        assert_eq!(topo.sensor_count, 1);
        assert_eq!(topo.node_kind[0], NodeTypeCode::Sensor);
        assert_eq!(topo.node_coord[0], CellCoord::new(0, 0, 0));
    }

    #[test]
    fn layer_xy_lex_order_within_partition() {
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(CellCoord::new(2, 0, 0), NeuronKind::InterExc)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::InterExc)
            .unwrap();
        ops.place_neuron(CellCoord::new(1, 0, 0), NeuronKind::InterExc)
            .unwrap();
        let topo = EvalTopology::compile(&grid, &routes);
        assert_eq!(topo.node_coord[0], CellCoord::new(0, 0, 0));
        assert_eq!(topo.node_coord[1], CellCoord::new(1, 0, 0));
        assert_eq!(topo.node_coord[2], CellCoord::new(2, 0, 0));
    }

    #[test]
    fn forked_edge_expands_to_multiple_eval_edges() {
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 4, 0), NeuronKind::Motor)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 2, 2), NeuronKind::Motor)
            .unwrap();
        let mut tree = PathTree::from_path(vec![
            CellCoord::new(0, 0, 0),
            CellCoord::new(0, 1, 0),
            CellCoord::new(0, 2, 0),
            CellCoord::new(0, 3, 0),
            CellCoord::new(0, 4, 0),
        ])
        .unwrap();
        tree.graft_branch(2, vec![CellCoord::new(0, 2, 1), CellCoord::new(0, 2, 2)])
            .unwrap();
        ops.place_edge(tree, 1.0, 1.0, false, None).unwrap();

        let topo = EvalTopology::compile(&grid, &routes);
        assert_eq!(topo.edge_count, 2);
        assert_eq!(topo.edge_from[0], topo.edge_from[1]);
        assert!(matches!(topo.edge_kind[0], EdgeKindCode::Exc));
    }

    #[test]
    fn compile_propagates_authored_weight_to_both_arrays() {
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::InterExc)
            .unwrap();
        let tree = PathTree::from_path(vec![
            CellCoord::new(0, 0, 0),
            CellCoord::new(0, 1, 0),
            CellCoord::new(0, 2, 0),
        ])
        .unwrap();
        ops.place_edge(tree, 1.0, 0.6, false, None).unwrap();

        let topo = EvalTopology::compile(&grid, &routes);
        assert_eq!(topo.edge_count, 1);
        assert_eq!(topo.edge_weight[0], 0.6);
        assert_eq!(topo.edge_init_w[0], 0.6);
    }
}
