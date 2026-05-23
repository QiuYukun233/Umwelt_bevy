use crate::core::channel::CombineOp;
use glam::Vec3;

pub trait Contributor: Send + Sync {
    fn sample(&self, pos: Vec3) -> f32;
    fn step(&mut self, dt: f32);
    fn combine_op(&self) -> CombineOp;
}

pub struct ChemicalPointSource {
    pub position: Vec3,
    pub strength_0: f32,
    pub sigma_0: f32,
    pub diffusion_d: f32,
    pub volatility: f32,
    pub t_elapsed: f32,
}

impl ChemicalPointSource {
    pub fn new(
        position: Vec3,
        strength_0: f32,
        sigma_0: f32,
        diffusion_d: f32,
        volatility: f32,
    ) -> Self {
        Self {
            position,
            strength_0,
            sigma_0,
            diffusion_d,
            volatility,
            t_elapsed: 0.0,
        }
    }

    fn current_amplitude(&self) -> f32 {
        self.strength_0 * (-self.volatility * self.t_elapsed).exp()
    }

    fn current_sigma_sq(&self) -> f32 {
        self.sigma_0 * self.sigma_0 + 2.0 * self.diffusion_d * self.t_elapsed
    }
}

impl Contributor for ChemicalPointSource {
    fn sample(&self, pos: Vec3) -> f32 {
        let r_sq = (pos - self.position).length_squared();
        let sigma_sq = self.current_sigma_sq();
        self.current_amplitude() * (-r_sq / (2.0 * sigma_sq)).exp()
    }

    fn step(&mut self, dt: f32) {
        self.t_elapsed += dt;
    }

    fn combine_op(&self) -> CombineOp {
        CombineOp::Sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use glam::Vec3;
    use crate::core::channel::CombineOp;

    #[test]
    fn point_source_sample_at_center_returns_strength() {
        let src = ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.0);
        assert_relative_eq!(src.sample(Vec3::ZERO), 1.0, epsilon = 1e-6);
    }

    #[test]
    fn point_source_sample_decays_with_distance() {
        let src = ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.0);
        let v = src.sample(Vec3::new(1.0, 0.0, 0.0));
        assert_relative_eq!(v, (-0.5_f32).exp(), epsilon = 1e-6);
    }

    #[test]
    fn point_source_amplitude_decays_with_time() {
        let mut src = ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.5);
        src.step(2.0);
        assert_relative_eq!(src.sample(Vec3::ZERO), (-1.0_f32).exp(), epsilon = 1e-6);
    }

    #[test]
    fn point_source_sigma_grows_with_diffusion() {
        let mut src = ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.5, 0.0);
        src.step(1.5);
        let r = 1.0_f32;
        let expected = (-(r * r) / (2.0 * 2.5_f32)).exp();
        assert_relative_eq!(src.sample(Vec3::new(r, 0.0, 0.0)), expected, epsilon = 1e-6);
    }

    #[test]
    fn point_source_combine_op_is_sum() {
        let src = ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.0);
        assert_eq!(src.combine_op(), CombineOp::Sum);
    }
}
