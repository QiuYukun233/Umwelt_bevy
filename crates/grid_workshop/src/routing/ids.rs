use crate::core::coord::CellCoord;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct EdgeId(pub u32);

/// coord-as-id 的 newtype 包装(宪法 §3、spec §2.1)。
/// 未来若改成 explicit NeuronId 是局部改动,不是全仓 sweep。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PathEndpoint(pub CellCoord);

impl PathEndpoint {
    pub fn coord(self) -> CellCoord {
        self.0
    }
}

impl From<CellCoord> for PathEndpoint {
    fn from(c: CellCoord) -> Self {
        Self(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_id_is_distinct_per_value() {
        assert_ne!(EdgeId(0), EdgeId(1));
    }

    #[test]
    fn edge_id_hashable() {
        use std::collections::HashSet;
        let mut set = HashSet::new();
        set.insert(EdgeId(7));
        set.insert(EdgeId(7));
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn path_endpoint_round_trips_coord() {
        let c = CellCoord::new(0, 1, 2);
        let e: PathEndpoint = c.into();
        assert_eq!(e.coord(), c);
    }

    #[test]
    fn path_endpoint_hashable_distinct_from_other_coords() {
        let a = PathEndpoint(CellCoord::new(0, 0, 0));
        let b = PathEndpoint(CellCoord::new(0, 0, 1));
        assert_ne!(a, b);
    }
}
