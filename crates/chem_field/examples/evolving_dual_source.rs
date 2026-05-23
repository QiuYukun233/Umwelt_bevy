use bevy::prelude::*;
use chem_field::{
    debug_viz::{DebugVizConfig, DebugVizPlugin},
    Channel, ChemFieldPlugin, ChemFieldSceneRes, ChemicalPointSource, PhaseSpec, SceneBuilder,
};

fn main() {
    let mut builder = SceneBuilder::new();
    builder.add_phase(PhaseSpec { duration: f32::INFINITY, evolving: true });
    builder.add_contributor(
        0,
        Channel::ChemA,
        Box::new(ChemicalPointSource::new(Vec3::new(-2.0, 0.0, 0.0), 1.0, 0.8, 0.3, 0.1)),
    );
    builder.add_contributor(
        0,
        Channel::ChemA,
        Box::new(ChemicalPointSource::new(Vec3::new(2.0, 0.0, 0.0), 1.0, 0.8, 0.3, 0.1)),
    );
    let scene = builder.build();

    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins((ChemFieldPlugin, DebugVizPlugin))
        .insert_resource(ChemFieldSceneRes(scene))
        .insert_resource(DebugVizConfig {
            channel: Channel::ChemA,
            bounds_min: Vec3::splat(-6.0),
            bounds_max: Vec3::splat(6.0),
            resolution: UVec3::splat(24),
            threshold: 0.05,
            max_value_for_color: 1.0,
        })
        .add_systems(Startup, spawn_camera)
        .run();
}

fn spawn_camera(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(10.0, 10.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}
