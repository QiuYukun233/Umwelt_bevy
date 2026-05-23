use bevy::prelude::*;
use grid_workshop::{
    CellContents, CellCoord, GridPlugin, GridRes, NeuronKind,
};
use grid_workshop::render::GridRenderPlugin;

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins((GridPlugin, GridRenderPlugin))
        .add_systems(Startup, (populate_grid, spawn_camera_and_light))
        .run();
}

fn populate_grid(mut grid: ResMut<GridRes>) {
    // Layer 0: a few sensors and inter-excitatory
    grid.0.place(CellCoord::new(0, -2, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
    grid.0.place(CellCoord::new(0,  2, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
    grid.0.place(CellCoord::new(0,  0, 1), CellContents::Neuron(NeuronKind::InterExc)).unwrap();

    // Layer 1: inhibitory + modulator, with via from below
    grid.0.place(CellCoord::new(1,  0, 1), CellContents::Via).unwrap();
    grid.0.place(CellCoord::new(1, -1, 2), CellContents::Neuron(NeuronKind::InterInh)).unwrap();
    grid.0.place(CellCoord::new(1,  1, 2), CellContents::Neuron(NeuronKind::Modulator)).unwrap();

    // Layer 2: motor output
    grid.0.place(CellCoord::new(2,  0, 2), CellContents::Neuron(NeuronKind::Motor)).unwrap();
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
