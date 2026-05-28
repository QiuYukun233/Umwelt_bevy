//! Rough dev viewer — NOT product UI. Gray-box, unpolished, on purpose.
//! Purpose: see the circuit AND watch its dynamics tick-by-tick (an oscillator
//! oscillating, a chain ramping), with simple playback + a three-axis cost readout.
//! Reuses GridRenderPlugin (neuron cubes) + RoutesRenderPlugin (edge gizmos);
//! adds: a Sim resource that steps the eval layer, activation-driven emissive on
//! neuron cubes, playback keys, and a cost/tick text overlay.
//!
//! Keys:  Space = play/pause   S = single step   R = reset state
//!
//! Eval state is read straight off public APIs (EvalTopology::compile, EvalState,
//! step_eval, all-neuron `output`); no eval-layer change was needed for this.

use bevy::prelude::*;
use grid_workshop::eval::{step_eval, EvalState, EvalTopology};
use grid_workshop::render::{CellEntities, GridRenderPlugin};
use grid_workshop::{
    CellCoord, EdgeOps, GridPlugin, GridRes, NeuronKind, PathTree, RoutesPlugin,
    RoutesRenderPlugin, RoutesRes,
};

#[derive(Resource)]
struct Sim {
    topo: EvalTopology,
    state: EvalState,
    playing: bool,
}

impl Sim {
    fn reset(&mut self) {
        self.state = EvalState::new(&self.topo);
    }
    fn step(&mut self) {
        let inputs = vec![1.0_f32; self.topo.sensor_count]; // all sensors held ON
        step_eval(&self.topo, &mut self.state, &inputs);
    }
}

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins((GridPlugin, GridRenderPlugin, RoutesPlugin, RoutesRenderPlugin))
        .add_systems(Startup, (build_scene, spawn_camera_and_light))
        .add_systems(Update, (handle_keys, advance_sim, color_by_activation).chain())
        .run();
}

/// Build a small demo scene with visible dynamics: a feedforward chain
/// (S -> InterExc -> Motor, watch the leaky ramp) and a mutual-inhibition pair
/// (two InterInh cross-inhibiting under tonic drive — watch them fight / oscillate).
/// Then compile the eval topology once and insert the Sim resource.
fn build_scene(mut commands: Commands, mut grid: ResMut<GridRes>, mut routes: ResMut<RoutesRes>) {
    {
        let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);

        // --- feedforward chain ---
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn).unwrap();
        ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::InterExc).unwrap();
        ops.place_neuron(CellCoord::new(0, 4, 0), NeuronKind::Motor).unwrap();
        let chain1 = PathTree::from_path(vec![
            CellCoord::new(0, 0, 0),
            CellCoord::new(0, 1, 0),
            CellCoord::new(0, 2, 0),
        ])
        .unwrap();
        ops.place_edge(chain1, 1.0, 1.0, false, None).unwrap();
        let chain2 = PathTree::from_path(vec![
            CellCoord::new(0, 2, 0),
            CellCoord::new(0, 3, 0),
            CellCoord::new(0, 4, 0),
        ])
        .unwrap();
        ops.place_edge(chain2, 1.0, 1.0, false, None).unwrap();

        // --- mutual-inhibition pair (A <-> B), each tonically driven ---
        ops.place_neuron(CellCoord::new(0, -2, 6), NeuronKind::SensorOn).unwrap();
        ops.place_neuron(CellCoord::new(0, 0, 6), NeuronKind::InterInh).unwrap(); // A
        ops.place_neuron(CellCoord::new(0, 4, 6), NeuronKind::InterInh).unwrap(); // B
        ops.place_neuron(CellCoord::new(0, 6, 6), NeuronKind::SensorOn).unwrap();

        let drive_a = PathTree::from_path(vec![
            CellCoord::new(0, -2, 6),
            CellCoord::new(0, -1, 6),
            CellCoord::new(0, 0, 6),
        ])
        .unwrap();
        ops.place_edge(drive_a, 1.0, 1.0, false, None).unwrap();
        let drive_b = PathTree::from_path(vec![
            CellCoord::new(0, 6, 6),
            CellCoord::new(0, 5, 6),
            CellCoord::new(0, 4, 6),
        ])
        .unwrap();
        ops.place_edge(drive_b, 1.0, 1.0, false, None).unwrap();
        // A -> B (inhibitory, source is InterInh) along y=6
        let a_to_b = PathTree::from_path(vec![
            CellCoord::new(0, 0, 6),
            CellCoord::new(0, 1, 6),
            CellCoord::new(0, 2, 6),
            CellCoord::new(0, 3, 6),
            CellCoord::new(0, 4, 6),
        ])
        .unwrap();
        ops.place_edge(a_to_b, 1.0, 1.0, false, None).unwrap();
        // B -> A (inhibitory) along y=7 to avoid reusing A->B wire cells
        let b_to_a = PathTree::from_path(vec![
            CellCoord::new(0, 4, 6),
            CellCoord::new(0, 4, 7),
            CellCoord::new(0, 3, 7),
            CellCoord::new(0, 2, 7),
            CellCoord::new(0, 1, 7),
            CellCoord::new(0, 0, 7),
            CellCoord::new(0, 0, 6),
        ])
        .unwrap();
        ops.place_edge(b_to_a, 1.0, 1.0, false, None).unwrap();
    }

    let topo = EvalTopology::compile(&grid.0, &routes.0);
    let state = EvalState::new(&topo);
    let cost = routes.0.organ_static(&grid.0);
    info!(
        "eval_viewer ready. Keys: Space play/pause | S step | R reset. \
         COST volume={:.0} um3  membrane={:.0} um2  static={:.0} pJ/s",
        cost.total_volume_um3, cost.total_membrane_um2, cost.total_static_pj_s
    );
    commands.insert_resource(Sim {
        topo,
        state,
        playing: false,
    });
}

fn handle_keys(keys: Res<ButtonInput<KeyCode>>, mut sim: ResMut<Sim>) {
    if keys.just_pressed(KeyCode::Space) {
        sim.playing = !sim.playing;
        info!("[Space] {} @ tick {}", if sim.playing { "play" } else { "pause" }, sim.state.tick);
    }
    if keys.just_pressed(KeyCode::KeyS) {
        sim.step();
        info!("[S] step -> tick {}", sim.state.tick);
    }
    if keys.just_pressed(KeyCode::KeyR) {
        sim.reset();
        info!("[R] reset -> tick {}", sim.state.tick);
    }
}

fn advance_sim(mut sim: ResMut<Sim>) {
    if sim.playing {
        sim.step(); // one tick per frame ≈ real time (dt = 1/60)
    }
}

/// Drive each neuron cube's emissive by its current activation, so active
/// neurons glow. Keeps the type base-color; emissive scales with output.
fn color_by_activation(
    sim: Res<Sim>,
    cells: Res<CellEntities>,
    q: Query<&MeshMaterial3d<StandardMaterial>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    for i in 0..sim.topo.node_count {
        let coord = sim.topo.node_coord[i];
        let act = sim.state.output[i].clamp(0.0, 1.0);
        let Some(&ent) = cells.0.get(&coord) else {
            continue;
        };
        let Ok(math) = q.get(ent) else {
            continue;
        };
        let Some(m) = mats.get_mut(&math.0) else {
            continue;
        };
        let base = m.base_color.to_srgba();
        let k = act * 3.0;
        m.emissive = LinearRgba::rgb(base.red * k, base.green * k, base.blue * k);
    }
}

fn spawn_camera_and_light(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(2.0, 12.0, 14.0).looking_at(Vec3::new(1.5, 0.0, 3.0), Vec3::Y),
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
