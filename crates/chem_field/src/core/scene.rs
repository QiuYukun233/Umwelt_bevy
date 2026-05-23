use crate::core::channel::Channel;
use crate::core::contributor::Contributor;
use crate::core::field::Field;
use crate::core::phase::{PhaseSchedule, PhaseSpec};
use glam::Vec3;
use std::collections::HashMap;

pub struct ChemFieldScene {
    schedule: PhaseSchedule,
    fields_per_phase: Vec<HashMap<Channel, Field>>,
}

impl ChemFieldScene {
    pub fn sample(&self, channel: Channel, pos: Vec3) -> f32 {
        let idx = self.schedule.current_index();
        self.fields_per_phase[idx]
            .get(&channel)
            .map(|f| f.sample(pos))
            .unwrap_or(0.0)
    }

    pub fn step(&mut self, dt: f32) {
        let phase = self.schedule.current_phase();
        if phase.evolving {
            let idx = self.schedule.current_index();
            if let Some(map) = self.fields_per_phase.get_mut(idx) {
                for field in map.values_mut() {
                    field.step(dt);
                }
            }
        }
        self.schedule.advance(dt);
    }

    pub fn schedule(&self) -> &PhaseSchedule { &self.schedule }
}

pub struct SceneBuilder {
    phases: Vec<PhaseSpec>,
    fields_per_phase: Vec<HashMap<Channel, Field>>,
}

impl SceneBuilder {
    pub fn new() -> Self {
        Self { phases: Vec::new(), fields_per_phase: Vec::new() }
    }

    pub fn add_phase(&mut self, spec: PhaseSpec) -> usize {
        self.phases.push(spec);
        self.fields_per_phase.push(HashMap::new());
        self.phases.len() - 1
    }

    pub fn add_contributor(&mut self, phase_idx: usize, channel: Channel, c: Box<dyn Contributor>) {
        let entry = self.fields_per_phase[phase_idx]
            .entry(channel)
            .or_insert_with(|| Field::for_channel(channel));
        entry.add_contributor(c);
    }

    pub fn build(self) -> ChemFieldScene {
        ChemFieldScene {
            schedule: PhaseSchedule::new(self.phases),
            fields_per_phase: self.fields_per_phase,
        }
    }
}

impl Default for SceneBuilder {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::channel::Channel;
    use crate::core::contributor::ChemicalPointSource;
    use crate::core::phase::PhaseSpec;
    use approx::assert_relative_eq;
    use glam::Vec3;

    fn make_single_phase_static_scene() -> ChemFieldScene {
        let mut builder = SceneBuilder::new();
        builder.add_phase(PhaseSpec { duration: f32::INFINITY, evolving: false });
        builder.add_contributor(0, Channel::ChemA,
            Box::new(ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.5)));
        builder.build()
    }

    #[test]
    fn scene_samples_active_channel() {
        let scene = make_single_phase_static_scene();
        assert_relative_eq!(scene.sample(Channel::ChemA, Vec3::ZERO), 1.0, epsilon = 1e-6);
        assert_relative_eq!(scene.sample(Channel::ChemB, Vec3::ZERO), 0.0, epsilon = 1e-6);
    }

    #[test]
    fn static_phase_does_not_evolve_contributors() {
        let mut scene = make_single_phase_static_scene();
        scene.step(10.0);
        assert_relative_eq!(scene.sample(Channel::ChemA, Vec3::ZERO), 1.0, epsilon = 1e-6);
    }

    #[test]
    fn evolving_phase_advances_contributors() {
        let mut builder = SceneBuilder::new();
        builder.add_phase(PhaseSpec { duration: f32::INFINITY, evolving: true });
        builder.add_contributor(0, Channel::ChemA,
            Box::new(ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.5)));
        let mut scene = builder.build();
        scene.step(2.0);
        assert_relative_eq!(scene.sample(Channel::ChemA, Vec3::ZERO), (-1.0_f32).exp(), epsilon = 1e-6);
    }

    #[test]
    fn scene_routes_to_current_phase_field() {
        let mut builder = SceneBuilder::new();
        builder.add_phase(PhaseSpec { duration: 1.0, evolving: false });
        builder.add_phase(PhaseSpec { duration: f32::INFINITY, evolving: false });
        builder.add_contributor(0, Channel::ChemA,
            Box::new(ChemicalPointSource::new(Vec3::ZERO, 1.0, 1.0, 0.0, 0.0)));
        builder.add_contributor(1, Channel::ChemA,
            Box::new(ChemicalPointSource::new(Vec3::ZERO, 2.0, 1.0, 0.0, 0.0)));
        let mut scene = builder.build();
        assert_relative_eq!(scene.sample(Channel::ChemA, Vec3::ZERO), 1.0, epsilon = 1e-6);
        scene.step(1.5);
        assert_relative_eq!(scene.sample(Channel::ChemA, Vec3::ZERO), 2.0, epsilon = 1e-6);
    }
}
