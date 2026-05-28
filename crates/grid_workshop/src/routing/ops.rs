use crate::core::coord::CellCoord;
use crate::core::grid::{Grid, PlaceError};
use crate::core::kind::{CellContents, NeuronKind};
use crate::routing::edge::{
    Edge, KindReplaceImpact, NeuronRemovalImpact, PlaceEdgeError,
};
use crate::routing::ids::{EdgeId, PathEndpoint};
use crate::routing::path_tree::PathTree;
use crate::routing::routes::Routes;

/// Spec §4.1 — Grid + Routes 共置入口。神经元 mutator 只能通过这个类型触发,
/// 从结构上禁止"绕过级联"破坏 I-1。
pub struct EdgeOps<'a> {
    grid: &'a mut Grid,
    routes: &'a mut Routes,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NeuronPlaceError {
    Grid(PlaceError),
}

#[derive(Debug, Clone, PartialEq)]
pub enum NeuronRemoveError {
    Empty(CellCoord),
}

#[derive(Debug, Clone, PartialEq)]
pub enum KindReplaceError {
    Empty(CellCoord),
}

impl<'a> EdgeOps<'a> {
    pub fn new(grid: &'a mut Grid, routes: &'a mut Routes) -> Self {
        Self { grid, routes }
    }

    pub fn place_neuron(
        &mut self,
        c: CellCoord,
        k: NeuronKind,
    ) -> Result<(), NeuronPlaceError> {
        self.grid
            .place(c, CellContents::Neuron(k))
            .map_err(NeuronPlaceError::Grid)
    }

    /// Spec §3.2.2 — Grid 删除前先让 Routes 级联,再实际清 Grid。
    pub fn remove_neuron(
        &mut self,
        c: CellCoord,
    ) -> Result<NeuronRemovalImpact, NeuronRemoveError> {
        match self.grid.get(c) {
            CellContents::Empty => Err(NeuronRemoveError::Empty(c)),
            CellContents::Neuron(_) => {
                let impact = self.routes.on_neuron_removed(c);
                self.grid.remove(c);
                Ok(impact)
            }
        }
    }

    /// Spec §3.3 — Grid 改 kind 后让 Routes 处理可能的降级。
    pub fn replace_kind(
        &mut self,
        c: CellCoord,
        new_kind: NeuronKind,
    ) -> Result<KindReplaceImpact, KindReplaceError> {
        let old = match self.grid.get(c) {
            CellContents::Empty => return Err(KindReplaceError::Empty(c)),
            CellContents::Neuron(k) => k,
        };
        self.grid.remove(c);
        self.grid
            .place(c, CellContents::Neuron(new_kind))
            .expect("just removed, must succeed");
        Ok(self.routes.on_neuron_kind_replaced(c, old, new_kind))
    }

    pub fn place_edge(
        &mut self,
        tree: PathTree,
        thickness_d: f32,
        weight: f32,
        plastic: bool,
        mod_source: Option<PathEndpoint>,
    ) -> Result<EdgeId, PlaceEdgeError> {
        self.routes
            .place_edge(self.grid, tree, thickness_d, weight, plastic, mod_source)
    }

    pub fn remove_edge(&mut self, eid: EdgeId) -> Option<Edge> {
        self.routes.remove_edge(eid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::coord::CellCoord;

    fn c(layer: i32, x: i32, y: i32) -> CellCoord {
        CellCoord::new(layer, x, y)
    }

    #[test]
    fn place_neuron_via_ops() {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(c(0, 0, 0), NeuronKind::Motor).unwrap();
        assert_eq!(grid.get(c(0, 0, 0)), CellContents::Neuron(NeuronKind::Motor));
    }

    #[test]
    fn remove_neuron_triggers_cascade() {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_neuron(c(0, 0, 0), NeuronKind::SensorOn).unwrap();
            ops.place_neuron(c(0, 2, 0), NeuronKind::Motor).unwrap();
            let t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
            ops.place_edge(t, 1.0, 1.0, false, None).unwrap();
            let impact = ops.remove_neuron(c(0, 0, 0)).unwrap();
            assert_eq!(impact.removed_edges.len(), 1);
        }
        assert_eq!(grid.get(c(0, 0, 0)), CellContents::Empty);
        assert_eq!(routes.edges().count(), 0);
    }

    #[test]
    fn replace_kind_triggers_demotion() {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(c(0, 0, 0), NeuronKind::SensorOn).unwrap();
        ops.place_neuron(c(0, 2, 0), NeuronKind::Motor).unwrap();
        ops.place_neuron(c(0, 5, 0), NeuronKind::Modulator).unwrap();
        let t = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        let _eid = ops
            .place_edge(t, 1.0, 1.0, true, Some(PathEndpoint(c(0, 5, 0))))
            .unwrap();
        let impact = ops.replace_kind(c(0, 5, 0), NeuronKind::InterExc).unwrap();
        assert_eq!(impact.demoted_plastic.len(), 1);
    }

    #[test]
    fn remove_empty_cell_errors() {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        let err = ops.remove_neuron(c(0, 0, 0)).unwrap_err();
        assert!(matches!(err, NeuronRemoveError::Empty(_)));
    }
}
