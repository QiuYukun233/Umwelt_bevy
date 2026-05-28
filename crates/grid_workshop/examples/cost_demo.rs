//! C-3 调试读出:把 OrganStatic 的七个数 info!log 出来。
//! 不画、不开窗,纯 cargo run --example 启一次后退出。
//!
//! Spec §6:这是 C-2 那个 gizmo 占位的对位物 —— 开发期"看一眼数字"的入口。

use bevy::app::{AppExit, ScheduleRunnerPlugin};
use bevy::log::LogPlugin;
use bevy::prelude::*;
use grid_workshop::{
    CellCoord, EdgeOps, GridPlugin, GridRes, NeuronKind, PathTree, RoutesPlugin, RoutesRes,
};

fn main() {
    App::new()
        .add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_once()))
        .add_plugins(LogPlugin::default())
        .add_plugins((GridPlugin, RoutesPlugin))
        .add_systems(Startup, build_scene)
        .add_systems(Update, (print_organ_static, exit_after_print).chain())
        .run();
}

fn build_scene(mut grid: ResMut<GridRes>, mut routes: ResMut<RoutesRes>) {
    let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
    ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn).unwrap();
    ops.place_neuron(CellCoord::new(0, 4, 0), NeuronKind::Motor).unwrap();
    ops.place_neuron(CellCoord::new(0, 2, 2), NeuronKind::Motor).unwrap();
    let mut tree = PathTree::from_path(vec![
        CellCoord::new(0, 0, 0),
        CellCoord::new(0, 1, 0),
        CellCoord::new(0, 2, 0),
        CellCoord::new(0, 3, 0),
        CellCoord::new(0, 4, 0),
    ])
    .unwrap();
    tree.graft_branch(2, vec![CellCoord::new(0, 2, 1), CellCoord::new(0, 2, 2)])
        .unwrap();
    ops.place_edge(tree, 1.0, 1.0, false, None).unwrap();
}

fn print_organ_static(grid: Res<GridRes>, routes: Res<RoutesRes>) {
    let s = routes.0.organ_static(&grid.0);
    info!("--- OrganStatic (3 neurons + 1 forked edge, d=1.0μm) ---");
    info!("neuron_count          : {}", s.neuron_count);
    info!("total_volume_um3      : {:.3}", s.total_volume_um3);
    info!("total_membrane_um2    : {:.3}", s.total_membrane_um2);
    info!("total_static_pj_s     : {:.3}", s.total_static_pj_s);
    info!("layered_volume_um3    : {:.3}", s.layered_volume_um3);
    info!("max_path_delay_ms     : {:.3}", s.max_path_delay_ms);
    info!("per_layer_hull_um2    :");
    for (layer, area) in &s.per_layer_hull_um2 {
        info!("  layer {} : {:.3} um²", layer, area);
    }
}

fn exit_after_print(mut exit: EventWriter<AppExit>) {
    exit.send(AppExit::Success);
}
