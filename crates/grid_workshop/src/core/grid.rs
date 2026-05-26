use crate::core::coord::CellCoord;
use crate::core::kind::CellContents;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceError {
    Occupied,
    EmptyContents,
}

#[derive(Debug, Default)]
pub struct Grid {
    cells: HashMap<CellCoord, CellContents>,
}

impl Grid {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, coord: CellCoord) -> CellContents {
        self.cells.get(&coord).copied().unwrap_or(CellContents::Empty)
    }

    pub(crate) fn place(&mut self, coord: CellCoord, contents: CellContents) -> Result<(), PlaceError> {
        if contents == CellContents::Empty {
            return Err(PlaceError::EmptyContents);
        }
        if self.cells.contains_key(&coord) {
            return Err(PlaceError::Occupied);
        }
        self.cells.insert(coord, contents);
        Ok(())
    }

    pub(crate) fn remove(&mut self, coord: CellCoord) -> Option<CellContents> {
        self.cells.remove(&coord)
    }

    pub fn occupied_cells(&self) -> impl Iterator<Item = (CellCoord, CellContents)> + '_ {
        self.cells.iter().map(|(c, k)| (*c, *k))
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::coord::CellCoord;
    use crate::core::kind::{CellContents, NeuronKind};

    fn c(layer: i32, x: i32, y: i32) -> CellCoord { CellCoord::new(layer, x, y) }

    #[test]
    fn empty_grid_get_returns_empty() {
        let g = Grid::new();
        assert_eq!(g.get(c(0, 0, 0)), CellContents::Empty);
    }

    #[test]
    fn place_neuron_then_get_returns_neuron() {
        let mut g = Grid::new();
        g.place(c(0, 1, 2), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        assert_eq!(g.get(c(0, 1, 2)), CellContents::Neuron(NeuronKind::Motor));
    }

    #[test]
    fn place_on_occupied_cell_returns_error() {
        let mut g = Grid::new();
        g.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        let err = g.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::Modulator));
        assert!(matches!(err, Err(PlaceError::Occupied)));
    }

    #[test]
    fn place_empty_is_rejected() {
        let mut g = Grid::new();
        let err = g.place(c(0, 0, 0), CellContents::Empty);
        assert!(matches!(err, Err(PlaceError::EmptyContents)));
    }

    #[test]
    fn remove_existing_returns_old_contents() {
        let mut g = Grid::new();
        g.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        let removed = g.remove(c(0, 0, 0));
        assert_eq!(removed, Some(CellContents::Neuron(NeuronKind::SensorOn)));
        assert_eq!(g.get(c(0, 0, 0)), CellContents::Empty);
    }

    #[test]
    fn remove_empty_returns_none() {
        let mut g = Grid::new();
        assert_eq!(g.remove(c(0, 0, 0)), None);
    }

    #[test]
    fn occupied_cells_iter_lists_all_placed() {
        let mut g = Grid::new();
        g.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        g.place(c(1, 2, 3), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        let mut got: Vec<_> = g.occupied_cells().collect();
        got.sort_by_key(|(coord, _)| (coord.layer, coord.x, coord.y));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].0, c(0, 0, 0));
        assert_eq!(got[0].1, CellContents::Neuron(NeuronKind::SensorOn));
        assert_eq!(got[1].0, c(1, 2, 3));
        assert_eq!(got[1].1, CellContents::Neuron(NeuronKind::Motor));
    }

    #[test]
    fn len_counts_only_occupied() {
        let mut g = Grid::new();
        assert_eq!(g.len(), 0);
        g.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        assert_eq!(g.len(), 1);
        g.remove(c(0, 0, 0));
        assert_eq!(g.len(), 0);
    }
}
