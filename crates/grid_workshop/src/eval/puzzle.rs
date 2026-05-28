//! Puzzle harness. Spec §6.
//!
//! `run_puzzle(puzzle, grid, routes)` compiles a fresh EvalTopology
//! (no cache, spec §7 Q5 LOCKED), drives it with `puzzle.input_timeline`,
//! reads motors at the coords listed in `puzzle.motors`, accumulates
//! activity cost over the run, and reports pass/fail + cost vs par.
//!
//! Spec §7 Q3 LOCKED: channel binding lives here, not on neurons.
//! `puzzle.sensors[i]` is the CellCoord that receives input column i;
//! `puzzle.motors[j]` is the CellCoord whose output column j is read.

use crate::constants::eval as econst;
use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::eval::{step::EvalState, step_eval, EvalTopology};
use crate::routing::cost::OrganStatic;
use crate::routing::Routes;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Puzzle {
    pub sensors: Vec<CellCoord>,
    pub motors: Vec<CellCoord>,
    /// `[tick][sensor_idx]` → value ∈ [0, 1]. tick_count = `input_timeline.len()`.
    pub input_timeline: Vec<Vec<f32>>,
    pub expected: Expected,
    pub par: ParTarget,
}

/// Comparison operator for `Expected::ThresholdByTick`. `Ge` and `Le`
/// share the same EXISTS-satisfied semantics: result is `passed` iff
/// `motor[t] op value` holds at any t ∈ [0, by_tick].
///
/// **TODO**: for inhibition / "stays-below" puzzles, this needs a separate
/// `StaysBelowThrough` variant with universal quantification, since `Le`
/// currently trivially passes at t=0 (motor starts at rest). Defer until
/// such a puzzle is actually authored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Ge,
    Le,
}

#[derive(Debug, Clone)]
pub enum Expected {
    /// Each motor's trace must match per-tick within `tol`.
    OutputTrace {
        motor_traces: Vec<Vec<f32>>,
        tol: f32,
    },
    /// By tick `by_tick`, motor `motor_idx`'s output must satisfy `value op`.
    ThresholdByTick {
        motor_idx: usize,
        by_tick: usize,
        value: f32,
        op: Cmp,
    },
}

#[derive(Debug, Clone)]
pub struct ParTarget {
    pub total_volume_um3: f32,
    pub total_membrane_um2: f32,
    pub total_power_pj_s: f32, // static + activity
}

#[derive(Debug, Clone)]
pub struct ParStatus {
    pub volume_pass: bool,
    pub membrane_pass: bool,
    pub power_pass: bool,
}

#[derive(Debug, Clone)]
pub struct PuzzleResult {
    /// Correctness pass/fail per `puzzle.expected`. **Independent of par**:
    /// par status is reported separately via `par_pass`. A puzzle can be
    /// `passed: true` while exceeding par on any/all three cost axes —
    /// that's still a "you solved it but used too much" outcome.
    pub passed: bool,
    pub fail_reason: Option<String>,
    pub static_cost: OrganStatic,
    pub activity_pj: f32,
    pub par_pass: ParStatus,
    pub motor_trace: Vec<Vec<f32>>,
}

/// Run a puzzle to completion. Pure-function flavour: no Bevy Resources,
/// no side effects on `grid` / `routes`.
pub fn run_puzzle(puzzle: &Puzzle, grid: &Grid, routes: &Routes) -> PuzzleResult {
    let topo = EvalTopology::compile(grid, routes);

    let coord_to_idx: HashMap<CellCoord, usize> = topo
        .node_coord
        .iter()
        .enumerate()
        .map(|(i, c)| (*c, i))
        .collect();

    let sensor_topo_indices: Vec<usize> = puzzle
        .sensors
        .iter()
        .map(|c| {
            *coord_to_idx
                .get(c)
                .unwrap_or_else(|| panic!("puzzle sensor coord {c:?} not in grid"))
        })
        .collect();
    let motor_topo_indices: Vec<usize> = puzzle
        .motors
        .iter()
        .map(|c| {
            *coord_to_idx
                .get(c)
                .unwrap_or_else(|| panic!("puzzle motor coord {c:?} not in grid"))
        })
        .collect();

    // Validate: every sensor coord is actually a SensorOn neuron (its
    // topology index must be < sensor_count, because the compile pass
    // lays sensors first).
    for (i, &idx) in sensor_topo_indices.iter().enumerate() {
        assert!(
            idx < topo.sensor_count,
            "puzzle.sensors[{i}] = {:?} is not a SensorOn neuron",
            puzzle.sensors[i]
        );
    }

    let mut s = EvalState::new(&topo);
    let mut motor_trace: Vec<Vec<f32>> = Vec::with_capacity(puzzle.input_timeline.len());
    let mut activity_pj: f32 = 0.0;
    // PROVISIONAL activity coefficient — see spec §3 + constants/biology.rs
    let activity_coef = crate::constants::biology::P_ACTIVITY_COEF_PER_NEURON_PJ_S;

    for inputs_t in &puzzle.input_timeline {
        // Build the topology-ordered input vector.
        let mut inputs = vec![0.0f32; topo.sensor_count];
        for (i, &topo_sensor) in sensor_topo_indices.iter().enumerate() {
            inputs[topo_sensor] = inputs_t.get(i).copied().unwrap_or(0.0);
        }
        step_eval(&topo, &mut s, &inputs);
        let row: Vec<f32> = motor_topo_indices.iter().map(|&i| s.output[i]).collect();
        motor_trace.push(row);

        // Activity power: sum over NON-SENSOR neurons only. Sensors are
        // exogenously clamped to input values, not driven by circuit firing —
        // counting them would inflate activity_pj by the integrated input
        // timeline regardless of circuit design.
        let mut tick_sum = 0.0_f32;
        for &out in s.output.iter().skip(topo.sensor_count) {
            tick_sum += out;
        }
        activity_pj += tick_sum * activity_coef * econst::EVAL_DT_SECONDS;
    }

    let static_cost = routes.organ_static(grid);
    let total_power = static_cost.total_static_pj_s + activity_pj;

    let par_pass = ParStatus {
        volume_pass: static_cost.total_volume_um3 <= puzzle.par.total_volume_um3,
        membrane_pass: static_cost.total_membrane_um2 <= puzzle.par.total_membrane_um2,
        power_pass: total_power <= puzzle.par.total_power_pj_s,
    };

    let (correctness_pass, fail_reason) = check_expected(&puzzle.expected, &motor_trace);

    PuzzleResult {
        passed: correctness_pass,
        fail_reason,
        static_cost,
        activity_pj,
        par_pass,
        motor_trace,
    }
}

fn check_expected(expected: &Expected, trace: &[Vec<f32>]) -> (bool, Option<String>) {
    match expected {
        Expected::OutputTrace { motor_traces, tol } => {
            if motor_traces.len() != trace.len() {
                return (
                    false,
                    Some(format!(
                        "OutputTrace: tick count {} ≠ expected {}",
                        trace.len(),
                        motor_traces.len()
                    )),
                );
            }
            for (t, (e_row, a_row)) in motor_traces.iter().zip(trace.iter()).enumerate() {
                if e_row.len() != a_row.len() {
                    return (
                        false,
                        Some(format!("OutputTrace: tick {t} motor count mismatch")),
                    );
                }
                for (m, (&e, &a)) in e_row.iter().zip(a_row.iter()).enumerate() {
                    if (e - a).abs() > *tol {
                        return (
                            false,
                            Some(format!(
                                "OutputTrace: tick {t} motor {m}: {e:.6} ≠ {a:.6} (tol {tol})"
                            )),
                        );
                    }
                }
            }
            (true, None)
        }
        Expected::ThresholdByTick {
            motor_idx,
            by_tick,
            value,
            op,
        } => {
            let limit = (*by_tick).min(trace.len().saturating_sub(1));
            for (t, row) in trace.iter().enumerate().take(limit + 1) {
                if row.len() <= *motor_idx {
                    return (false, Some(format!("ThresholdByTick: motor {motor_idx} out of bounds at tick {t}")));
                }
                let a = row[*motor_idx];
                let satisfied = match op {
                    Cmp::Ge => a >= *value,
                    Cmp::Le => a <= *value,
                };
                if satisfied {
                    return (true, None);
                }
            }
            (
                false,
                Some(format!(
                    "ThresholdByTick: motor {motor_idx} never reached {value} (op {op:?}) by tick {by_tick}"
                )),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::kind::NeuronKind;
    use crate::routing::{EdgeOps, PathTree};

    fn step_response_setup() -> (Grid, Routes, Puzzle) {
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
                .unwrap();
            ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::InterExc)
                .unwrap();
            ops.place_neuron(CellCoord::new(0, 4, 0), NeuronKind::Motor)
                .unwrap();
            let tree1 = PathTree::from_path(vec![
                CellCoord::new(0, 0, 0),
                CellCoord::new(0, 1, 0),
                CellCoord::new(0, 2, 0),
            ])
            .unwrap();
            ops.place_edge(tree1, 1.0, 1.0, false, None).unwrap();
            let tree2 = PathTree::from_path(vec![
                CellCoord::new(0, 2, 0),
                CellCoord::new(0, 3, 0),
                CellCoord::new(0, 4, 0),
            ])
            .unwrap();
            ops.place_edge(tree2, 1.0, 1.0, false, None).unwrap();
        }

        let mut input_timeline: Vec<Vec<f32>> = Vec::with_capacity(120);
        for _ in 0..60 {
            input_timeline.push(vec![0.0]);
        }
        for _ in 60..120 {
            input_timeline.push(vec![1.0]);
        }

        let puzzle = Puzzle {
            sensors: vec![CellCoord::new(0, 0, 0)],
            motors: vec![CellCoord::new(0, 4, 0)],
            input_timeline,
            expected: Expected::ThresholdByTick {
                motor_idx: 0,
                by_tick: 119,
                // Chain is sensor → inter_exc → motor — two leaky-integrator stages.
                // With tau=3, dt=1/60, after 60 ticks (≈1s ≈ 0.33·tau) of step drive
                // the motor reaches ~0.255 (measured), well below the single-stage
                // 1-e^(-1/3)≈0.28. Threshold 0.2 leaves margin above noise / below
                // measured value so the test catches both "stuck at zero" and
                // pathological slowdowns. Adjusted from plan's 0.3 because the
                // two-stage cascade rises slower than the plan's single-stage estimate.
                value: 0.2,
                op: Cmp::Ge,
            },
            par: ParTarget {
                total_volume_um3: 1e6,
                total_membrane_um2: 1e6,
                total_power_pj_s: 1e9,
            },
        };
        (grid, routes, puzzle)
    }

    #[test]
    fn step_response_passes_with_loose_par() {
        let (grid, routes, puzzle) = step_response_setup();
        let result = run_puzzle(&puzzle, &grid, &routes);
        assert!(
            result.passed,
            "expected pass; fail_reason={:?}",
            result.fail_reason
        );
        assert!(result.par_pass.volume_pass);
        assert!(result.par_pass.membrane_pass);
        assert!(result.par_pass.power_pass);
        assert!(result.activity_pj >= 0.0);
        assert_eq!(result.motor_trace.len(), 120);
    }

    #[test]
    fn step_response_fails_par_with_tight_volume() {
        let (grid, routes, mut puzzle) = step_response_setup();
        puzzle.par.total_volume_um3 = 0.001; // impossible
        let result = run_puzzle(&puzzle, &grid, &routes);
        // Correctness can still pass; par doesn't gate `passed`.
        assert!(!result.par_pass.volume_pass);
    }
}
