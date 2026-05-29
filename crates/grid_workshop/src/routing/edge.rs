use crate::core::coord::CellCoord;
use crate::routing::ids::{EdgeId, PathEndpoint};
use crate::routing::path_tree::PathTree;

/// Spec §2.1。
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub tree: PathTree,
    /// 真实单位 μm;C-2 只存,√d 物理在 C-4 编译时展开(宪法 §4)。
    pub thickness_d: f32,
    /// 玩家授权的突触权重(magnitude-only)。固定边 ∈ [0.1, 1.0];可塑边 ∈ [0, 1]
    /// (单值同时充当先天 baseline 与 tick-0 起点)。符号由源神经元类型定,不进 weight。
    pub weight: f32,
    pub plastic: bool,
    /// None → 固定连接;Some(coord) → 可塑且绑该 modulator。
    pub mod_source: Option<PathEndpoint>,
}

/// Spec §3.1。
///
/// Note: spec §3.1 also lists `Discontinuous { from, to }`. That case is caught earlier
/// at `PathTree::from_path` time (returns `PathTreeError::Discontinuous`), so by the
/// time `place_edge` runs, continuity is already an invariant. No corresponding variant
/// is needed on `PlaceEdgeError`.
#[derive(Debug, Clone, PartialEq)]
pub enum PlaceEdgeError {
    /// root 或某 leaf cell 在 Grid 上不是 Neuron (I-1)
    EndpointNotNeuron(CellCoord),
    /// 路径中某线格已被其他边占用 (I-2 / 宪法 §2 no-overlap)
    CellOccupied { cell: CellCoord, by: EdgeId },
    /// 路径中某中间 cell 是 Neuron(不能借另一神经元胞体中转 — 宪法 §2)
    PathThroughNeuron(CellCoord),
    /// mod_source 指向的 cell 不是 Modulator 神经元 (I-5)
    ModSourceNotModulator(CellCoord),
    /// tree 拓扑非法
    InvalidTreeTopology,
    /// `plastic` 与 `mod_source` 必须配对:plastic=true ⟺ mod_source.is_some() (spec §2.1 / 宪法 §4)
    PlasticModSourceMismatch { plastic: bool, has_mod_source: bool },
    /// 厚度非正
    InvalidThickness(f32),
    /// weight 超出 plastic-aware 合法区间(固定 [0.1,1.0] / 可塑 [0,1]);NaN/inf 也走这里
    WeightOutOfRange { weight: f32, plastic: bool },
}

/// Error for in-place edits of an existing edge's authored scalar params
/// (UI inspector setters). Mirrors the relevant `PlaceEdgeError` checks.
#[derive(Debug, Clone, PartialEq)]
pub enum SetEdgeParamError {
    /// No edge with this id (e.g. selection went stale).
    EdgeNotFound(EdgeId),
    /// thickness 非正 / 非有限
    InvalidThickness(f32),
    /// weight 超出 plastic-aware 区间;NaN/inf 也走这里
    WeightOutOfRange { weight: f32, plastic: bool },
}

/// Spec §3.2.2 — 给 undo / UI 报告用。
#[derive(Debug, Clone, PartialEq)]
pub struct NeuronRemovalImpact {
    pub removed_edges: Vec<(EdgeId, Edge)>,
    pub pruned_branches: Vec<(EdgeId, PrunedBranch)>,
    pub demoted_plastic: Vec<DemoteRecord>,
}

/// Spec §3.2.2 — undo 回插剪枝段需要的全部信息。
#[derive(Debug, Clone, PartialEq)]
pub struct PrunedBranch {
    pub fork_attach_cell: CellCoord,
    pub branch_cells: Vec<CellCoord>,
    pub branch_parent: Vec<Option<u16>>,
}

/// Spec §3.2.2 — 恢复降级前的 plastic / mod_source 配置。
#[derive(Debug, Clone, PartialEq)]
pub struct DemoteRecord {
    pub edge: EdgeId,
    pub was_plastic: bool,
    pub was_mod_source: Option<PathEndpoint>,
}

/// Spec §3.3 — replace_kind 的响应(只在 Modulator → 非 Modulator 时降级)。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KindReplaceImpact {
    pub demoted_plastic: Vec<DemoteRecord>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::coord::CellCoord;

    #[test]
    fn edge_default_fields_compile() {
        let tree = PathTree::from_path(vec![CellCoord::new(0, 0, 0), CellCoord::new(0, 1, 0)]).unwrap();
        let e = Edge {
            tree,
            thickness_d: 1.0,
            weight: 1.0,
            plastic: false,
            mod_source: None,
        };
        assert!(!e.plastic);
        assert!(e.mod_source.is_none());
    }

    #[test]
    fn place_edge_error_variants_distinguishable() {
        let a = PlaceEdgeError::EndpointNotNeuron(CellCoord::new(0, 0, 0));
        let b = PlaceEdgeError::InvalidThickness(-1.0);
        assert_ne!(a, b);
    }
}
