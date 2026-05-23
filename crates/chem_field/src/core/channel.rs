#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    ChemA,
    ChemB,
    ChemC,
    ChemD,
    GeometryDistance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CombineOp {
    Sum,
    Min,
}

impl Channel {
    pub fn combine_op(self) -> CombineOp {
        match self {
            Channel::ChemA | Channel::ChemB | Channel::ChemC | Channel::ChemD => CombineOp::Sum,
            Channel::GeometryDistance => CombineOp::Min,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chem_channels_use_sum_combine() {
        assert_eq!(Channel::ChemA.combine_op(), CombineOp::Sum);
        assert_eq!(Channel::ChemB.combine_op(), CombineOp::Sum);
        assert_eq!(Channel::ChemC.combine_op(), CombineOp::Sum);
        assert_eq!(Channel::ChemD.combine_op(), CombineOp::Sum);
    }

    #[test]
    fn geometry_distance_channel_uses_min_combine() {
        assert_eq!(Channel::GeometryDistance.combine_op(), CombineOp::Min);
    }
}
