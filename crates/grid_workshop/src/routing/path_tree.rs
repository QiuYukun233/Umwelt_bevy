use crate::core::coord::CellCoord;

/// Placeholder — implemented in Task 3.
#[allow(dead_code)]
pub struct PathTree {
    pub(crate) cells: Vec<CellCoord>,
    pub(crate) parent: Vec<Option<u16>>,
}
