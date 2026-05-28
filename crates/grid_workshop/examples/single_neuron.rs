//! Minimal functional neuron demo.
//!
//! A single `InterExc` neuron receives one clamped sensor input. The trace
//! shows graded leaky integration: it charges slowly while input is high and
//! discharges after input is removed. No world, no ant, no puzzle wrapper.

use bevy::app::{AppExit, ScheduleRunnerPlugin};
use bevy::prelude::*;
use grid_workshop::{
    eval::{step_eval, EvalState},
    CellCoord, EdgeOps, EvalTopology, GridPlugin, GridRes, NeuronKind, PathTree, RoutesPlugin,
    RoutesRes,
};

fn main() {
    App::new()
        .add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_once()))
        .add_plugins((GridPlugin, RoutesPlugin))
        .add_systems(Startup, build_neuron)
        .add_systems(Update, (run_demo, exit_after).chain())
        .run();
}

fn build_neuron(mut grid: ResMut<GridRes>, mut routes: ResMut<RoutesRes>) {
    let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
    ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
        .unwrap();
    ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::InterExc)
        .unwrap();

    let axon = PathTree::from_path(vec![
        CellCoord::new(0, 0, 0),
        CellCoord::new(0, 1, 0),
        CellCoord::new(0, 2, 0),
    ])
    .unwrap();
    ops.place_edge(axon, 1.0, 1.0, false, None).unwrap();
}

fn run_demo(grid: Res<GridRes>, routes: Res<RoutesRes>) {
    let topo = EvalTopology::compile(&grid.0, &routes.0);
    let inter_idx = topo
        .node_coord
        .iter()
        .position(|&c| c == CellCoord::new(0, 2, 0))
        .expect("interneuron exists");
    let mut state = EvalState::new(&topo);

    println!("--- single functional neuron ---");
    println!("tick,input,state,output");

    for tick in 0..240 {
        let input = if tick < 120 { 1.0 } else { 0.0 };
        step_eval(&topo, &mut state, &[input]);

        if tick % 30 == 0 || tick == 119 || tick == 120 || tick == 239 {
            println!(
                "{tick:03},{input:.1},{:.4},{:.4}",
                state.state[inter_idx], state.output[inter_idx]
            );
        }
    }
}

fn exit_after(mut exit: EventWriter<AppExit>) {
    exit.send(AppExit::Success);
}
