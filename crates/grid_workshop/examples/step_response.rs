//! C-3 v0.3 demo: run a single Puzzle through the eval harness and print
//! the PuzzleResult via info!log.
//!
//! Spec: docs/superpowers/specs/2026-05-27-bevy-subsystem-c3v3-eval-layer-design.md §6.

use bevy::app::{AppExit, ScheduleRunnerPlugin};
use bevy::log::LogPlugin;
use bevy::prelude::*;
use grid_workshop::{
    eval::{run_puzzle, Cmp, Expected, ParTarget, Puzzle},
    CellCoord, EdgeOps, GridPlugin, GridRes, NeuronKind, PathTree, RoutesPlugin, RoutesRes,
};

fn main() {
    App::new()
        .add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_once()))
        .add_plugins(LogPlugin::default())
        .add_plugins((GridPlugin, RoutesPlugin))
        .add_systems(Startup, build_scene)
        .add_systems(Update, (run_demo, exit_after).chain())
        .run();
}

fn build_scene(mut grid: ResMut<GridRes>, mut routes: ResMut<RoutesRes>) {
    let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
    ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
        .unwrap();
    ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::InterExc)
        .unwrap();
    ops.place_neuron(CellCoord::new(0, 4, 0), NeuronKind::Motor)
        .unwrap();
    let t1 = PathTree::from_path(vec![
        CellCoord::new(0, 0, 0),
        CellCoord::new(0, 1, 0),
        CellCoord::new(0, 2, 0),
    ])
    .unwrap();
    ops.place_edge(t1, 1.0, 1.0, false, None).unwrap();
    let t2 = PathTree::from_path(vec![
        CellCoord::new(0, 2, 0),
        CellCoord::new(0, 3, 0),
        CellCoord::new(0, 4, 0),
    ])
    .unwrap();
    ops.place_edge(t2, 1.0, 1.0, false, None).unwrap();
}

fn run_demo(grid: Res<GridRes>, routes: Res<RoutesRes>) {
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
            value: 0.2,
            op: Cmp::Ge,
        },
        par: ParTarget {
            total_volume_um3: 1e6,
            total_membrane_um2: 1e6,
            total_power_pj_s: 1e9,
        },
    };
    let result = run_puzzle(&puzzle, &grid.0, &routes.0);

    info!("--- C-3 v0.3 step-response demo ---");
    info!("passed              : {}", result.passed);
    info!("fail_reason         : {:?}", result.fail_reason);
    info!("static volume um3   : {:.3}", result.static_cost.total_volume_um3);
    info!("static membrane um2 : {:.3}", result.static_cost.total_membrane_um2);
    info!("static power pj_s   : {:.3}", result.static_cost.total_static_pj_s);
    info!("activity pj         : {:.3}", result.activity_pj);
    info!(
        "motor[final tick]   : {:.4}",
        result.motor_trace.last().map(|r| r[0]).unwrap_or(0.0)
    );
    info!(
        "par volume_pass={} membrane_pass={} power_pass={}",
        result.par_pass.volume_pass, result.par_pass.membrane_pass, result.par_pass.power_pass
    );
}

fn exit_after(mut exit: EventWriter<AppExit>) {
    exit.send(AppExit::Success);
}
