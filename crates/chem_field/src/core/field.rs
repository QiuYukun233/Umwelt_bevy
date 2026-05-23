use crate::core::channel::{Channel, CombineOp};
use crate::core::contributor::Contributor;
use glam::Vec3;

pub struct Field {
    combine_op: CombineOp,
    contributors: Vec<Box<dyn Contributor>>,
}

impl Field {
    pub fn new(combine_op: CombineOp) -> Self {
        Self { combine_op, contributors: Vec::new() }
    }

    pub fn for_channel(channel: Channel) -> Self {
        Self::new(channel.combine_op())
    }

    pub fn add_contributor(&mut self, c: Box<dyn Contributor>) {
        self.contributors.push(c);
    }

    pub fn combine_op(&self) -> CombineOp {
        self.combine_op
    }

    pub fn sample(&self, pos: Vec3) -> f32 {
        match self.combine_op {
            CombineOp::Sum => self.contributors.iter().map(|c| c.sample(pos)).sum(),
            CombineOp::Min => self
                .contributors
                .iter()
                .map(|c| c.sample(pos))
                .fold(f32::INFINITY, f32::min),
        }
    }

    pub fn step(&mut self, dt: f32) {
        for c in &mut self.contributors {
            c.step(dt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::channel::{Channel, CombineOp};
    use crate::core::contributor::ChemicalPointSource;
    use approx::assert_relative_eq;
    use glam::Vec3;

    #[test]
    fn empty_sum_field_samples_zero() {
        let f = Field::new(CombineOp::Sum);
        assert_relative_eq!(f.sample(Vec3::ZERO), 0.0, epsilon = 1e-6);
    }

    #[test]
    fn empty_min_field_samples_positive_infinity() {
        let f = Field::new(CombineOp::Min);
        let v = f.sample(Vec3::ZERO);
        assert!(v.is_infinite() && v > 0.0);
    }

    #[test]
    fn sum_field_adds_two_point_sources() {
        let mut f = Field::new(CombineOp::Sum);
        f.add_contributor(Box::new(ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.0)));
        f.add_contributor(Box::new(ChemicalPointSource::new(Vec3::new(2.0, 0.0, 0.0), 1.0, 1.0, 0.0, 0.0)));
        let v = f.sample(Vec3::new(1.0, 0.0, 0.0));
        assert_relative_eq!(v, 2.0 * (-0.5_f32).exp(), epsilon = 1e-6);
    }

    #[test]
    fn field_step_advances_all_contributors() {
        let mut f = Field::new(CombineOp::Sum);
        f.add_contributor(Box::new(ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.5)));
        f.step(2.0);
        assert_relative_eq!(f.sample(Vec3::ZERO), (-1.0_f32).exp(), epsilon = 1e-6);
    }

    #[test]
    fn channel_field_factory_uses_correct_combine_op() {
        let f = Field::for_channel(Channel::ChemA);
        assert_eq!(f.combine_op(), CombineOp::Sum);
        let g = Field::for_channel(Channel::GeometryDistance);
        assert_eq!(g.combine_op(), CombineOp::Min);
    }
}
