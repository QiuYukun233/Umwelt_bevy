#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NeuronKind {
    SensorOn,
    InterExc,
    InterInh,
    Modulator,
    Motor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellContents {
    #[default]
    Empty,
    Neuron(NeuronKind),
}

impl CellContents {
    pub fn is_occupied(self) -> bool {
        !matches!(self, CellContents::Empty)
    }

    pub fn as_neuron(self) -> Option<NeuronKind> {
        match self {
            CellContents::Neuron(k) => Some(k),
            CellContents::Empty => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_five_neuron_kinds_exist() {
        let kinds = [
            NeuronKind::SensorOn,
            NeuronKind::InterExc,
            NeuronKind::InterInh,
            NeuronKind::Modulator,
            NeuronKind::Motor,
        ];
        assert_eq!(kinds.len(), 5);
    }

    #[test]
    fn cell_contents_empty_is_default() {
        let c: CellContents = CellContents::default();
        assert_eq!(c, CellContents::Empty);
    }

    #[test]
    fn cell_contents_neuron_carries_kind() {
        let c = CellContents::Neuron(NeuronKind::Motor);
        match c {
            CellContents::Neuron(k) => assert_eq!(k, NeuronKind::Motor),
            _ => panic!("expected Neuron"),
        }
    }

    #[test]
    fn is_occupied_distinguishes_empty_from_neuron() {
        assert!(!CellContents::Empty.is_occupied());
        assert!(CellContents::Neuron(NeuronKind::SensorOn).is_occupied());
    }

    #[test]
    fn as_neuron_extracts_kind() {
        assert_eq!(CellContents::Empty.as_neuron(), None);
        assert_eq!(
            CellContents::Neuron(NeuronKind::Modulator).as_neuron(),
            Some(NeuronKind::Modulator)
        );
    }
}
