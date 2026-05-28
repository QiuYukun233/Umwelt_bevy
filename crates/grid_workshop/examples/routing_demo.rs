use bevy::prelude::*;
use grid_workshop::{
    CellCoord, EdgeId, EdgeOps, GridPlugin, GridRes, NeuronKind, PathEndpoint,
    PathTree, RoutesPlugin, RoutesRenderPlugin, RoutesRes,
};
use grid_workshop::render::GridRenderPlugin;

#[derive(Resource, Default)]
struct DemoEdges {
    forked: Option<EdgeId>,
    plastic: Option<EdgeId>,
}

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins((GridPlugin, GridRenderPlugin, RoutesPlugin, RoutesRenderPlugin))
        .init_resource::<DemoEdges>()
        .add_systems(Startup, (build_scene, spawn_camera_and_light))
        .add_systems(Update, (key_remove_source, key_remove_leaf, key_replace_modulator))
        .run();
}

fn build_scene(
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut demo: ResMut<DemoEdges>,
) {
    let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);

    // Layer 0 scene:
    //   S(0,0,0) --(1,0)--(2,0)--(3,0)-- M(4,0)
    //                       \--(2,1)--(2,2) M'
    //   S2(-2,0) --(-2,1)-- M2(-2,2)         (plastic, bound to Mod at (6,2))
    //   Mod(6,2)
    ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn).unwrap();
    ops.place_neuron(CellCoord::new(0, 4, 0), NeuronKind::Motor).unwrap();
    ops.place_neuron(CellCoord::new(0, 2, 2), NeuronKind::Motor).unwrap();
    ops.place_neuron(CellCoord::new(0, 6, 2), NeuronKind::Modulator).unwrap();
    ops.place_neuron(CellCoord::new(0, -2, 0), NeuronKind::SensorOn).unwrap();
    ops.place_neuron(CellCoord::new(0, -2, 2), NeuronKind::Motor).unwrap();

    let mut t1 = PathTree::from_path(vec![
        CellCoord::new(0, 0, 0),
        CellCoord::new(0, 1, 0),
        CellCoord::new(0, 2, 0),
        CellCoord::new(0, 3, 0),
        CellCoord::new(0, 4, 0),
    ])
    .unwrap();
    t1.graft_branch(2, vec![CellCoord::new(0, 2, 1), CellCoord::new(0, 2, 2)]).unwrap();
    demo.forked = Some(ops.place_edge(t1, 1.0, 1.0, false, None).unwrap());

    let t2 = PathTree::from_path(vec![
        CellCoord::new(0, -2, 0),
        CellCoord::new(0, -2, 1),
        CellCoord::new(0, -2, 2),
    ])
    .unwrap();
    demo.plastic = Some(
        ops.place_edge(t2, 1.0, 1.0, true, Some(PathEndpoint(CellCoord::new(0, 6, 2))))
            .unwrap(),
    );
}

fn key_remove_source(
    keys: Res<ButtonInput<KeyCode>>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
) {
    if keys.just_pressed(KeyCode::KeyR) {
        let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
        match ops.remove_neuron(CellCoord::new(0, 0, 0)) {
            Ok(impact) => info!("[R] remove source S — impact: {:?}", impact),
            Err(e) => info!("[R] remove source S — error: {:?}", e),
        }
    }
}

fn key_remove_leaf(
    keys: Res<ButtonInput<KeyCode>>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
) {
    if keys.just_pressed(KeyCode::KeyL) {
        let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
        match ops.remove_neuron(CellCoord::new(0, 2, 2)) {
            Ok(impact) => info!("[L] remove leaf M' — impact: {:?}", impact),
            Err(e) => info!("[L] remove leaf M' — error: {:?}", e),
        }
    }
}

fn key_replace_modulator(
    keys: Res<ButtonInput<KeyCode>>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
) {
    if keys.just_pressed(KeyCode::KeyK) {
        let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
        match ops.replace_kind(CellCoord::new(0, 6, 2), NeuronKind::InterExc) {
            Ok(impact) => info!("[K] replace Modulator -> InterExc — impact: {:?}", impact),
            Err(e) => info!("[K] replace — error: {:?}", e),
        }
    }
}

fn spawn_camera_and_light(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(8.0, 8.0, 8.0).looking_at(Vec3::new(1.5, 0.0, 1.0), Vec3::Y),
    ));
    commands.spawn((
        PointLight { intensity: 8000.0, shadows_enabled: false, ..default() },
        Transform::from_xyz(5.0, 10.0, 5.0),
    ));
    commands.spawn((
        DirectionalLight { illuminance: 6000.0, shadows_enabled: false, ..default() },
        Transform::from_xyz(0.0, 10.0, 0.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}
