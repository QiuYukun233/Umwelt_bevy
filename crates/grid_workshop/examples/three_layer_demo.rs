use bevy::prelude::*;
use grid_workshop::{CellCoord, EdgeOps, GridPlugin, GridRes, NeuronKind, Routes};
use grid_workshop::render::GridRenderPlugin;

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins((GridPlugin, GridRenderPlugin))
        .add_systems(Startup, (populate_grid, spawn_camera_and_light))
        .run();
}

fn populate_grid(mut grid: ResMut<GridRes>) {
    let mut routes = Routes::new();
    let mut ops = EdgeOps::new(&mut grid.0, &mut routes);
    ops.place_neuron(CellCoord::new(0, -2, 0), NeuronKind::SensorOn).unwrap();
    ops.place_neuron(CellCoord::new(0,  2, 0), NeuronKind::SensorOn).unwrap();
    ops.place_neuron(CellCoord::new(0,  0, 1), NeuronKind::InterExc).unwrap();
    ops.place_neuron(CellCoord::new(1, -1, 2), NeuronKind::InterInh).unwrap();
    ops.place_neuron(CellCoord::new(1,  1, 2), NeuronKind::Modulator).unwrap();
    ops.place_neuron(CellCoord::new(2,  0, 2), NeuronKind::Motor).unwrap();
    let _ = routes; // demo doesn't display edges — that's routing_demo's job (Task 10)
}

fn spawn_camera_and_light(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(7.0, 7.0, 7.0).looking_at(Vec3::new(0.0, 2.0, 1.0), Vec3::Y),
    ));
    commands.spawn((
        PointLight {
            intensity: 8000.0,
            shadows_enabled: false,
            ..default()
        },
        Transform::from_xyz(5.0, 10.0, 5.0),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 6000.0,
            shadows_enabled: false,
            ..default()
        },
        Transform::from_xyz(0.0, 10.0, 0.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}
