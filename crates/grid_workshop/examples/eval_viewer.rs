//! Rough dev viewer — NOT product UI. Gray-box, unpolished, on purpose.
//! Purpose: see the circuit AND watch its dynamics tick-by-tick (an oscillator
//! oscillating, a chain ramping), with simple playback + a three-axis cost readout.
//! Reuses GridRenderPlugin (neuron cubes); wires are drawn ON THE LATTICE STRUTS
//! by `draw_struts` (min-corner polylines, NOT center-to-center). RoutesRenderPlugin
//! is NOT used. Also: activation-driven FILL color on neuron cubes (not glow), egui UI.
//!
//! Primary UI: egui top bar (Play/Pause/Step/Reset, Edit/View toggle, cost) and
//!             egui left panel (tool buttons, neuron-type buttons).
//!
//! Keys:  Space = play/pause   S = single step   R = reset state
//!        Tab   = toggle edit mode (top-down orthographic camera)
//!        1-5   = place kind: 1 SensorOn  2 InterExc  3 InterInh  4 Modulator  5 Motor
//!        E/P/C/X/K/M = tool: Select / Place / Connect / Delete / Replace / Move
//!
//! Edit-mode left-click:
//!   Select  — click neuron or wire cell → select it (info only)
//!   Place   — click empty cell → place neuron of selected kind
//!   Connect — click neuron A, then neuron B → auto-route edge A→B
//!   Delete  — click neuron → remove neuron (cascade)
//!   Replace — click neuron → replace its kind with selected kind
//!   Move    — click neuron, then click empty cell → move + re-route its edges
//!             (limited: only neurons whose edges are all single-leaf & non-plastic)

use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPlugin};
use grid_workshop::eval::{step_eval, EvalState, EvalTopology};
use grid_workshop::render::{CellEntities, GridRenderPlugin};
use grid_workshop::{
    route_same_layer, CellContents, CellCoord, EdgeId, EdgeOps, GridPlugin, GridRes, NeuronKind,
    PathTree, RoutesPlugin, RoutesRes, CELL_PITCH, LAYER_PITCH,
};

// ── Sim resource ──────────────────────────────────────────────────────────────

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
    fn recompile(&mut self, grid: &grid_workshop::Grid, routes: &grid_workshop::Routes) {
        self.topo = EvalTopology::compile(grid, routes);
        self.state = EvalState::new(&self.topo);
        info!("[edit] sim recompiled ({} nodes)", self.topo.node_count);
    }
}

// ── Edit state ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Select,
    Place,
    Connect,
    Delete,
    Replace,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selection {
    Neuron(CellCoord),
    Edge(EdgeId),
}

#[derive(Resource)]
struct EditState {
    edit_mode: bool,
    layer: i32,
    tool: Tool,
    place_kind: NeuronKind,
    connect_from: Option<CellCoord>,
    move_from: Option<CellCoord>,
    selected: Option<Selection>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            edit_mode: false,
            layer: 0,
            tool: Tool::Select,
            place_kind: NeuronKind::SensorOn,
            connect_from: None,
            move_from: None,
            selected: None,
        }
    }
}

// ── Cost readout resource ─────────────────────────────────────────────────────

#[derive(Resource, Default)]
struct CostReadout {
    volume_um3: f32,
    membrane_um2: f32,
    static_pj_s: f32,
}

/// Limited-move guard: a neuron is movable only when every incident edge is a
/// simple single-leaf, non-plastic edge, and it is not a modulator bound by any
/// plastic edge. Returns `Some(reason)` if NOT movable. (Fan-out trees, plastic
/// edges, and mid-tree leaves need tree/plasticity-aware re-routing the
/// single-target auto-router doesn't do — use Delete + rebuild for those.)
fn movability_reason(routes: &grid_workshop::Routes, src: CellCoord) -> Option<String> {
    for (_eid, edge) in routes.edges() {
        if edge.mod_source.map(|m| m.coord()) == Some(src) {
            return Some("it is a modulator bound by a plastic edge".into());
        }
    }
    for &eid in routes.edges_at_endpoint(src) {
        let edge = routes.get(eid).expect("endpoint edge must exist");
        if edge.plastic {
            return Some("it has a plastic edge".into());
        }
        if edge.tree.leaves().count() != 1 {
            return Some("it has a fan-out (multi-leaf) edge".into());
        }
    }
    None
}

// ── Color helpers ─────────────────────────────────────────────────────────────

fn kind_color(kind: NeuronKind) -> egui::Color32 {
    match kind {
        NeuronKind::SensorOn => egui::Color32::from_rgb(0xD8, 0xB0, 0x60),
        NeuronKind::InterExc => egui::Color32::from_rgb(0x8F, 0xAE, 0x58),
        NeuronKind::InterInh => egui::Color32::from_rgb(0xC8, 0x70, 0x50),
        NeuronKind::Modulator => egui::Color32::from_rgb(0xA8, 0x90, 0xBC),
        NeuronKind::Motor => egui::Color32::from_rgb(0xC6, 0x8A, 0x5E),
    }
}

/// Same palette as a bevy Color for 3D rendering.
fn kind_color_bevy(kind: NeuronKind) -> Color {
    let c = kind_color(kind);
    Color::srgb(c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0)
}

// ── Camera marker + saved view ────────────────────────────────────────────────

#[derive(Component)]
struct MainCamera;

/// Saved perspective transform so we can restore it when leaving edit mode.
#[derive(Resource)]
struct PerspectiveView {
    transform: Transform,
}

// ── App ───────────────────────────────────────────────────────────────────────

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins(EguiPlugin)
        .add_plugins((GridPlugin, GridRenderPlugin, RoutesPlugin))
        .init_resource::<EditState>()
        .init_resource::<CostReadout>()
        .add_systems(Startup, (build_scene, spawn_camera_and_light))
        .add_systems(Update, sync_edit_camera)
        .add_systems(
            Update,
            (handle_keys, handle_edit_click, advance_sim, color_by_activation).chain(),
        )
        .add_systems(Update, draw_lattice)
        .add_systems(Update, draw_neuron_outlines)
        .add_systems(Update, draw_struts)
        .add_systems(Update, (ui_top_bar, ui_left_panel, ui_inspector).before(handle_edit_click))
        .run();
}

// ── Scene setup ───────────────────────────────────────────────────────────────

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
        "eval_viewer ready. Keys: Space play/pause | S step | R reset | Tab edit-mode.\n\
         Edit: P place | C connect | X delete | K replace | M move | 1-5 neuron kind.\n\
         COST volume={:.0} um3  membrane={:.0} um2  static={:.0} pJ/s",
        cost.total_volume_um3, cost.total_membrane_um2, cost.total_static_pj_s
    );
    commands.insert_resource(Sim {
        topo,
        state,
        playing: false,
    });
    commands.insert_resource(CostReadout {
        volume_um3: cost.total_volume_um3,
        membrane_um2: cost.total_membrane_um2,
        static_pj_s: cost.total_static_pj_s,
    });
}

fn refresh_cost(grid: &grid_workshop::Grid, routes: &grid_workshop::Routes, cost: &mut CostReadout) {
    let c = routes.organ_static(grid);
    cost.volume_um3 = c.total_volume_um3;
    cost.membrane_um2 = c.total_membrane_um2;
    cost.static_pj_s = c.total_static_pj_s;
}

// ── Key handling ──────────────────────────────────────────────────────────────

fn handle_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut sim: ResMut<Sim>,
    mut edit: ResMut<EditState>,
) {
    // --- Tab: toggle edit mode; camera swap is handled by sync_edit_camera ---
    if keys.just_pressed(KeyCode::Tab) {
        edit.edit_mode = !edit.edit_mode;
        info!("[Tab] edit_mode = {}", edit.edit_mode);
    }

    // --- Sim controls (work in both modes) ---
    if keys.just_pressed(KeyCode::Space) {
        sim.playing = !sim.playing;
        info!(
            "[Space] {} @ tick {}",
            if sim.playing { "play" } else { "pause" },
            sim.state.tick
        );
    }
    if keys.just_pressed(KeyCode::KeyS) {
        sim.step();
        info!("[S] step -> tick {}", sim.state.tick);
    }
    if keys.just_pressed(KeyCode::KeyR) {
        sim.reset();
        info!("[R] reset -> tick {}", sim.state.tick);
    }

    // --- Tool selection (edit-mode convenience; active in both so you can pre-select) ---
    if keys.just_pressed(KeyCode::KeyP) {
        edit.tool = Tool::Place;
        info!("[P] tool = Place");
    }
    if keys.just_pressed(KeyCode::KeyC) {
        edit.tool = Tool::Connect;
        edit.connect_from = None;
        info!("[C] tool = Connect (from cleared)");
    }
    if keys.just_pressed(KeyCode::KeyX) {
        edit.tool = Tool::Delete;
        info!("[X] tool = Delete");
    }
    if keys.just_pressed(KeyCode::KeyK) {
        edit.tool = Tool::Replace;
        info!("[K] tool = Replace");
    }
    if keys.just_pressed(KeyCode::KeyM) {
        edit.tool = Tool::Move;
        edit.move_from = None;
        info!("[M] tool = Move (from cleared)");
    }
    if keys.just_pressed(KeyCode::KeyE) {
        edit.tool = Tool::Select;
        edit.connect_from = None;
        edit.move_from = None;
        info!("[E] tool = Select");
    }

    // --- Kind selection ---
    if keys.just_pressed(KeyCode::Digit1) {
        edit.place_kind = NeuronKind::SensorOn;
        info!("[1] kind = SensorOn");
    }
    if keys.just_pressed(KeyCode::Digit2) {
        edit.place_kind = NeuronKind::InterExc;
        info!("[2] kind = InterExc");
    }
    if keys.just_pressed(KeyCode::Digit3) {
        edit.place_kind = NeuronKind::InterInh;
        info!("[3] kind = InterInh");
    }
    if keys.just_pressed(KeyCode::Digit4) {
        edit.place_kind = NeuronKind::Modulator;
        info!("[4] kind = Modulator");
    }
    if keys.just_pressed(KeyCode::Digit5) {
        edit.place_kind = NeuronKind::Motor;
        info!("[5] kind = Motor");
    }

    if keys.just_pressed(KeyCode::BracketRight) {
        edit.layer += 1;
        info!("[]] layer = {}", edit.layer);
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        edit.layer -= 1;
        info!("[[] layer = {}", edit.layer);
    }
}

/// Swap the camera to top-down orthographic in edit mode and back to the saved
/// perspective in view mode. Driven by changes to `edit.edit_mode`, so BOTH the
/// Tab key and the egui Edit/View buttons trigger it. Uses a Local to detect the
/// transition (a one-frame lag is fine).
fn sync_edit_camera(
    edit: Res<EditState>,
    mut last: Local<Option<bool>>,
    mut cam_q: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
    persp: Option<Res<PerspectiveView>>,
    mut commands: Commands,
) {
    if *last == Some(edit.edit_mode) {
        return;
    }
    *last = Some(edit.edit_mode);
    let Ok((mut cam_tf, mut proj)) = cam_q.get_single_mut() else {
        return;
    };
    if edit.edit_mode {
        // Save the perspective transform once, the first time we enter edit mode.
        if persp.is_none() {
            commands.insert_resource(PerspectiveView { transform: *cam_tf });
        }
        let plane_y = edit.layer as f32 * LAYER_PITCH;
        *cam_tf = Transform::from_xyz(0.0, plane_y + 200.0, 0.0)
            .looking_at(Vec3::new(0.0, plane_y, 0.0), Vec3::Z);
        *proj = Projection::Orthographic(OrthographicProjection {
            scale: 15.0,
            ..OrthographicProjection::default_3d()
        });
    } else if let Some(saved) = persp {
        *cam_tf = saved.transform;
        *proj = Projection::default();
    }
}

// ── Edit click handling ───────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn handle_edit_click(
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    cam_q: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut sim: ResMut<Sim>,
    mut edit: ResMut<EditState>,
    mut cost: ResMut<CostReadout>,
    mut contexts: EguiContexts,
) {
    if !edit.edit_mode {
        return;
    }
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    if contexts.ctx_mut().wants_pointer_input() {
        return; // egui consumed this click
    }

    // Get cursor position
    let cursor = match windows.get_single().ok().and_then(|w| w.cursor_position()) {
        Some(c) => c,
        None => return,
    };

    // Get camera
    let Ok((camera, cam_transform)) = cam_q.get_single() else {
        return;
    };

    // Ray from camera through cursor
    let Ok(ray) = camera.viewport_to_world(cam_transform, cursor) else {
        return;
    };

    // Intersect ray with horizontal plane at current layer
    let plane_y = edit.layer as f32 * LAYER_PITCH;
    let dir = *ray.direction;
    if dir.y.abs() < 1e-6 {
        return;
    }
    let t = (plane_y - ray.origin.y) / dir.y;
    if t < 0.0 {
        return;
    }
    let p = ray.origin + dir * t;

    // Snap to cell
    let cx = (p.x / CELL_PITCH).round() as i32;
    let cy = (p.z / CELL_PITCH).round() as i32;
    let cell = CellCoord::new(edit.layer, cx, cy);

    let contents = grid.0.get(cell);

    match edit.tool {
        Tool::Select => {
            edit.selected = match contents {
                CellContents::Neuron(_) => Some(Selection::Neuron(cell)),
                _ => routes.0.edge_at_wire_cell(cell).map(Selection::Edge),
            };
            info!("[Select] {:?}", edit.selected);
        }

        Tool::Place => {
            if contents == CellContents::Empty {
                let ok = {
                    let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                    ops.place_neuron(cell, edit.place_kind)
                };
                match ok {
                    Ok(_) => {
                        info!("[Place] placed {:?} @ {:?}", edit.place_kind, cell);
                        sim.recompile(&grid.0, &routes.0);
                        refresh_cost(&grid.0, &routes.0, &mut cost);
                    }
                    Err(e) => {
                        warn!("[Place] error @ {:?}: {:?}", cell, e);
                    }
                }
            } else {
                warn!("[Place] cell {:?} is not empty ({:?})", cell, contents);
            }
        }

        Tool::Connect => {
            if !matches!(contents, CellContents::Neuron(_)) {
                warn!("[Connect] cell {:?} is not a neuron", cell);
                return;
            }
            match edit.connect_from {
                None => {
                    edit.connect_from = Some(cell);
                    info!("[Connect] from {:?} — click target neuron", cell);
                }
                Some(from) if from == cell => {
                    warn!("[Connect] same cell clicked twice, ignored");
                }
                Some(from) => {
                    edit.connect_from = None;
                    // Route
                    let path = route_same_layer(&grid.0, &routes.0, from, cell);
                    match path {
                        None => {
                            warn!("[Connect] no route from {:?} to {:?}", from, cell);
                        }
                        Some(path) => {
                            let tree = PathTree::from_path(path).unwrap();
                            let ok = {
                                let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                                ops.place_edge(tree, 1.0, 1.0, false, None)
                            };
                            match ok {
                                Ok(_) => {
                                    info!("[Connect] edge {:?} → {:?} placed", from, cell);
                                    sim.recompile(&grid.0, &routes.0);
                                    refresh_cost(&grid.0, &routes.0, &mut cost);
                                }
                                Err(e) => {
                                    warn!("[Connect] place_edge error: {:?}", e);
                                }
                            }
                        }
                    }
                }
            }
        }

        Tool::Delete => {
            if !matches!(contents, CellContents::Neuron(_)) {
                warn!("[Delete] cell {:?} is not a neuron", cell);
                return;
            }
            let result = {
                let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                ops.remove_neuron(cell)
            };
            match result {
                Ok(impact) => {
                    info!("[Delete] removed neuron @ {:?}, impact: {:?}", cell, impact);
                    sim.recompile(&grid.0, &routes.0);
                    refresh_cost(&grid.0, &routes.0, &mut cost);
                }
                Err(e) => {
                    warn!("[Delete] error @ {:?}: {:?}", cell, e);
                }
            }
        }

        Tool::Replace => {
            if !matches!(contents, CellContents::Neuron(_)) {
                warn!("[Replace] cell {:?} is not a neuron", cell);
                return;
            }
            let result = {
                let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                ops.replace_kind(cell, edit.place_kind)
            };
            match result {
                Ok(impact) => {
                    info!(
                        "[Replace] {:?} → {:?} @ {:?}, impact: {:?}",
                        contents, edit.place_kind, cell, impact
                    );
                    sim.recompile(&grid.0, &routes.0);
                    refresh_cost(&grid.0, &routes.0, &mut cost);
                }
                Err(e) => {
                    warn!("[Replace] error @ {:?}: {:?}", cell, e);
                }
            }
        }

        Tool::Move => match edit.move_from {
            None => {
                if !matches!(contents, CellContents::Neuron(_)) {
                    warn!("[Move] cell {:?} is not a neuron", cell);
                    return;
                }
                if let Some(reason) = movability_reason(&routes.0, cell) {
                    warn!("[Move] {:?} not movable: {} — use Delete + rebuild", cell, reason);
                    return;
                }
                edit.move_from = Some(cell);
                info!("[Move] from {:?} — click an empty destination cell", cell);
            }
            Some(src) => {
                // Destination must be free of BOTH a neuron and a wire.
                if contents != CellContents::Empty || routes.0.edge_at_wire_cell(cell).is_some() {
                    warn!("[Move] destination {:?} not free (neuron or wire) — pick another", cell);
                    return;
                }
                let CellContents::Neuron(kind) = grid.0.get(src) else {
                    warn!("[Move] source {:?} is no longer a neuron", src);
                    edit.move_from = None;
                    return;
                };
                // Gather incident edges before mutating: (other endpoint, src_is_root, d, weight).
                let mut recorded: Vec<(CellCoord, bool, f32, f32)> = Vec::new();
                for &eid in routes.0.edges_at_endpoint(src) {
                    let edge = routes.0.get(eid).expect("endpoint edge must exist");
                    let root = edge.tree.root();
                    let leaf = edge.tree.leaves().next().expect("movable => single leaf").1;
                    let src_is_root = root == src;
                    let other = if src_is_root { leaf } else { root };
                    recorded.push((other, src_is_root, edge.thickness_d, edge.weight));
                }
                // Remove source (cascades its edges) then place it at the destination.
                {
                    let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                    if let Err(e) = ops.remove_neuron(src) {
                        warn!("[Move] remove failed: {:?}", e);
                        edit.move_from = None;
                        return;
                    }
                    if let Err(e) = ops.place_neuron(cell, kind) {
                        warn!("[Move] place at dest failed: {:?}", e);
                        edit.move_from = None;
                        return;
                    }
                }
                // Re-route each former edge to/from the new position (direction preserved).
                let (mut reconnected, mut dropped) = (0u32, 0u32);
                for (other, src_is_root, th, w) in recorded {
                    let (from, to) = if src_is_root { (cell, other) } else { (other, cell) };
                    if let Some(path) = route_same_layer(&grid.0, &routes.0, from, to) {
                        let tree = PathTree::from_path(path).unwrap();
                        let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                        match ops.place_edge(tree, th, w, false, None) {
                            Ok(_) => reconnected += 1,
                            Err(e) => {
                                warn!("[Move] re-route {:?}->{:?} failed: {:?}", from, to, e);
                                dropped += 1;
                            }
                        }
                    } else {
                        warn!("[Move] no route to reconnect {:?} <-> {:?} — edge dropped", cell, other);
                        dropped += 1;
                    }
                }
                info!(
                    "[Move] {:?} -> {:?}: {} edge(s) reconnected, {} dropped",
                    src, cell, reconnected, dropped
                );
                edit.move_from = None;
                sim.recompile(&grid.0, &routes.0);
                refresh_cost(&grid.0, &routes.0, &mut cost);
            }
        },
    }
}

// ── Sim tick ──────────────────────────────────────────────────────────────────

fn advance_sim(mut sim: ResMut<Sim>) {
    if sim.playing {
        sim.step(); // one tick per frame ≈ real time (dt = 1/60)
    }
}

// ── Activation fill + neuron outlines ────────────────────────────────────────

/// Activation = FILL (not glow). Each neuron's fill cube shows the warm type
/// color at intensity = its activation; dark when idle. No emissive. The kind
/// comes from the grid (avoids depending on eval's NodeTypeCode).
fn color_by_activation(
    sim: Res<Sim>,
    grid: Res<GridRes>,
    cells: Res<CellEntities>,
    q: Query<&MeshMaterial3d<StandardMaterial>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    for i in 0..sim.topo.node_count {
        let coord = sim.topo.node_coord[i];
        let act = sim.state.output[i].clamp(0.0, 1.0);
        let CellContents::Neuron(kind) = grid.0.get(coord) else { continue };
        let Some(&ent) = cells.0.get(&coord) else { continue };
        let Ok(math) = q.get(ent) else { continue };
        let Some(m) = mats.get_mut(&math.0) else { continue };
        let base = kind_color_bevy(kind).to_srgba();
        let floor = 0.12; // dim but visible when idle
        let k = floor + (1.0 - floor) * act;
        m.base_color = Color::srgb(base.red * k, base.green * k, base.blue * k);
        m.emissive = LinearRgba::BLACK; // ensure no glow remains
    }
}

// ── Strut wire rendering ──────────────────────────────────────────────────────

/// Min-corner of a cell in world space (rides the lattice corner lattice, NOT
/// the cell center). Two adjacent cells' min-corners differ by exactly one
/// strut, so a cell path lifts to a strut-connected polyline.
fn cell_min_corner(c: CellCoord) -> Vec3 {
    c.to_world() - Vec3::new(CELL_PITCH * 0.5, LAYER_PITCH * 0.5, CELL_PITCH * 0.5)
}

/// Draw each edge's path as a polyline ON THE STRUTS (min-corner nodes), with
/// short stubs from the endpoint neuron centers onto the strut grid. Colored by
/// the source neuron's type. NOT center-to-center (that is the rejected look).
fn draw_struts(routes: Res<RoutesRes>, grid: Res<GridRes>, mut gizmos: Gizmos) {
    for (_eid, edge) in routes.0.edges() {
        let cells = edge.tree.cells();
        if cells.len() < 2 {
            continue;
        }
        let color = match grid.0.get(edge.tree.root()) {
            CellContents::Neuron(k) => kind_color_bevy(k),
            _ => Color::srgb(0.7, 0.7, 0.7),
        };
        let mut pts: Vec<Vec3> = Vec::with_capacity(cells.len() + 2);
        pts.push(cells[0].to_world()); // stub from source center
        for c in cells {
            pts.push(cell_min_corner(*c));
        }
        pts.push(cells[cells.len() - 1].to_world()); // stub to target center
        gizmos.linestrip(pts, color);
    }
}

/// Wireframe outline around each neuron in its full type color (always on),
/// so the marker reads even when the fill is dim.
fn draw_neuron_outlines(grid: Res<GridRes>, mut gizmos: Gizmos) {
    for (coord, contents) in grid.0.occupied_cells() {
        if let CellContents::Neuron(kind) = contents {
            gizmos.cuboid(
                Transform::from_translation(coord.to_world())
                    .with_scale(Vec3::splat(0.9)),
                kind_color_bevy(kind),
            );
        }
    }
}

// ── Lattice gizmo ─────────────────────────────────────────────────────────────

/// Draw the cell lattice as empty wireframe boxes over a fixed window, for the
/// current layer (bright) and its immediate neighbors (dim). Reserved volume.
fn draw_lattice(mut gizmos: Gizmos, edit: Res<EditState>) {
    const HALF: i32 = 10; // window radius in cells (x and y)
    for dl in -1..=1 {
        let layer = edit.layer + dl;
        let bright = dl == 0;
        let color = if bright {
            Color::srgba(0.55, 0.55, 0.62, 0.9)
        } else {
            Color::srgba(0.30, 0.30, 0.35, 0.25)
        };
        for x in -HALF..=HALF {
            for y in -HALF..=HALF {
                let center = CellCoord::new(layer, x, y).to_world();
                gizmos.cuboid(
                    Transform::from_translation(center)
                        .with_scale(Vec3::new(CELL_PITCH, LAYER_PITCH, CELL_PITCH)),
                    color,
                );
            }
        }
    }
}

// ── egui left panel ───────────────────────────────────────────────────────────

fn ui_left_panel(mut contexts: EguiContexts, mut edit: ResMut<EditState>) {
    egui::SidePanel::left("left_panel").show(contexts.ctx_mut(), |ui| {
        ui.heading("Tools");
        for (tool, label) in [
            (Tool::Select, "Select"),
            (Tool::Place, "Place"),
            (Tool::Connect, "Connect"),
            (Tool::Delete, "Delete"),
            (Tool::Move, "Move"),
            (Tool::Replace, "Replace"),
        ] {
            if ui.selectable_label(edit.tool == tool, label).clicked() {
                edit.tool = tool;
                edit.connect_from = None;
                edit.move_from = None;
            }
        }
        ui.separator();
        ui.heading("Type");
        for (kind, label) in [
            (NeuronKind::SensorOn, "sensor"),
            (NeuronKind::InterExc, "inter+"),
            (NeuronKind::InterInh, "inter-"),
            (NeuronKind::Modulator, "modulator"),
            (NeuronKind::Motor, "motor"),
        ] {
            let selected = edit.place_kind == kind;
            let text = egui::RichText::new(label).color(kind_color(kind));
            if ui.selectable_label(selected, text).clicked() {
                edit.place_kind = kind;
            }
        }
        ui.separator();
        ui.heading("Layer");
        ui.horizontal(|ui| {
            if ui.button("- down").clicked() {
                edit.layer -= 1;
            }
            ui.label(format!("{}", edit.layer));
            if ui.button("+ up").clicked() {
                edit.layer += 1;
            }
        });
    });
}

// ── egui top bar ──────────────────────────────────────────────────────────────

fn ui_top_bar(
    mut contexts: EguiContexts,
    mut sim: ResMut<Sim>,
    mut edit: ResMut<EditState>,
    cost: Res<CostReadout>,
) {
    egui::TopBottomPanel::top("top_bar").show(contexts.ctx_mut(), |ui| {
        ui.horizontal(|ui| {
            if ui.button(if sim.playing { "Pause" } else { "Play" }).clicked() {
                sim.playing = !sim.playing;
            }
            if ui.button("Step").clicked() {
                sim.step();
            }
            if ui.button("Reset").clicked() {
                sim.reset();
            }
            ui.separator();
            ui.label(format!("tick {}", sim.state.tick));
            ui.separator();
            let mut em = edit.edit_mode;
            if ui.selectable_label(em, "Edit").clicked() {
                em = true;
            }
            if ui.selectable_label(!em, "View").clicked() {
                em = false;
            }
            edit.edit_mode = em;
            ui.separator();
            ui.label(format!(
                "cost  vol {:.0} um3   memb {:.0} um2   static {:.0} pJ/s",
                cost.volume_um3, cost.membrane_um2, cost.static_pj_s
            ));
        });
    });
}

// ── egui right panel: inspector ───────────────────────────────────────────────

fn ui_inspector(
    mut contexts: EguiContexts,
    mut edit: ResMut<EditState>,
    grid: Res<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut sim: ResMut<Sim>,
    mut cost: ResMut<CostReadout>,
) {
    egui::SidePanel::right("inspector").show(contexts.ctx_mut(), |ui| {
        ui.heading("Inspector");
        match edit.selected {
            None => {
                ui.label("(Select tool: click a neuron or a wire)");
            }
            Some(Selection::Neuron(coord)) => {
                match grid.0.get(coord) {
                    CellContents::Neuron(k) => {
                        ui.label(format!("Neuron {:?}", k));
                        ui.label(format!("coord: layer {} x {} y {}", coord.layer, coord.x, coord.y));
                        ui.separator();
                        ui.label("read-only params (engine defaults):");
                        let (tau, g_rebound) = default_display_params(k);
                        ui.label(format!("tau = {tau}"));
                        ui.label(format!("g_rebound = {g_rebound}"));
                        ui.label("(neuron-param authoring deferred to Tier-3)");
                    }
                    _ => {
                        ui.label("neuron no longer exists");
                        edit.selected = None;
                    }
                }
            }
            Some(Selection::Edge(eid)) => {
                // Extract everything displayed BEFORE any mutable set_* call so the
                // immutable borrow of routes.0 ends (borrow-check requirement).
                let info = routes
                    .0
                    .get(eid)
                    .map(|e| (e.plastic, e.thickness_d, e.weight, e.mod_source));
                match info {
                    None => {
                        ui.label("edge no longer exists");
                        edit.selected = None;
                    }
                    Some((plastic, mut d, mut w, mod_source)) => {
                        ui.label(format!("Edge {:?}", eid));
                        let (w_lo, w_hi) = if plastic { (0.0, 1.0) } else { (0.1, 1.0) };
                        let mut changed = false;
                        if ui.add(egui::Slider::new(&mut d, 0.1..=5.0).text("d (um)")).changed() {
                            let _ = routes.0.set_edge_thickness(eid, d);
                            changed = true;
                        }
                        if ui.add(egui::Slider::new(&mut w, w_lo..=w_hi).text("weight")).changed() {
                            let _ = routes.0.set_edge_weight(eid, w);
                            changed = true;
                        }
                        ui.separator();
                        ui.label(format!("plastic: {plastic}  (read-only)"));
                        ui.label(format!(
                            "mod_source: {:?}  (read-only)",
                            mod_source.map(|m| m.coord())
                        ));
                        if changed {
                            sim.recompile(&grid.0, &routes.0);
                            refresh_cost(&grid.0, &routes.0, &mut cost);
                        }
                    }
                }
            }
        }
    });
}

/// Display-only: the per-kind defaults `compile()` assigns (constants/eval.rs).
fn default_display_params(kind: NeuronKind) -> (f32, f32) {
    use grid_workshop::constants::eval as e;
    let tau = match kind {
        NeuronKind::SensorOn => e::DEFAULT_TAU_SENSOR,
        NeuronKind::InterExc => e::DEFAULT_TAU_INTER_EXC,
        NeuronKind::InterInh => e::DEFAULT_TAU_INTER_INH,
        NeuronKind::Modulator => e::DEFAULT_TAU_MOD,
        NeuronKind::Motor => e::DEFAULT_TAU_MOTOR,
    };
    (tau, e::DEFAULT_G_REBOUND)
}

// ── Camera + light ────────────────────────────────────────────────────────────

fn spawn_camera_and_light(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(2.0, 12.0, 14.0).looking_at(Vec3::new(1.5, 0.0, 3.0), Vec3::Y),
        MainCamera,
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
