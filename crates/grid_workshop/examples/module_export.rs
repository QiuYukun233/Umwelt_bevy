//! C-4 调试出口:跑同款 3 神经元 + 1 forked edge 场景,把 to_module_json 的输出
//! println! 到 stdout。配合 spec §6 的人工跨语言验证(把 stdout 喂给 HTML
//! parseModuleText)。
//!
//! Spec: `docs/superpowers/specs/2026-05-27-bevy-subsystem-c4-html-json-export-design.md`.

use bevy::app::{AppExit, ScheduleRunnerPlugin};
use bevy::log::LogPlugin;
use bevy::prelude::*;
use grid_workshop::{
    to_module_json, CellCoord, EdgeOps, GridPlugin, GridRes, NeuronKind, PathTree, RoutesPlugin,
    RoutesRes,
};

fn main() {
    App::new()
        .add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_once()))
        .add_plugins(LogPlugin::default())
        .add_plugins((GridPlugin, RoutesPlugin))
        .add_systems(Startup, build_scene)
        .add_systems(Update, (emit_json, exit_after).chain())
        .run();
}

fn build_scene(mut grid: ResMut<GridRes>, mut routes: ResMut<RoutesRes>) {
    let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
    ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
        .unwrap();
    ops.place_neuron(CellCoord::new(0, 4, 0), NeuronKind::Motor)
        .unwrap();
    ops.place_neuron(CellCoord::new(0, 2, 2), NeuronKind::Motor)
        .unwrap();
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

fn emit_json(grid: Res<GridRes>, routes: Res<RoutesRes>) {
    // 用 println! 而非 info!:让 stdout 重定向到文件时只有 JSON 这一行,
    // 方便 spec §6 的 `cargo run --example module_export > c4.json` 流程。
    println!("{}", to_module_json(&grid.0, &routes.0));
}

fn exit_after(mut exit: EventWriter<AppExit>) {
    exit.send(AppExit::Success);
}
