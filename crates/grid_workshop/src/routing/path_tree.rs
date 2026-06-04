use crate::core::coord::CellCoord;
use smallvec::SmallVec;

/// Spec §2.2 — 单一扁平表示:`cells` index 即节点 id,`parent[0] = None`。
/// 退化为 path 时 `parent` 是单调链 `None, Some(0), Some(1), ...`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathTree {
    cells: Vec<CellCoord>,
    parent: Vec<Option<u16>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathTreeError {
    /// 输入路径为空
    Empty,
    /// 输入路径相邻 cell 不是 6-邻居
    Discontinuous { from: CellCoord, to: CellCoord },
    /// graft 的 attach_at 超出当前节点数
    AttachOutOfRange { attach: u16, len: u16 },
    /// graft 的 branch 第一格不与 attach 相邻
    BranchNotAdjacent { attach: CellCoord, first: CellCoord },
    /// graft 的 branch 自身不连续
    BranchDiscontinuous { from: CellCoord, to: CellCoord },
    /// graft 的 branch 在 65k cell 上限
    TooManyCells,
}

impl PathTree {
    /// 从 cells 序列构造单调链(退化 path)。要求 cells.len() >= 1,且相邻 6-邻居。
    pub fn from_path(cells: Vec<CellCoord>) -> Result<Self, PathTreeError> {
        if cells.is_empty() {
            return Err(PathTreeError::Empty);
        }
        if cells.len() > u16::MAX as usize {
            return Err(PathTreeError::TooManyCells);
        }
        for w in cells.windows(2) {
            if !is_six_neighbor(w[0], w[1]) {
                return Err(PathTreeError::Discontinuous { from: w[0], to: w[1] });
            }
        }
        let mut parent: Vec<Option<u16>> = Vec::with_capacity(cells.len());
        parent.push(None);
        for i in 1..cells.len() {
            parent.push(Some((i - 1) as u16));
        }
        Ok(Self { cells, parent })
    }

    /// 从已存在 attach_at 节点引出新分支。branch_cells[0] 必须与 cells[attach_at] 相邻。
    pub fn graft_branch(
        &mut self,
        attach_at: u16,
        branch_cells: Vec<CellCoord>,
    ) -> Result<(), PathTreeError> {
        if branch_cells.is_empty() {
            return Err(PathTreeError::Empty);
        }
        let attach_idx = attach_at as usize;
        if attach_idx >= self.cells.len() {
            return Err(PathTreeError::AttachOutOfRange {
                attach: attach_at,
                len: self.cells.len() as u16,
            });
        }
        let attach_cell = self.cells[attach_idx];
        if !is_six_neighbor(attach_cell, branch_cells[0]) {
            return Err(PathTreeError::BranchNotAdjacent {
                attach: attach_cell,
                first: branch_cells[0],
            });
        }
        for w in branch_cells.windows(2) {
            if !is_six_neighbor(w[0], w[1]) {
                return Err(PathTreeError::BranchDiscontinuous { from: w[0], to: w[1] });
            }
        }
        if self.cells.len() + branch_cells.len() > u16::MAX as usize {
            return Err(PathTreeError::TooManyCells);
        }
        let first_new = self.cells.len() as u16;
        self.cells.push(branch_cells[0]);
        self.parent.push(Some(attach_at));
        for (i, cell) in branch_cells.iter().enumerate().skip(1) {
            self.cells.push(*cell);
            self.parent.push(Some(first_new + (i - 1) as u16));
        }
        Ok(())
    }

    /// 剪枝到最近 fork(spec §3.2.3)。`leaf` 必须真是当前 tree 的叶。
    /// 返回剪掉的分支信息(用于 undo);若整棵塌成空(单端 path 全删),返回 WholeTreeCollapsed。
    pub fn prune_to_node(&mut self, leaf: u16) -> PruneOutcome {
        let leaf_idx = leaf as usize;
        debug_assert!(leaf_idx < self.cells.len(), "leaf out of range");
        debug_assert!(self.is_leaf(leaf), "node {} is not a leaf", leaf);

        let mut to_remove: Vec<u16> = Vec::new();
        let mut cursor = leaf;
        loop {
            to_remove.push(cursor);
            let p = self.parent[cursor as usize];
            match p {
                None => {
                    return PruneOutcome::WholeTreeCollapsed;
                }
                Some(parent_idx) => {
                    if self.child_count(parent_idx) >= 2 {
                        let fork_attach_cell = self.cells[parent_idx as usize];
                        let branch_cells: Vec<CellCoord> = to_remove
                            .iter()
                            .rev()
                            .map(|&i| self.cells[i as usize])
                            .collect();
                        let mut branch_parent: Vec<Option<u16>> =
                            Vec::with_capacity(branch_cells.len());
                        branch_parent.push(None);
                        for i in 1..branch_cells.len() {
                            branch_parent.push(Some((i - 1) as u16));
                        }
                        self.remove_indices(&to_remove);
                        return PruneOutcome::Pruned {
                            fork_attach_cell,
                            branch_cells,
                            branch_parent,
                        };
                    }
                    cursor = parent_idx;
                }
            }
        }
    }

    pub fn root(&self) -> CellCoord {
        self.cells[0]
    }

    pub fn cells(&self) -> &[CellCoord] {
        &self.cells
    }

    pub fn parent(&self) -> &[Option<u16>] {
        &self.parent
    }

    pub fn leaves(&self) -> impl Iterator<Item = (u16, CellCoord)> + '_ {
        (0..self.cells.len() as u16).filter_map(|i| {
            if self.is_leaf(i) {
                Some((i, self.cells[i as usize]))
            } else {
                None
            }
        })
    }

    pub fn endpoint_cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        let root = self.cells[0];
        std::iter::once(root).chain(
            (1..self.cells.len() as u16).filter_map(|i| {
                if self.is_leaf(i) {
                    Some(self.cells[i as usize])
                } else {
                    None
                }
            }),
        )
    }

    pub fn wire_cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        (1..self.cells.len() as u16).filter_map(|i| {
            if !self.is_leaf(i) {
                Some(self.cells[i as usize])
            } else {
                None
            }
        })
    }

    pub fn is_path(&self) -> bool {
        let mut child_count: Vec<u8> = vec![0; self.cells.len()];
        for &p in &self.parent {
            if let Some(p) = p {
                child_count[p as usize] += 1;
            }
        }
        child_count.iter().all(|&c| c <= 1)
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn is_leaf(&self, i: u16) -> bool {
        !self.parent.contains(&Some(i))
    }

    /// 同层 ↔ 跨层步长不同(spec §3.1)。pathlen 单位是 μm,不是 cell 数。
    pub fn pathlen_total_um(&self) -> f32 {
        let mut total = 0.0;
        for (i, parent) in self.parent.iter().enumerate() {
            if let Some(p) = parent {
                total += segment_length_um(self.cells[*p as usize], self.cells[i]);
            }
        }
        total
    }

    /// 从 root 沿 parent 链走到 `leaf` 的累计长度。
    pub fn pathlen_to_leaf_um(&self, leaf: u16) -> f32 {
        let mut total = 0.0;
        let mut cursor = leaf;
        loop {
            match self.parent[cursor as usize] {
                None => return total,
                Some(p) => {
                    total += segment_length_um(
                        self.cells[p as usize],
                        self.cells[cursor as usize],
                    );
                    cursor = p;
                }
            }
        }
    }

    fn child_count(&self, i: u16) -> usize {
        self.parent.iter().filter(|p| **p == Some(i)).count()
    }

    /// 拓扑合法性自检(I-6):parent 长度 = cells 长度,恰一个 None,其余指向更小 index。
    pub(crate) fn validate_topology(&self) -> bool {
        if self.cells.len() != self.parent.len() || self.cells.is_empty() {
            return false;
        }
        let mut root_count = 0usize;
        for (i, p) in self.parent.iter().enumerate() {
            match p {
                None => root_count += 1,
                Some(pi) => {
                    if (*pi as usize) >= i {
                        return false;
                    }
                }
            }
        }
        root_count == 1
    }

    /// 删除一批 index 并重映射 parent。要求 indices 是当前 tree 的真子集,
    /// 且它们的 parents 不在 indices 中(由 prune_to_node 的回溯逻辑保证)。
    fn remove_indices(&mut self, indices: &[u16]) {
        let mut remove_set: SmallVec<[bool; 64]> = smallvec::smallvec![false; self.cells.len()];
        for &i in indices {
            remove_set[i as usize] = true;
        }
        let mut remap: Vec<Option<u16>> = Vec::with_capacity(self.cells.len());
        let mut new_idx: u16 = 0;
        for i in 0..self.cells.len() {
            if remove_set[i] {
                remap.push(None);
            } else {
                remap.push(Some(new_idx));
                new_idx += 1;
            }
        }
        let mut new_cells: Vec<CellCoord> = Vec::with_capacity(new_idx as usize);
        let mut new_parent: Vec<Option<u16>> = Vec::with_capacity(new_idx as usize);
        for i in 0..self.cells.len() {
            if remove_set[i] {
                continue;
            }
            new_cells.push(self.cells[i]);
            new_parent.push(match self.parent[i] {
                None => None,
                Some(p) => remap[p as usize],
            });
        }
        self.cells = new_cells;
        self.parent = new_parent;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneOutcome {
    Pruned {
        fork_attach_cell: CellCoord,
        branch_cells: Vec<CellCoord>,
        branch_parent: Vec<Option<u16>>,
    },
    /// 单端 path 整棵塌空 — caller 应整删 edge。
    WholeTreeCollapsed,
}

fn is_six_neighbor(a: CellCoord, b: CellCoord) -> bool {
    let dl = (a.layer - b.layer).abs();
    let dx = (a.x - b.x).abs();
    let dy = (a.y - b.y).abs();
    matches!((dl, dx, dy), (0, 1, 0) | (0, 0, 1) | (1, 0, 0))
}

/// 6-邻居 cell 对之间的物理距离。同层步 = CELL_PITCH_UM、跨层步 = LAYER_HEIGHT_UM。
pub(crate) fn segment_length_um(a: CellCoord, b: CellCoord) -> f32 {
    use crate::constants::biology::{CELL_PITCH_UM, LAYER_HEIGHT_UM};
    if a.layer != b.layer {
        LAYER_HEIGHT_UM
    } else {
        CELL_PITCH_UM
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::biology::{CELL_PITCH_UM, LAYER_HEIGHT_UM};
    use crate::core::coord::CellCoord;

    fn c(layer: i32, x: i32, y: i32) -> CellCoord {
        CellCoord::new(layer, x, y)
    }

    #[test]
    fn from_path_single_cell_ok() {
        let t = PathTree::from_path(vec![c(0, 0, 0)]).unwrap();
        assert_eq!(t.len(), 1);
        assert!(t.is_path());
        assert!(t.validate_topology());
    }

    #[test]
    fn from_path_two_cells_chain() {
        let t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0)]).unwrap();
        assert_eq!(t.root(), c(0, 0, 0));
        assert!(t.is_path());
        let leaves: Vec<_> = t.leaves().collect();
        assert_eq!(leaves, vec![(1, c(0, 1, 0))]);
    }

    #[test]
    fn from_path_discontinuous_rejected() {
        let err = PathTree::from_path(vec![c(0, 0, 0), c(0, 2, 0)]).unwrap_err();
        assert!(matches!(err, PathTreeError::Discontinuous { .. }));
    }

    #[test]
    fn from_path_empty_rejected() {
        let err = PathTree::from_path(vec![]).unwrap_err();
        assert_eq!(err, PathTreeError::Empty);
    }

    #[test]
    fn graft_branch_creates_fork() {
        let mut t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        t.graft_branch(1, vec![c(0, 1, 1)]).unwrap();
        assert!(!t.is_path());
        assert!(t.validate_topology());
        let leaves: Vec<_> = t.leaves().map(|(_, c)| c).collect();
        assert!(leaves.contains(&c(0, 2, 0)));
        assert!(leaves.contains(&c(0, 1, 1)));
        assert_eq!(leaves.len(), 2);
    }

    #[test]
    fn graft_branch_attach_out_of_range_rejected() {
        let mut t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0)]).unwrap();
        let err = t.graft_branch(5, vec![c(0, 0, 1)]).unwrap_err();
        assert!(matches!(err, PathTreeError::AttachOutOfRange { .. }));
    }

    #[test]
    fn graft_branch_not_adjacent_rejected() {
        let mut t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0)]).unwrap();
        let err = t.graft_branch(0, vec![c(0, 5, 0)]).unwrap_err();
        assert!(matches!(err, PathTreeError::BranchNotAdjacent { .. }));
    }

    #[test]
    fn prune_single_path_collapses() {
        let mut t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let outcome = t.prune_to_node(2);
        assert_eq!(outcome, PruneOutcome::WholeTreeCollapsed);
    }

    #[test]
    fn prune_branch_back_to_fork() {
        let mut t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        t.graft_branch(1, vec![c(0, 1, 1)]).unwrap();
        let outcome = t.prune_to_node(3);
        match outcome {
            PruneOutcome::Pruned { fork_attach_cell, branch_cells, branch_parent } => {
                assert_eq!(fork_attach_cell, c(0, 1, 0));
                assert_eq!(branch_cells, vec![c(0, 1, 1)]);
                assert_eq!(branch_parent, vec![None]);
            }
            _ => panic!("expected Pruned"),
        }
        assert!(t.is_path());
        assert!(t.validate_topology());
        assert_eq!(t.root(), c(0, 0, 0));
        let leaves: Vec<_> = t.leaves().map(|(_, c)| c).collect();
        assert_eq!(leaves, vec![c(0, 2, 0)]);
    }

    #[test]
    fn prune_through_intermediate_to_nearest_fork() {
        let mut t = PathTree::from_path(vec![
            c(0, 0, 0),
            c(0, 1, 0),
            c(0, 2, 0),
            c(0, 3, 0),
            c(0, 4, 0),
        ])
        .unwrap();
        t.graft_branch(1, vec![c(0, 1, 1)]).unwrap();
        let outcome = t.prune_to_node(4);
        match outcome {
            PruneOutcome::Pruned { fork_attach_cell, branch_cells, .. } => {
                assert_eq!(fork_attach_cell, c(0, 1, 0));
                assert_eq!(branch_cells, vec![c(0, 2, 0), c(0, 3, 0), c(0, 4, 0)]);
            }
            _ => panic!("expected Pruned"),
        }
        assert!(t.is_path());
    }

    #[test]
    fn endpoint_and_wire_cells_disjoint_and_complete() {
        let mut t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        t.graft_branch(1, vec![c(0, 1, 1), c(0, 1, 2)]).unwrap();
        let endpoints: std::collections::HashSet<_> = t.endpoint_cells().collect();
        let wires: std::collections::HashSet<_> = t.wire_cells().collect();
        assert_eq!(endpoints.len(), 3);
        assert_eq!(wires.len(), 2);
        assert!(endpoints.is_disjoint(&wires));
        let all: std::collections::HashSet<_> = t.cells().iter().copied().collect();
        let union: std::collections::HashSet<_> = endpoints.union(&wires).copied().collect();
        assert_eq!(union, all);
    }

    #[test]
    fn pathlen_total_two_same_layer_steps() {
        let t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let expected = 2.0 * CELL_PITCH_UM;
        assert!((t.pathlen_total_um() - expected).abs() < 1e-4);
    }

    #[test]
    fn pathlen_total_mixed_layer_and_same_layer_steps() {
        let t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(1, 1, 0), c(1, 2, 0)]).unwrap();
        let expected = 2.0 * CELL_PITCH_UM + 1.0 * LAYER_HEIGHT_UM;
        assert!((t.pathlen_total_um() - expected).abs() < 1e-4);
    }

    #[test]
    fn pathlen_to_leaf_traces_parent_chain() {
        let t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let expected = 2.0 * CELL_PITCH_UM;
        assert!((t.pathlen_to_leaf_um(2) - expected).abs() < 1e-4);
    }

    #[test]
    fn pathlen_to_leaf_with_fork() {
        let mut t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        t.graft_branch(1, vec![c(0, 1, 1), c(0, 1, 2)]).unwrap();
        let len_to_2 = t.pathlen_to_leaf_um(2);
        let len_to_4 = t.pathlen_to_leaf_um(4);
        assert!((len_to_2 - 2.0 * CELL_PITCH_UM).abs() < 1e-4);
        assert!((len_to_4 - 3.0 * CELL_PITCH_UM).abs() < 1e-4);
    }

    #[test]
    fn pathlen_total_includes_all_segments_including_branches() {
        let mut t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        t.graft_branch(1, vec![c(0, 1, 1), c(0, 1, 2)]).unwrap();
        let expected = 4.0 * CELL_PITCH_UM;
        assert!((t.pathlen_total_um() - expected).abs() < 1e-4);
    }
}
