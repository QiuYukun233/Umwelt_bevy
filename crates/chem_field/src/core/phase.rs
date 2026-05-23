#[derive(Debug, Clone, Copy)]
pub struct PhaseSpec {
    pub duration: f32,
    pub evolving: bool,
}

pub struct PhaseSchedule {
    phases: Vec<PhaseSpec>,
    index: usize,
    elapsed_in_phase: f32,
}

impl PhaseSchedule {
    pub fn new(phases: Vec<PhaseSpec>) -> Self {
        assert!(!phases.is_empty(), "PhaseSchedule needs at least one phase");
        Self { phases, index: 0, elapsed_in_phase: 0.0 }
    }

    pub fn current_index(&self) -> usize { self.index }
    pub fn elapsed_in_phase(&self) -> f32 { self.elapsed_in_phase }
    pub fn current_phase(&self) -> PhaseSpec { self.phases[self.index] }

    pub fn is_finished(&self) -> bool {
        self.index == self.phases.len() - 1
            && self.elapsed_in_phase >= self.phases[self.index].duration
    }

    pub fn advance(&mut self, dt: f32) {
        let mut remaining = dt;
        while remaining > 0.0 && self.index < self.phases.len() {
            let phase = self.phases[self.index];
            let left = phase.duration - self.elapsed_in_phase;
            if remaining < left {
                self.elapsed_in_phase += remaining;
                return;
            }
            remaining -= left;
            if self.index + 1 < self.phases.len() {
                self.index += 1;
                self.elapsed_in_phase = 0.0;
            } else {
                self.elapsed_in_phase = phase.duration;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_starts_at_first_phase() {
        let sched = PhaseSchedule::new(vec![
            PhaseSpec { duration: 1.0, evolving: false },
            PhaseSpec { duration: 2.0, evolving: true },
        ]);
        assert_eq!(sched.current_index(), 0);
        assert_eq!(sched.elapsed_in_phase(), 0.0);
    }

    #[test]
    fn schedule_advances_phase_when_duration_elapses() {
        let mut sched = PhaseSchedule::new(vec![
            PhaseSpec { duration: 1.0, evolving: false },
            PhaseSpec { duration: 2.0, evolving: true },
        ]);
        sched.advance(0.5);
        assert_eq!(sched.current_index(), 0);
        sched.advance(0.6);
        assert_eq!(sched.current_index(), 1);
        assert!((sched.elapsed_in_phase() - 0.1).abs() < 1e-6);
    }

    #[test]
    fn schedule_clamps_at_final_phase() {
        let mut sched = PhaseSchedule::new(vec![
            PhaseSpec { duration: 1.0, evolving: true },
        ]);
        sched.advance(5.0);
        assert_eq!(sched.current_index(), 0);
        assert!(sched.is_finished());
    }

    #[test]
    fn single_phase_mvp_works() {
        let sched = PhaseSchedule::new(vec![
            PhaseSpec { duration: f32::INFINITY, evolving: true },
        ]);
        assert_eq!(sched.current_phase().evolving, true);
    }
}
