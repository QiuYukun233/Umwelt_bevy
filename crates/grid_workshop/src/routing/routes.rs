use crate::constants::eval::{EDGE_WEIGHT_MAX, EDGE_WEIGHT_MIN};
use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::core::kind::{CellContents, NeuronKind};
use crate::routing::edge::{
    DemoteRecord, Edge, KindReplaceImpact, NeuronRemovalImpact, PlaceEdgeError, PrunedBranch,
    SetEdgeParamError,
};
use crate::routing::ids::{EdgeId, PathEndpoint};
use crate::routing::path_tree::{PathTree, PruneOutcome};
use smallvec::SmallVec;
use std::collections::HashMap;

/// Plastic-aware authored weight range (fixed [0.1,1.0] / plastic [0,1]).
/// Single source of truth for both `place_edge` and `set_edge_weight`.
fn weight_range(plastic: bool) -> (f32, f32) {
    if plastic {
        (0.0, EDGE_WEIGHT_MAX)
    } else {
        (EDGE_WEIGHT_MIN, EDGE_WEIGHT_MAX)
    }
}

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

    /// UI inspector: edit an edge's synaptic weight in place. Plastic-aware
    /// range, mirroring `place_edge` (fixed [0.1,1.0] / plastic [0,1]; NaN/inf
    /// rejected via accept-if-in-range). weight is not indexed — touches only
    /// the edge record; no grid, no reindex.
    pub fn set_edge_weight(&mut self, eid: EdgeId, weight: f32) -> Result<(), SetEdgeParamError> {
        let edge = self
            .edges
            .get_mut(&eid)
            .ok_or(SetEdgeParamError::EdgeNotFound(eid))?;
        let plastic = edge.plastic;
        let (w_lo, w_hi) = weight_range(plastic);
        if !(weight >= w_lo && weight <= w_hi) {
            return Err(SetEdgeParamError::WeightOutOfRange { weight, plastic });
        }
        edge.weight = weight;
        Ok(())
    }

    /// UI inspector: edit an edge's thickness `d` in place. Mirrors
    /// `place_edge`'s positivity/finiteness check. thickness is not indexed.
    pub fn set_edge_thickness(&mut self, eid: EdgeId, d: f32) -> Result<(), SetEdgeParamError> {
        let edge = self
            .edges
            .get_mut(&eid)
            .ok_or(SetEdgeParamError::EdgeNotFound(eid))?;
        if !d.is_finite() || d <= 0.0 {
            return Err(SetEdgeParamError::InvalidThickness(d));
        }
        edge.thickness_d = d;
        Ok(())
    }

    /// Spec §3.1。grid 仅读不写;Routes 与 Grid 共享 cell 命名空间但持久化分离。
    pub(crate) fn place_edge(
        &mut self,
        grid: &Grid,
        tree: PathTree,
        thickness_d: f32,
        weight: f32,
        plastic: bool,
        mod_source: Option<PathEndpoint>,
    ) -> Result<EdgeId, PlaceEdgeError> {
        if !tree.validate_topology() {
            return Err(PlaceEdgeError::InvalidTreeTopology);
        }
        if !thickness_d.is_finite() || thickness_d <= 0.0 {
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
        if let Some(ms) = mod_source
            && !matches!(grid.get(ms.coord()), CellContents::Neuron(NeuronKind::Modulator))
        {
            return Err(PlaceEdgeError::ModSourceNotModulator(ms.coord()));
        }
        // plastic ↔ mod_source 配对不变量(spec §2.1 / 宪法 §4)
        if plastic != mod_source.is_some() {
            return Err(PlaceEdgeError::PlasticModSourceMismatch {
                plastic,
                has_mod_source: mod_source.is_some(),
            });
        }
        // weight 范围:plastic-aware。accept-if-in-range 形式 → NaN 自动落入拒绝分支
        // (NaN 的所有比较为 false)。固定 [0.1,1.0] / 可塑 [0,1](宪法:可塑允许从 0 学起)。
        let (w_lo, w_hi) = weight_range(plastic);
        if !(weight >= w_lo && weight <= w_hi) {
            return Err(PlaceEdgeError::WeightOutOfRange { weight, plastic });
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
        let edge = Edge { tree, thickness_d, weight, plastic, mod_source };
        self.edges.insert(eid, edge);
        Ok(eid)
    }

    /// Spec §3.2.1。
    pub(crate) fn remove_edge(&mut self, eid: EdgeId) -> Option<Edge> {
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

    /// Spec §3.2.2。**在 Grid 实际清除 `coord` 前调用**。返回受影响 edge 全集,供 undo / UI。
    pub(crate) fn on_neuron_removed(&mut self, coord: CellCoord) -> NeuronRemovalImpact {
        let mut impact = NeuronRemovalImpact {
            removed_edges: Vec::new(),
            pruned_branches: Vec::new(),
            demoted_plastic: Vec::new(),
        };

        // 端点身份:source(被删 = 整删)、leaf(被删 = 剪叶)。
        // 一个神经元可同时是 e1 的 source + e2 的 leaf —— 各自处理。
        let bucket_owned: Vec<EdgeId> = self
            .endpoint_to_edges
            .get(&coord)
            .map(|v| v.iter().copied().collect())
            .unwrap_or_default();

        for eid in bucket_owned {
            let role_is_source = self
                .edges
                .get(&eid)
                .map(|e| e.tree.root() == coord)
                .unwrap_or(false);
            if role_is_source {
                if let Some(edge) = self.remove_edge(eid) {
                    impact.removed_edges.push((eid, edge));
                }
            } else {
                // 是叶 — 剪到最近 fork
                let leaf_idx = self
                    .edges
                    .get(&eid)
                    .and_then(|e| {
                        e.tree
                            .leaves()
                            .find(|(_, c)| *c == coord)
                            .map(|(i, _)| i)
                    });
                let Some(leaf_idx) = leaf_idx else {
                    continue;
                };
                let outcome = self
                    .edges
                    .get_mut(&eid)
                    .unwrap()
                    .tree
                    .prune_to_node(leaf_idx);
                match outcome {
                    PruneOutcome::WholeTreeCollapsed => {
                        if let Some(edge) = self.remove_edge(eid) {
                            impact.removed_edges.push((eid, edge));
                        }
                    }
                    PruneOutcome::Pruned {
                        fork_attach_cell,
                        branch_cells,
                        branch_parent,
                    } => {
                        // 同步两索引:被剪段的 wire/leaf 都要从 cell_to_edge / endpoint_to_edges 拿掉。
                        // 简化做法:删边对应的所有 cell 反查项,然后再按当前 tree 重建。
                        self.reindex_edge(eid);
                        impact.pruned_branches.push((
                            eid,
                            PrunedBranch {
                                fork_attach_cell,
                                branch_cells,
                                branch_parent,
                            },
                        ));
                    }
                }
            }
        }

        // mod_source 失效降级(coord 是某 plastic edge 的 mod_source,不是其端点)
        let demote_targets: Vec<EdgeId> = self
            .edges
            .iter()
            .filter_map(|(eid, e)| {
                if e.mod_source.map(|m| m.coord()) == Some(coord) {
                    Some(*eid)
                } else {
                    None
                }
            })
            .collect();
        for eid in demote_targets {
            let edge = self.edges.get_mut(&eid).unwrap();
            impact.demoted_plastic.push(DemoteRecord {
                edge: eid,
                was_plastic: edge.plastic,
                was_mod_source: edge.mod_source,
            });
            edge.plastic = false;
            edge.mod_source = None;
        }

        impact
    }

    /// Spec §3.3。**在 Grid 实际改 kind 后调用**(因为只关心 new_kind 的类型)。
    pub(crate) fn on_neuron_kind_replaced(
        &mut self,
        coord: CellCoord,
        old_kind: NeuronKind,
        new_kind: NeuronKind,
    ) -> KindReplaceImpact {
        let mut impact = KindReplaceImpact::default();
        if old_kind == NeuronKind::Modulator && new_kind != NeuronKind::Modulator {
            let demote_targets: Vec<EdgeId> = self
                .edges
                .iter()
                .filter_map(|(eid, e)| {
                    if e.mod_source.map(|m| m.coord()) == Some(coord) {
                        Some(*eid)
                    } else {
                        None
                    }
                })
                .collect();
            for eid in demote_targets {
                let edge = self.edges.get_mut(&eid).unwrap();
                impact.demoted_plastic.push(DemoteRecord {
                    edge: eid,
                    was_plastic: edge.plastic,
                    was_mod_source: edge.mod_source,
                });
                edge.plastic = false;
                edge.mod_source = None;
            }
        }
        impact
    }

    /// 内部:某条边 tree 改变后,清掉它在两索引里的旧记录并按当前 tree 重建。
    fn reindex_edge(&mut self, eid: EdgeId) {
        // 先按 cell_to_edge 反查:把所有指向 eid 的 entry 删掉
        let stale_wires: Vec<CellCoord> = self
            .cell_to_edge
            .iter()
            .filter_map(|(c, e)| if *e == eid { Some(*c) } else { None })
            .collect();
        for c in stale_wires {
            self.cell_to_edge.remove(&c);
        }
        // endpoint_to_edges 反查:把含 eid 的桶里 eid 去掉
        let stale_eps: Vec<CellCoord> = self
            .endpoint_to_edges
            .iter()
            .filter_map(|(c, v)| if v.contains(&eid) { Some(*c) } else { None })
            .collect();
        for c in stale_eps {
            if let Some(v) = self.endpoint_to_edges.get_mut(&c) {
                v.retain(|x| *x != eid);
                if v.is_empty() {
                    self.endpoint_to_edges.remove(&c);
                }
            }
        }
        // 按当前 tree 重建
        let edge = self.edges.get(&eid).unwrap();
        for wc in edge.tree.wire_cells() {
            self.cell_to_edge.insert(wc, eid);
        }
        for ep in edge.tree.endpoint_cells() {
            self.endpoint_to_edges.entry(ep).or_default().push(eid);
        }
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
            if let Some(ms) = e.mod_source
                && !matches!(grid.get(ms.coord()), CellContents::Neuron(NeuronKind::Modulator))
            {
                return Err(format!("I-5 violated: edge {:?} mod_source not Modulator", eid));
            }
            if !e.thickness_d.is_finite() || e.thickness_d <= 0.0 {
                return Err(format!("invalid thickness on edge {:?}", eid));
            }
            if e.plastic != e.mod_source.is_some() {
                return Err(format!(
                    "plastic/mod_source mismatch on edge {:?}: plastic={}, mod_source={:?}",
                    eid, e.plastic, e.mod_source
                ));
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
        let eid = r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap();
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
        let e1 = r.place_edge(&grid, t1, 1.0, 1.0, false, None).unwrap();
        let e2 = r.place_edge(&grid, t2, 1.0, 1.0, false, None).unwrap();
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
        let eid = r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap();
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
        let err = r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap_err();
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
        let err = r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap_err();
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
        r.place_edge(&grid, t1, 1.0, 1.0, false, None).unwrap();
        // Either PathThroughNeuron (passes through (0,2,0) neuron) or CellOccupied — both valid.
        let err = r.place_edge(&grid, t2, 1.0, 1.0, false, None).unwrap_err();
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
            .place_edge(&grid, tree, 1.0, 1.0, true, Some(PathEndpoint(c(0, 5, 0))))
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
        let err = r.place_edge(&grid, tree, 0.0, 1.0, false, None).unwrap_err();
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
            r.place_edge(&g, t, 1.0, 1.0, false, None).unwrap();
        }
        assert_eq!(r.edges_at_endpoint(c(0, 0, 0)).len(), 6);
        r.validate_invariants(&g).unwrap();

        // 7th source: any path into (0,0,0) must reuse one of the six occupied neighbor cells.
        g.place(c(0, 3, 1), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        let t7 = PathTree::from_path(vec![
            c(0, 3, 1), c(0, 2, 1), c(0, 1, 1), c(0, 1, 0), c(0, 0, 0),
        ])
        .unwrap();
        let err = r.place_edge(&g, t7, 1.0, 1.0, false, None).unwrap_err();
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
        let eid = r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap();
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
        let e1 = r.place_edge(&grid, t1, 1.0, 1.0, false, None).unwrap();
        r.remove_edge(e1).unwrap();
        let e2 = r.place_edge(&grid, t2, 1.0, 1.0, false, None).unwrap();
        assert_ne!(e1, e2);
    }

    #[test]
    fn remove_source_neuron_cascades_whole_edge() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap();

        let impact = r.on_neuron_removed(c(0, 0, 0));
        assert_eq!(impact.removed_edges.len(), 1);
        assert_eq!(impact.removed_edges[0].0, eid);
        assert!(impact.pruned_branches.is_empty());
        assert!(r.get(eid).is_none());
        assert!(r.edges_at_endpoint(c(0, 0, 0)).is_empty());
    }

    #[test]
    fn remove_target_leaf_prunes_branch_keeps_siblings() {
        let mut g = Grid::new();
        g.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        g.place(c(0, 2, 0), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        g.place(c(0, 1, 1), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        let mut tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        tree.graft_branch(1, vec![c(0, 1, 1)]).unwrap();
        let mut r = Routes::new();
        let eid = r.place_edge(&g, tree, 1.0, 1.0, false, None).unwrap();

        let impact = r.on_neuron_removed(c(0, 1, 1));
        assert!(impact.removed_edges.is_empty());
        assert_eq!(impact.pruned_branches.len(), 1);
        let (pruned_eid, pb) = &impact.pruned_branches[0];
        assert_eq!(*pruned_eid, eid);
        assert_eq!(pb.fork_attach_cell, c(0, 1, 0));
        assert_eq!(pb.branch_cells, vec![c(0, 1, 1)]);
        let edge = r.get(eid).unwrap();
        assert!(edge.tree.is_path());
        let leaves: Vec<_> = edge.tree.leaves().map(|(_, c)| c).collect();
        assert_eq!(leaves, vec![c(0, 2, 0)]);
        r.validate_invariants(&g).unwrap();
    }

    #[test]
    fn remove_modulator_demotes_plastic_edge() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
            (c(0, 5, 0), NeuronKind::Modulator),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r
            .place_edge(&grid, tree, 1.0, 1.0, true, Some(PathEndpoint(c(0, 5, 0))))
            .unwrap();
        assert!(r.get(eid).unwrap().plastic);

        let impact = r.on_neuron_removed(c(0, 5, 0));
        assert!(impact.removed_edges.is_empty());
        assert_eq!(impact.demoted_plastic.len(), 1);
        let d = &impact.demoted_plastic[0];
        assert_eq!(d.edge, eid);
        assert!(d.was_plastic);
        assert_eq!(d.was_mod_source, Some(PathEndpoint(c(0, 5, 0))));
        let edge = r.get(eid).unwrap();
        assert!(!edge.plastic);
        assert!(edge.mod_source.is_none());
        assert_eq!(edge.tree.root(), c(0, 0, 0));
    }

    #[test]
    fn remove_neuron_that_is_both_source_and_leaf() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::InterExc),
            (c(0, 4, 0), NeuronKind::Motor),
        ]);
        let t1 = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let t2 = PathTree::from_path(vec![c(0, 2, 0), c(0, 3, 0), c(0, 4, 0)]).unwrap();
        let mut r = Routes::new();
        let e1 = r.place_edge(&grid, t1, 1.0, 1.0, false, None).unwrap();
        let e2 = r.place_edge(&grid, t2, 1.0, 1.0, false, None).unwrap();

        let impact = r.on_neuron_removed(c(0, 2, 0));
        let removed_ids: Vec<_> = impact.removed_edges.iter().map(|(i, _)| *i).collect();
        assert!(removed_ids.contains(&e2));
        // e1 是 leaf 被剪 — 单端 path 全删
        assert!(removed_ids.contains(&e1));
        assert!(r.get(e1).is_none());
        assert!(r.get(e2).is_none());
    }

    #[test]
    fn place_edge_plastic_without_mod_source_rejected() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let err = r.place_edge(&grid, tree, 1.0, 1.0, true, None).unwrap_err();
        assert!(matches!(err, PlaceEdgeError::PlasticModSourceMismatch { plastic: true, has_mod_source: false }));
    }

    #[test]
    fn place_edge_mod_source_without_plastic_rejected() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
            (c(0, 5, 0), NeuronKind::Modulator),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let err = r
            .place_edge(&grid, tree, 1.0, 1.0, false, Some(PathEndpoint(c(0, 5, 0))))
            .unwrap_err();
        assert!(matches!(err, PlaceEdgeError::PlasticModSourceMismatch { plastic: false, has_mod_source: true }));
    }

    #[test]
    fn replace_modulator_demotes_dependent_plastic_edges() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
            (c(0, 5, 0), NeuronKind::Modulator),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r
            .place_edge(&grid, tree, 1.0, 1.0, true, Some(PathEndpoint(c(0, 5, 0))))
            .unwrap();

        let impact = r.on_neuron_kind_replaced(c(0, 5, 0), NeuronKind::Modulator, NeuronKind::InterExc);
        assert_eq!(impact.demoted_plastic.len(), 1);
        let d = &impact.demoted_plastic[0];
        assert_eq!(d.edge, eid);
        assert!(d.was_plastic);
        let edge = r.get(eid).unwrap();
        assert!(!edge.plastic);
        assert!(edge.mod_source.is_none());
    }

    #[test]
    fn replace_modulator_to_modulator_no_op() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
            (c(0, 5, 0), NeuronKind::Modulator),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r
            .place_edge(&grid, tree, 1.0, 1.0, true, Some(PathEndpoint(c(0, 5, 0))))
            .unwrap();
        let impact = r.on_neuron_kind_replaced(c(0, 5, 0), NeuronKind::Modulator, NeuronKind::Modulator);
        assert!(impact.demoted_plastic.is_empty());
        assert!(r.get(eid).unwrap().plastic);
    }

    #[test]
    fn replace_non_modulator_no_demote() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::Motor),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap();
        let impact = r.on_neuron_kind_replaced(c(0, 0, 0), NeuronKind::SensorOn, NeuronKind::InterExc);
        assert!(impact.demoted_plastic.is_empty());
    }

    #[test]
    fn weight_cross_range_005_plastic_accepts_fixed_rejects() {
        // 0.05: accepted as plastic, rejected as fixed — proves range branches on `plastic`.
        {
            let grid = neuron_grid_with(&[
                (c(0, 0, 0), NeuronKind::SensorOn),
                (c(0, 2, 0), NeuronKind::InterExc),
            ]);
            let mut r = Routes::new();
            let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
            let err = r.place_edge(&grid, tree, 1.0, 0.05, false, None).unwrap_err();
            assert!(matches!(err, PlaceEdgeError::WeightOutOfRange { plastic: false, .. }));
        }
        {
            let grid = neuron_grid_with(&[
                (c(0, 0, 0), NeuronKind::SensorOn),
                (c(0, 2, 0), NeuronKind::InterExc),
                (c(0, 5, 0), NeuronKind::Modulator),
            ]);
            let mut r = Routes::new();
            let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
            r.place_edge(&grid, tree, 1.0, 0.05, true, Some(PathEndpoint(c(0, 5, 0))))
                .unwrap();
        }
    }

    #[test]
    fn weight_shared_boundaries_accepted() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::InterExc),
            (c(0, 5, 0), NeuronKind::Modulator),
        ]);
        for w in [0.1_f32, 1.0] {
            let mut r = Routes::new();
            let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
            r.place_edge(&grid, tree, 1.0, w, false, None).unwrap();
        }
        for w in [0.0_f32, 1.0] {
            let mut r = Routes::new();
            let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
            r.place_edge(&grid, tree, 1.0, w, true, Some(PathEndpoint(c(0, 5, 0))))
                .unwrap();
        }
    }

    #[test]
    fn weight_out_of_range_rejected() {
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::InterExc),
        ]);
        for w in [1.5_f32, -0.1, f32::INFINITY, f32::NEG_INFINITY] {
            let mut r = Routes::new();
            let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
            let err = r.place_edge(&grid, tree, 1.0, w, false, None).unwrap_err();
            assert!(matches!(err, PlaceEdgeError::WeightOutOfRange { .. }), "w={w}");
        }
        // plastic=true out-of-range also rejected (pins the plastic upper bound)
        {
            let grid = neuron_grid_with(&[
                (c(0, 0, 0), NeuronKind::SensorOn),
                (c(0, 2, 0), NeuronKind::InterExc),
                (c(0, 5, 0), NeuronKind::Modulator),
            ]);
            for w in [1.5_f32, -0.1] {
                let mut r = Routes::new();
                let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
                let err = r
                    .place_edge(&grid, tree, 1.0, w, true, Some(PathEndpoint(c(0, 5, 0))))
                    .unwrap_err();
                assert!(matches!(err, PlaceEdgeError::WeightOutOfRange { plastic: true, .. }), "plastic w={w}");
            }
        }
    }

    #[test]
    fn weight_nan_rejected() {
        // Pins accept-if-in-range form: reject-if-out (w<lo||w>hi) would let NaN through.
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::InterExc),
        ]);
        let mut r = Routes::new();
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let err = r.place_edge(&grid, tree, 1.0, f32::NAN, false, None).unwrap_err();
        assert!(matches!(err, PlaceEdgeError::WeightOutOfRange { .. }));
    }

    #[test]
    fn set_edge_weight_in_range_mutates() {
        use crate::routing::edge::SetEdgeParamError;
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::InterExc),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap();
        assert_eq!(r.set_edge_weight(eid, 0.4), Ok(()));
        assert_eq!(r.get(eid).unwrap().weight, 0.4);
        assert!(matches!(
            r.set_edge_weight(eid, 0.05),
            Err(SetEdgeParamError::WeightOutOfRange { plastic: false, .. })
        ));
        assert_eq!(r.get(eid).unwrap().weight, 0.4);
        assert!(matches!(
            r.set_edge_weight(eid, f32::NAN),
            Err(SetEdgeParamError::WeightOutOfRange { .. })
        ));
        assert!(matches!(
            r.set_edge_weight(EdgeId(999), 0.5),
            Err(SetEdgeParamError::EdgeNotFound(_))
        ));
    }

    #[test]
    fn set_edge_thickness_validates() {
        use crate::routing::edge::SetEdgeParamError;
        let grid = neuron_grid_with(&[
            (c(0, 0, 0), NeuronKind::SensorOn),
            (c(0, 2, 0), NeuronKind::InterExc),
        ]);
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let mut r = Routes::new();
        let eid = r.place_edge(&grid, tree, 1.0, 1.0, false, None).unwrap();
        assert_eq!(r.set_edge_thickness(eid, 2.5), Ok(()));
        assert_eq!(r.get(eid).unwrap().thickness_d, 2.5);
        assert!(matches!(
            r.set_edge_thickness(eid, 0.0),
            Err(SetEdgeParamError::InvalidThickness(_))
        ));
        assert!(matches!(
            r.set_edge_thickness(eid, f32::INFINITY),
            Err(SetEdgeParamError::InvalidThickness(_))
        ));
        assert!(matches!(
            r.set_edge_thickness(eid, -1.0),
            Err(SetEdgeParamError::InvalidThickness(_))
        ));
        assert_eq!(r.get(eid).unwrap().thickness_d, 2.5);
    }
}
