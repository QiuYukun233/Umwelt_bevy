use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::core::kind::{CellContents, NeuronKind};
use crate::routing::edge::{
    DemoteRecord, Edge, KindReplaceImpact, NeuronRemovalImpact, PlaceEdgeError, PrunedBranch,
};
use crate::routing::ids::{EdgeId, PathEndpoint};
use crate::routing::path_tree::{PathTree, PruneOutcome};
use smallvec::SmallVec;
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Routes {
    edges: HashMap<EdgeId, Edge>,
    /// I-2 / 宪法 §2:**只索引线格**(`PathTree::wire_cells()`),不索引端点神经元 cell。
    cell_to_edge: HashMap<CellCoord, EdgeId>,
    /// I-3:神经元 cell → 把它当端点(根或叶)的所有 edge。
    endpoint_to_edges: HashMap<CellCoord, SmallVec<[EdgeId; 6]>>,
    /// 单调递增分配器(spec §2.3 / §6 #3:不重用 id)
    next_id: u32,
}

impl Routes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn edges(&self) -> impl Iterator<Item = (EdgeId, &Edge)> {
        self.edges.iter().map(|(id, e)| (*id, e))
    }

    pub fn get(&self, eid: EdgeId) -> Option<&Edge> {
        self.edges.get(&eid)
    }

    pub fn edge_at_wire_cell(&self, c: CellCoord) -> Option<EdgeId> {
        self.cell_to_edge.get(&c).copied()
    }

    pub fn edges_at_endpoint(&self, c: CellCoord) -> &[EdgeId] {
        self.endpoint_to_edges
            .get(&c)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Spec §3.1。grid 仅读不写;Routes 与 Grid 共享 cell 命名空间但持久化分离。
    pub fn place_edge(
        &mut self,
        grid: &Grid,
        tree: PathTree,
        thickness_d: f32,
        plastic: bool,
        mod_source: Option<PathEndpoint>,
    ) -> Result<EdgeId, PlaceEdgeError> {
        if !tree.validate_topology() {
            return Err(PlaceEdgeError::InvalidTreeTopology);
        }
        if !(thickness_d > 0.0) {
            return Err(PlaceEdgeError::InvalidThickness(thickness_d));
        }
        // I-1: 端点必须是神经元
        for ep in tree.endpoint_cells() {
            if !matches!(grid.get(ep), CellContents::Neuron(_)) {
                return Err(PlaceEdgeError::EndpointNotNeuron(ep));
            }
        }
        // 线格中间 cell 必须不是 Neuron(隐式 via 允许 Empty)
        for wc in tree.wire_cells() {
            if matches!(grid.get(wc), CellContents::Neuron(_)) {
                return Err(PlaceEdgeError::PathThroughNeuron(wc));
            }
        }
        // I-2: 线格不能已被别条边占
        for wc in tree.wire_cells() {
            if let Some(other) = self.cell_to_edge.get(&wc) {
                return Err(PlaceEdgeError::CellOccupied { cell: wc, by: *other });
            }
        }
        // I-5: mod_source 必须是 Modulator
        if let Some(ms) = mod_source {
            if !matches!(grid.get(ms.coord()), CellContents::Neuron(NeuronKind::Modulator)) {
                return Err(PlaceEdgeError::ModSourceNotModulator(ms.coord()));
            }
        }
        // 分配 id 并落地
        let eid = EdgeId(self.next_id);
        self.next_id += 1;
        for wc in tree.wire_cells() {
            self.cell_to_edge.insert(wc, eid);
        }
        for ep in tree.endpoint_cells() {
            self.endpoint_to_edges
                .entry(ep)
                .or_default()
                .push(eid);
        }
        let edge = Edge { tree, thickness_d, plastic, mod_source };
        self.edges.insert(eid, edge);
        Ok(eid)
    }

    /// Spec §3.2.1。
    pub fn remove_edge(&mut self, eid: EdgeId) -> Option<Edge> {
        let edge = self.edges.remove(&eid)?;
        for wc in edge.tree.wire_cells() {
            self.cell_to_edge.remove(&wc);
        }
        for ep in edge.tree.endpoint_cells() {
            if let Some(v) = self.endpoint_to_edges.get_mut(&ep) {
                v.retain(|x| *x != eid);
                if v.is_empty() {
                    self.endpoint_to_edges.remove(&ep);
                }
            }
        }
        Some(edge)
    }

    /// Debug-only: check every invariant I-1..I-7 from spec §2.3.
    /// Returns Err with a description on first failure.
    pub fn validate_invariants(&self, grid: &Grid) -> Result<(), String> {
        for (eid, e) in &self.edges {
            if !e.tree.validate_topology() {
                return Err(format!("I-6 violated by edge {:?}", eid));
            }
            for ep in e.tree.endpoint_cells() {
                if !matches!(grid.get(ep), CellContents::Neuron(_)) {
                    return Err(format!("I-1 violated: edge {:?} endpoint {:?} not neuron", eid, ep));
                }
            }
            if let Some(ms) = e.mod_source {
                if !matches!(grid.get(ms.coord()), CellContents::Neuron(NeuronKind::Modulator)) {
                    return Err(format!("I-5 violated: edge {:?} mod_source not Modulator", eid));
                }
            }
            if !(e.thickness_d > 0.0) {
                return Err(format!("invalid thickness on edge {:?}", eid));
            }
        }
        for (c, eid) in &self.cell_to_edge {
            let edge = self
                .edges
                .get(eid)
                .ok_or_else(|| format!("I-2 violated: cell {:?} points to stale edge {:?}", c, eid))?;
            if !edge.tree.wire_cells().any(|w| w == *c) {
                return Err(format!(
                    "I-2 violated: cell {:?} -> edge {:?} but cell not in wire_cells",
                    c, eid
                ));
            }
            if edge.tree.endpoint_cells().any(|e| e == *c) {
                return Err(format!(
                    "I-2/I-4 violated: cell {:?} is endpoint of edge {:?} but appears in cell_to_edge",
                    c, eid
                ));
            }
        }
        for (eid, e) in &self.edges {
            for wc in e.tree.wire_cells() {
                match self.cell_to_edge.get(&wc) {
                    Some(other) if *other == *eid => {}
                    other => {
                        return Err(format!(
                            "I-2 violated: edge {:?} wire {:?} maps to {:?} not self",
                            eid, wc, other
                        ));
                    }
                }
            }
        }
        for (c, eids) in &self.endpoint_to_edges {
            for eid in eids {
                let edge = self
                    .edges
                    .get(eid)
                    .ok_or_else(|| format!("I-3 violated: stale edge {:?} in endpoint_to_edges[{:?}]", eid, c))?;
                if !edge.tree.endpoint_cells().any(|e| e == *c) {
                    return Err(format!(
                        "I-3 violated: endpoint_to_edges[{:?}] contains edge {:?} but cell not in endpoints",
                        c, eid
                    ));
                }
            }
            if eids.len() > 6 {
                return Err(format!("I-7 violated: cell {:?} has {} edges (> 6)", c, eids.len()));
            }
        }
        for (eid, e) in &self.edges {
            for ep in e.tree.endpoint_cells() {
                let bucket = self
                    .endpoint_to_edges
                    .get(&ep)
                    .ok_or_else(|| format!("I-3 violated: endpoint {:?} of edge {:?} missing bucket", ep, eid))?;
                if !bucket.contains(eid) {
                    return Err(format!(
                        "I-3 violated: endpoint {:?} bucket missing edge {:?}",
                        ep, eid
                    ));
                }
            }
        }
        Ok(())
    }
}

// 让尚未在本任务用到的级联相关类型保留作为 routing 模块的公开 API。
// Task 6 / 7 / 8 才会真正调用,这里保持 import 活着以免编译期把它们当未用警告。
#[allow(dead_code)]
const _: fn() = || {
    let _ = std::marker::PhantomData::<(
        NeuronRemovalImpact,
        PrunedBranch,
        DemoteRecord,
        KindReplaceImpact,
        PruneOutcome,
    )>;
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::coord::CellCoord;
    use crate::core::kind::{CellContents, NeuronKind};

    fn c(layer: i32, x: i32, y: i32) -> CellCoord {
        CellCoord::new(layer, x, y)
    }

    fn neuron_grid_with(coords: &[(CellCoord, NeuronKind)]) -> Grid {
        let mut g = Grid::new();
        for (coord, k) in coords {
            g.place(*coord, CellContents::Neuron(*k)).unwrap();
        }
        g
    }

    #[test]
    fn place_simple_path_succeeds() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r.place_edge(&grid, tree, 1.0, false, None).unwrap();
        assert_eq!(r.edge_at_wire_cell(c(0, 1, 0)), Some(eid));
        assert_eq!(r.edges_at_endpoint(c(0, 0, 0)), &[eid]);
        assert_eq!(r.edges_at_endpoint(c(0, 2, 0)), &[eid]);
        r.validate_invariants(&grid).unwrap();
    }

    #[test]
    fn three_neuron_chain_s_i_m() {
        // 关键回归(spec §5.1 / v0.1 漏的 case):S -> I -> M,I 同时作 e1 叶和 e2 根。
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::InterExc),
            (c(0, 4, 0), NeuronKind::Motor),
        ]);
        let t1 = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let t2 = PathTree::from_path(vec![c(0, 2, 0), c(0, 3, 0), c(0, 4, 0)]).unwrap();
        let mut r = Routes::new();
        let e1 = r.place_edge(&grid, t1, 1.0, false, None).unwrap();
        let e2 = r.place_edge(&grid, t2, 1.0, false, None).unwrap();
        let i_endpoints = r.edges_at_endpoint(c(0, 2, 0));
        assert!(i_endpoints.contains(&e1));
        assert!(i_endpoints.contains(&e2));
        assert_eq!(i_endpoints.len(), 2);
        r.validate_invariants(&grid).unwrap();
    }

    #[test]
    fn implicit_via_through_empty_cells() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 3, 0), NeuronKind::Motor),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0), c(0, 3, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r.place_edge(&grid, tree, 1.0, false, None).unwrap();
        assert_eq!(r.edge_at_wire_cell(c(0, 1, 0)), Some(eid));
        assert_eq!(r.edge_at_wire_cell(c(0, 2, 0)), Some(eid));
        assert_eq!(grid.get(c(0, 1, 0)), CellContents::Empty);

        r.remove_edge(eid).unwrap();
        assert_eq!(r.edge_at_wire_cell(c(0, 1, 0)), None);
        assert_eq!(grid.get(c(0, 1, 0)), CellContents::Empty);
    }

    #[test]
    fn place_endpoint_not_neuron_rejected() {
        let grid = neuron_grid_with(&[(c(0, 0, 0), NeuronKind::SensorOn)]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let err = r.place_edge(&grid, tree, 1.0, false, None).unwrap_err();
        assert!(matches!(err, PlaceEdgeError::EndpointNotNeuron(_)));
    }

    #[test]
    fn place_path_through_neuron_rejected() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 1, 0), NeuronKind::InterExc),
            (c(0, 2, 0), NeuronKind::Motor),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let err = r.place_edge(&grid, tree, 1.0, false, None).unwrap_err();
        assert!(matches!(err, PlaceEdgeError::PathThroughNeuron(_)));
    }

    #[test]
    fn place_wire_cell_already_occupied_rejected() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
            (c(0, 4, 0), NeuronKind::InterExc),
        ]);
        let t1 = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        // t2 attempts to occupy (0,1,0):
        let t2 = PathTree::from_path(vec![c(0, 4, 0), c(0, 3, 0), c(0, 2, 0), c(0, 1, 0), c(0, 0, 0)])
            .unwrap();
        let mut r = Routes::new();
        r.place_edge(&grid, t1, 1.0, false, None).unwrap();
        // Either PathThroughNeuron (passes through (0,2,0) neuron) or CellOccupied — both valid.
        let err = r.place_edge(&grid, t2, 1.0, false, None).unwrap_err();
        assert!(matches!(err, PlaceEdgeError::PathThroughNeuron(_) | PlaceEdgeError::CellOccupied { .. }));
    }

    #[test]
    fn place_mod_source_not_modulator_rejected() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
            (c(0, 5, 0), NeuronKind::InterExc),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let err = r
            .place_edge(&grid, tree, 1.0, true, Some(PathEndpoint(c(0, 5, 0))))
            .unwrap_err();
        assert!(matches!(err, PlaceEdgeError::ModSourceNotModulator(_)));
    }

    #[test]
    fn place_invalid_thickness_rejected() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let err = r.place_edge(&grid, tree, 0.0, false, None).unwrap_err();
        assert!(matches!(err, PlaceEdgeError::InvalidThickness(_)));
    }

    #[test]
    fn fan_in_cap_six_neighbor_cells() {
        // Place T at origin, six neuron sources at the 6 second-shell cells; each source's edge
        // uses one of T's six neighbor cells as the last wire cell. The 7th source must collide.
        let mut g = Grid::new();
        g.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        let neighbors = [
            c(0, 1, 0), c(0, -1, 0),
            c(0, 0, 1), c(0, 0, -1),
            c(1, 0, 0), c(-1, 0, 0),
        ];
        let sources = [
            c(0, 2, 0), c(0, -2, 0),
            c(0, 0, 2), c(0, 0, -2),
            c(2, 0, 0), c(-2, 0, 0),
        ];
        for s in sources {
            g.place(s, CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        }
        let mut r = Routes::new();
        for i in 0..6 {
            let t = PathTree::from_path(vec![sources[i], neighbors[i], c(0, 0, 0)]).unwrap();
            r.place_edge(&g, t, 1.0, false, None).unwrap();
        }
        assert_eq!(r.edges_at_endpoint(c(0, 0, 0)).len(), 6);
        r.validate_invariants(&g).unwrap();

        // 7th source: any path into (0,0,0) must reuse one of the six occupied neighbor cells.
        g.place(c(0, 3, 1), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        let t7 = PathTree::from_path(vec![
            c(0, 3, 1), c(0, 2, 1), c(0, 1, 1), c(0, 1, 0), c(0, 0, 0),
        ])
        .unwrap();
        let err = r.place_edge(&g, t7, 1.0, false, None).unwrap_err();
        assert!(matches!(err, PlaceEdgeError::CellOccupied { .. }));
    }

    #[test]
    fn remove_edge_clears_both_indices() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r.place_edge(&grid, tree, 1.0, false, None).unwrap();
        let removed = r.remove_edge(eid);
        assert!(removed.is_some());
        assert_eq!(r.edge_at_wire_cell(c(0, 1, 0)), None);
        assert_eq!(r.edges_at_endpoint(c(0, 0, 0)), &[] as &[EdgeId]);
        assert_eq!(r.edges_at_endpoint(c(0, 2, 0)), &[] as &[EdgeId]);
        r.validate_invariants(&grid).unwrap();
    }

    #[test]
    fn edge_id_not_reused_after_remove() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
        ]);
        let t1 = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let t2 = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let e1 = r.place_edge(&grid, t1, 1.0, false, None).unwrap();
        r.remove_edge(e1).unwrap();
        let e2 = r.place_edge(&grid, t2, 1.0, false, None).unwrap();
        assert_ne!(e1, e2);
    }
}
