//! First Zach-like puzzle: single-path attenuation repair.
//! Spec: docs/superpowers/specs/2026-05-28-bevy-subsystem-first-puzzle-attenuation-repair-design.md
//!
//! Specimen — Repair: the fading signal.
//! A severed neurite must be regrown. The graded signal decays electrotonically
//! along its length: V(x) = V0 · e^(−x/λ). Route it too far and it arrives too
//! faint to move the animal. The length constant λ was first measured in a living
//! nerve fibre by Hodgkin & Rushton (1946), "The electrical constants of a
//! crustacean nerve fibre". — passive cable theory.
//!
//! Honesty note: this inscription names the physics the puzzle embodies (passive
//! cable attenuation along λ), NOT a claim about any neuron type. The motor is a
//! graded (analog-clamp) node; the "advance" threshold is a behavioral reading
//! imposed when interpreting the motor channel, not a property inside the neuron.
//! McCulloch–Pitts threshold logic belongs to the (deferred) logic-gate puzzle,
//! not here; Hodgkin–Huxley 1952 (active spikes) is a different regime — our
//! signal is non-spiking.

use crate::core::coord::CellCoord;
use crate::core::grid::Grid;
use crate::core::kind::NeuronKind;
use crate::eval::puzzle::{Cmp, Expected, ParTarget, Puzzle};
use crate::routing::{EdgeId, EdgeOps, PathTree, Routes};

/// Advance-motor channel: the "ant moves forward" output (behavioral framing).
pub const SENSOR: CellCoord = CellCoord { layer: 0, x: 10, y: 0 };
pub const MOTOR: CellCoord = CellCoord { layer: 0, x: 10, y: 24 };

/// Build the DAMAGED scenario: sensor, advance-motor, and an inert-neuron wall
/// blocking the straight corridor. The original axon is absent — the player
/// repairs it. (v1 obstacle representation: inert InterExc neurons. Their
/// metabolism is included in the absolute reported cost — a v1-representation
/// artifact; the par comparison is unaffected because the wall is identical in
/// every attempt. A proper Blocked cell type is the upgrade path.)
pub fn damaged() -> (Grid, Routes, Puzzle) {
    let mut grid = Grid::default();
    let mut routes = Routes::new();
    {
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(SENSOR, NeuronKind::SensorOn).unwrap();
        ops.place_neuron(MOTOR, NeuronKind::Motor).unwrap();
        for x in 7..=13 {
            ops.place_neuron(CellCoord::new(0, x, 12), NeuronKind::InterExc)
                .unwrap();
        }
    }

    // One positive case: 5 silent ticks then 25 ticks of full sensor drive.
    // The motor is instantaneous (delay 0), so it reaches `attenuation` at the
    // first pulse tick; EXISTS-satisfied ThresholdByTick::Ge passes iff atten >= 0.5.
    let mut input_timeline: Vec<Vec<f32>> = Vec::with_capacity(30);
    for _ in 0..5 {
        input_timeline.push(vec![0.0]);
    }
    for _ in 5..30 {
        input_timeline.push(vec![1.0]);
    }

    let puzzle = Puzzle {
        sensors: vec![SENSOR],
        motors: vec![MOTOR],
        input_timeline,
        expected: Expected::ThresholdByTick {
            motor_idx: 0,
            by_tick: 29,
            value: 0.5,
            op: Cmp::Ge,
        },
        // par set to give the d=1 reference route margin while punishing the
        // d-thickening escape (a d>=2 long route blows membrane/volume/power).
        // A calibration test (Task 3) prints exact reference figures.
        par: ParTarget {
            total_volume_um3: 800.0,
            total_membrane_um2: 1350.0,
            total_power_pj_s: 2500.0,
        },
    };

    (grid, routes, puzzle)
}

/// The intended winning route: ≈32 cells, routes around the wall's right end
/// (gap at x=14), staying under the 41-cell budget. Proves solvability and
/// defines par. Authored at d=1, weight=1.0 (a fixed excitatory edge).
pub fn reference_solution(grid: &mut Grid, routes: &mut Routes) -> EdgeId {
    let tree = PathTree::from_path(reference_path()).unwrap();
    let mut ops = EdgeOps::new(grid, routes);
    ops.place_edge(tree, 1.0, 1.0, false, None).unwrap()
}

#[cfg(test)]
fn too_long_path() -> Vec<CellCoord> {
    let mut p = Vec::new();
    for y in 0..=11 {
        p.push(CellCoord::new(0, 10, y));
    }
    for x in 11..=20 {
        p.push(CellCoord::new(0, x, 11)); // wrap far past the wall's end
    }
    for y in 12..=13 {
        p.push(CellCoord::new(0, 20, y));
    }
    for x in (10..=19).rev() {
        p.push(CellCoord::new(0, x, 13));
    }
    for y in 14..=24 {
        p.push(CellCoord::new(0, 10, y));
    }
    p
}

fn reference_path() -> Vec<CellCoord> {
    let mut p = Vec::new();
    for y in 0..=11 {
        p.push(CellCoord::new(0, 10, y)); // up the near column to just below the wall
    }
    for x in 11..=14 {
        p.push(CellCoord::new(0, x, 11)); // sideways to clear the wall's right end
    }
    for y in 12..=13 {
        p.push(CellCoord::new(0, 14, y)); // through the gap (x=14 is open)
    }
    for x in (10..=13).rev() {
        p.push(CellCoord::new(0, x, 13)); // back to the motor column
    }
    for y in 14..=24 {
        p.push(CellCoord::new(0, 10, y)); // up to the motor
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::kind::CellContents;

    #[test]
    fn damaged_builds_body_and_wall_without_repair_edge() {
        let (grid, routes, puzzle) = damaged();
        assert_eq!(grid.get(SENSOR), CellContents::Neuron(NeuronKind::SensorOn));
        assert_eq!(grid.get(MOTOR), CellContents::Neuron(NeuronKind::Motor));
        assert_eq!(
            grid.get(CellCoord::new(0, 10, 12)),
            CellContents::Neuron(NeuronKind::InterExc)
        );
        assert_eq!(routes.edges().count(), 0);
        assert_eq!(puzzle.sensors, vec![SENSOR]);
        assert_eq!(puzzle.motors, vec![MOTOR]);
        assert_eq!(puzzle.input_timeline.len(), 30);
    }

    #[test]
    fn reference_route_passes_and_meets_par() {
        use crate::eval::puzzle::run_puzzle;
        let (mut grid, mut routes, puzzle) = damaged();
        let _eid = reference_solution(&mut grid, &mut routes);
        let result = run_puzzle(&puzzle, &grid, &routes);
        assert!(
            result.passed,
            "reference should pass; fail_reason={:?}",
            result.fail_reason
        );
        assert!(result.par_pass.volume_pass, "volume {} > par", result.static_cost.total_volume_um3);
        assert!(result.par_pass.membrane_pass, "membrane {} > par", result.static_cost.total_membrane_um2);
        assert!(result.par_pass.power_pass, "power over par");
    }

    #[test]
    fn too_long_route_fails_correctness() {
        use crate::eval::puzzle::run_puzzle;
        let (mut grid, mut routes, puzzle) = damaged();
        // Wrap far around (x=20) -> ~44 cells -> atten ~0.48 < 0.5.
        let tree = PathTree::from_path(too_long_path()).unwrap();
        {
            let mut ops = EdgeOps::new(&mut grid, &mut routes);
            ops.place_edge(tree, 1.0, 1.0, false, None).unwrap();
        }
        let result = run_puzzle(&puzzle, &grid, &routes);
        assert!(
            !result.passed,
            "over-long route should fail correctness (signal too attenuated)"
        );
    }

    #[test]
    #[ignore = "calibration: prints reference cost to tune ParTarget"]
    fn print_reference_cost() {
        use crate::eval::puzzle::run_puzzle;
        let (mut grid, mut routes, puzzle) = damaged();
        reference_solution(&mut grid, &mut routes);
        let r = run_puzzle(&puzzle, &grid, &routes);
        println!(
            "REFERENCE COST: volume_um3={} membrane_um2={} static_pj_s={} activity_pj={} total_power={}",
            r.static_cost.total_volume_um3,
            r.static_cost.total_membrane_um2,
            r.static_cost.total_static_pj_s,
            r.activity_pj,
            r.static_cost.total_static_pj_s + r.activity_pj,
        );
    }
}
