//! Rough dev viewer — NOT product UI. Gray-box, unpolished, on purpose.
//! Purpose: hand-build a circuit (toward a whole ant) and watch its dynamics tick
//! by tick, with playback + a three-axis cost readout. Front-face over the existing
//! engine; the engine is untouched (only the v2 edge setters).
//!
//! Camera:  View = bevy_panorbit_camera (orbit / zoom / pan, perspective).
//!          Edit = top-down orthographic with right-drag pan + scroll zoom.
//!          Fit  = frame occupied cells (or origin when empty) — this doubles as
//!                 the fix for the edit empty-screen case.
//! Lattice: bounded to the circuit (grows with it), NOT an infinite grid. View =
//!          transparent wireframe cells; Edit = clean 2D current-layer grid.
//! Wires drawn ON THE LATTICE STRUTS (min-corner polylines, NOT center-to-center).
//! Activation = FILL on neuron cubes (not glow).
//! Save/load + undo/redo: a rough serde JSON dump (NOT the versioned format) and a
//! snapshot history — BOTH via one example-owned DTO replayed through EdgeOps, so
//! no engine type needs serde/Clone derives ("后端别动").
//!
//! Keys:  Space play/pause · S step · R reset · Tab edit toggle · F fit
//!        1-5 kind · E/P/C/X/K/M tool (Select/Place/Connect/Delete/Replace/Move)
//!        [ ] layer down / up
//!
//! Edit-mode left-click (tools, see §5.2 spec): Select / Place / Connect / Delete /
//!   Replace / Move. View-mode mouse: left-drag orbit, right-drag pan, scroll zoom.

use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::render::camera::ScalingMode;
use bevy_egui::{egui, EguiContexts, EguiPlugin};
use bevy_panorbit_camera::{PanOrbitCamera, PanOrbitCameraPlugin, PanOrbitCameraSystemSet};
use grid_workshop::eval::{step_eval, EvalState, EvalTopology};
use grid_workshop::render::{CellEntities, GridRenderPlugin};
use grid_workshop::{
    route, CellContents, CellCoord, EdgeId, EdgeOps, Grid, GridPlugin, GridRes,
    NeuronKind, PathEndpoint, PathTree, Routes, RoutesPlugin, RoutesRes, CELL_PITCH, LAYER_PITCH,
};
use serde::{Deserialize, Serialize};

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
    /// Hand-draw wiring via the ROUTING FSM (§3, Phase C). Coexists with the legacy
    /// Connect/Move tools until Phase D removes the whole `Tool` enum for modeless
    /// dispatch. `routing_interaction` owns clicks while this tool is active;
    /// `handle_edit_click` no-ops (`Tool::Draw => {}`).
    Draw,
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

// ── Routing resource (§3 ROUTING FSM driver state) ─────────────────────────────

/// Live hand-draw routing state: the pure `RoutingFsm` plus the seams Phase D needs.
/// In Phase C `context` is always `Fresh`, `suppress_record` is always false, and
/// `redraw_queue` is empty — they exist so D3's move=relocate+hand-redraw can preserve
/// the original edge params (fix ①) and commit the whole move as one undo unit (fix ③)
/// without reshaping this resource later.
#[derive(Resource, Default)]
struct Routing {
    fsm: grid_workshop::build_ui::routing_fsm::RoutingFsm,
    context: RouteContext, // Fresh in C; D3 sets MoveRedraw per queued edge (fix ①)
    #[allow(dead_code)] // consumed by D3 compound-undo (fix ③)
    suppress_record: bool,
    #[allow(dead_code)] // filled by D3 move-redraw queue (fix ①/③)
    redraw_queue: Vec<RedrawItem>,
}

/// What params a finished route adopts. `Fresh` = a brand-new edge (FSM defaults);
/// `MoveRedraw` = redrawing a relocated edge, carrying its ORIGINAL params so a moved
/// plastic/weighted/mod edge is not silently degraded to a default edge (fix ①, §4.2).
#[derive(Default)]
enum RouteContext {
    #[default]
    Fresh,
    #[allow(dead_code)] // set by D3
    MoveRedraw(EdgeParams),
}

/// Mirrors `place_edge`'s tail args so a route can be committed with non-default params.
#[derive(Clone)]
struct EdgeParams {
    d: f32,
    weight: f32,
    plastic: bool,
    mod_source: Option<PathEndpoint>,
}

impl EdgeParams {
    fn fresh() -> Self {
        Self { d: 1.0, weight: 1.0, plastic: false, mod_source: None }
    }
}

/// One edge the player must hand-redraw after a move (D3 fills the queue).
#[allow(dead_code)] // consumed by D3
struct RedrawItem {
    from: CellCoord,
    to: CellCoord,
    params: EdgeParams,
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

// ── Camera marker ─────────────────────────────────────────────────────────────

#[derive(Component)]
struct MainCamera;

/// One-shot request to frame the camera on the current content (set by the Fit
/// button, the `F` key, on load, and on every edit/view mode change). Consumed by
/// `apply_fit`. This framing is also the fix for the edit empty-screen case.
#[derive(Resource, Default)]
struct PendingFit(bool);

// ── Save / undo DTO (example-owned; engine types get no serde derive) ──────────

/// A rough, unversioned snapshot of the whole circuit as primitives. Used for BOTH
/// the serde save file AND the undo/redo stacks. Restored by replaying through
/// `EdgeOps`, so the renderer (an occupancy reconciler) and `Sim` resync for free
/// and the load is validated by the same `place_*` path the tools use.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct SavedCircuit {
    neurons: Vec<SavedNeuron>,
    edges: Vec<SavedEdge>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct SavedNeuron {
    layer: i32,
    x: i32,
    y: i32,
    kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct SavedEdge {
    /// Cell path as [layer, x, y] per cell.
    path: Vec<[i32; 3]>,
    d: f32,
    weight: f32,
    plastic: bool,
    mod_source: Option<[i32; 3]>,
}

/// Snapshot history. Cheap (circuits are tens of cells); a full DTO per edit.
#[derive(Resource, Default)]
struct History {
    undo: Vec<SavedCircuit>,
    redo: Vec<SavedCircuit>,
}

impl History {
    /// Record the pre-edit state. Call right before a mutation that should be
    /// undoable; clears the redo stack (new branch).
    fn record(&mut self, grid: &Grid, routes: &Routes) {
        self.undo.push(capture(grid, routes));
        self.redo.clear();
        if self.undo.len() > 100 {
            self.undo.remove(0); // bound memory; rough
        }
    }
}

const SAVE_PATH: &str = "eval_viewer_save.json";

fn kind_to_str(k: NeuronKind) -> &'static str {
    match k {
        NeuronKind::SensorOn => "sensor_on",
        NeuronKind::InterExc => "inter_exc",
        NeuronKind::InterInh => "inter_inh",
        NeuronKind::Modulator => "modulator",
        NeuronKind::Motor => "motor",
    }
}

fn str_to_kind(s: &str) -> Option<NeuronKind> {
    Some(match s {
        "sensor_on" => NeuronKind::SensorOn,
        "inter_exc" => NeuronKind::InterExc,
        "inter_inh" => NeuronKind::InterInh,
        "modulator" => NeuronKind::Modulator,
        "motor" => NeuronKind::Motor,
        _ => return None,
    })
}

/// Snapshot the grid + routes into the primitive DTO.
fn capture(grid: &Grid, routes: &Routes) -> SavedCircuit {
    let neurons = grid
        .occupied_cells()
        .filter_map(|(c, ct)| match ct {
            CellContents::Neuron(k) => Some(SavedNeuron {
                layer: c.layer,
                x: c.x,
                y: c.y,
                kind: kind_to_str(k).into(),
            }),
            _ => None,
        })
        .collect();
    let edges = routes
        .edges()
        .map(|(_id, e)| SavedEdge {
            path: e.tree.cells().iter().map(|c| [c.layer, c.x, c.y]).collect(),
            d: e.thickness_d,
            weight: e.weight,
            plastic: e.plastic,
            mod_source: e.mod_source.map(|m| {
                let c = m.coord();
                [c.layer, c.x, c.y]
            }),
        })
        .collect();
    SavedCircuit { neurons, edges }
}

/// Replace the live grid + routes with `saved`, replaying through `EdgeOps`. Removes
/// all current neurons (cascades their edges), then re-places all neurons, then all
/// edges. Order (neurons before edges) is required; HashMap order is harmless since
/// a valid layout has non-contending cells.
fn restore(saved: &SavedCircuit, grid: &mut Grid, routes: &mut Routes) {
    let existing: Vec<CellCoord> = grid
        .occupied_cells()
        .filter_map(|(c, ct)| matches!(ct, CellContents::Neuron(_)).then_some(c))
        .collect();
    {
        let mut ops = EdgeOps::new(grid, routes);
        for c in existing {
            let _ = ops.remove_neuron(c);
        }
    }
    {
        let mut ops = EdgeOps::new(grid, routes);
        for n in &saved.neurons {
            match str_to_kind(&n.kind) {
                Some(kind) => {
                    if let Err(e) = ops.place_neuron(CellCoord::new(n.layer, n.x, n.y), kind) {
                        warn!("[restore] place_neuron {:?} failed: {:?}", n, e);
                    }
                }
                None => warn!("[restore] unknown kind {:?}", n.kind),
            }
        }
    }
    {
        let mut ops = EdgeOps::new(grid, routes);
        for e in &saved.edges {
            let cells: Vec<CellCoord> =
                e.path.iter().map(|p| CellCoord::new(p[0], p[1], p[2])).collect();
            match PathTree::from_path(cells) {
                Ok(tree) => {
                    let ms = e
                        .mod_source
                        .map(|m| PathEndpoint(CellCoord::new(m[0], m[1], m[2])));
                    if let Err(err) = ops.place_edge(tree, e.d, e.weight, e.plastic, ms) {
                        warn!("[restore] place_edge failed: {:?}", err);
                    }
                }
                Err(err) => warn!("[restore] bad path {:?}: {:?}", e.path, err),
            }
        }
    }
}

fn save_to_file(grid: &Grid, routes: &Routes) {
    let sc = capture(grid, routes);
    match serde_json::to_string_pretty(&sc) {
        Ok(s) => match std::fs::write(SAVE_PATH, s) {
            Ok(_) => info!("[save] wrote {SAVE_PATH} ({} neurons)", sc.neurons.len()),
            Err(e) => warn!("[save] write {SAVE_PATH}: {e}"),
        },
        Err(e) => warn!("[save] serialize: {e}"),
    }
}

fn load_from_file() -> Option<SavedCircuit> {
    match std::fs::read_to_string(SAVE_PATH) {
        Ok(s) => match serde_json::from_str(&s) {
            Ok(sc) => Some(sc),
            Err(e) => {
                warn!("[load] parse {SAVE_PATH}: {e}");
                None
            }
        },
        Err(e) => {
            warn!("[load] read {SAVE_PATH}: {e}");
            None
        }
    }
}

// ── App ───────────────────────────────────────────────────────────────────────

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins(EguiPlugin)
        .add_plugins(PanOrbitCameraPlugin)
        .add_plugins((GridPlugin, GridRenderPlugin, RoutesPlugin))
        .init_resource::<EditState>()
        .init_resource::<Routing>()
        .init_resource::<CostReadout>()
        .init_resource::<History>()
        .init_resource::<PendingFit>()
        // PanOrbitCamera writes the camera transform/projection in PostUpdate
        // *unconditionally* (its `enabled` flag only gates input). Gate the whole
        // set to view mode so it is fully inert in edit mode — there our own
        // top-down ortho fit + pan/zoom own the camera. Each mode owns its camera;
        // no cross-mode save/restore (apply_fit re-frames on every mode change).
        .configure_sets(PostUpdate, PanOrbitCameraSystemSet.run_if(in_view_mode))
        .add_systems(Startup, (build_scene, spawn_camera_and_light))
        // Camera: detect mode change → frame content → apply edit-mode pan/zoom.
        .add_systems(Update, (sync_edit_camera, apply_fit, edit_pan_zoom).chain())
        .add_systems(
            Update,
            (
                handle_keys,
                handle_edit_click,
                routing_interaction,
                advance_sim,
                color_by_activation,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (
                draw_lattice,
                draw_neuron_outlines,
                draw_struts,
                draw_connect_source,
                draw_live_route,
            ),
        )
        // egui panels run before the world pick AND before edit_pan_zoom, so the
        // pointer-over-panel gate (`wants_pointer_input`) reads fresh state.
        .add_systems(
            Update,
            (ui_top_bar, ui_file_bar, ui_left_panel, ui_inspector)
                .before(handle_edit_click)
                .before(edit_pan_zoom),
        )
        .run();
}

// ── Scene setup ───────────────────────────────────────────────────────────────

/// Coords occupied by fixed I/O pins — front-end consults this to make pins
/// non-deletable / non-movable / reject-drop (§4.2.2). Populated by `build_scene`.
#[derive(Resource)]
// `.0` is consumed by the Phase D modeless dispatch + fixed-pin guards; remove this
// allow when that lands.
#[allow(dead_code)]
struct FixedPins(grid_workshop::build_ui::fixture::FixedPinSet);

fn build_scene(mut commands: Commands, mut grid: ResMut<GridRes>, mut routes: ResMut<RoutesRes>) {
    // Whole-ant integration fixture: 20 fixed I/O pins, no edges (the player wires
    // free tissue between them). Replaces the old hand-built demo circuit. (§4.2.2①)
    let fixed_pins = grid_workshop::build_ui::fixture::build_whole_ant(&mut grid.0, &mut routes.0);

    let topo = EvalTopology::compile(&grid.0, &routes.0);
    let state = EvalState::new(&topo);
    let cost = routes.0.organ_static(&grid.0);
    info!(
        "eval_viewer ready. Keys: Space play/pause | S step | R reset | Tab edit | F fit.\n\
         Edit tools: E/P/D/C/X/K/M (Select/Place/Draw/Connect/Delete/Replace/Move) | 1-5 kind | [ ] layer.\n\
         Draw (§3): click a pin to grab, click empties to drop anchors, R flip, Backspace retract, Esc cancel, click a target pin to finish.\n\
         View mouse: left-drag orbit, right-drag pan, scroll zoom. Edit mouse: right-drag pan, scroll zoom.\n\
         egui bar: Save/Load (rough json) · Undo/Redo · Fit.\n\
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
    commands.insert_resource(FixedPins(fixed_pins));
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
    mut pending_fit: ResMut<PendingFit>,
    routing: Res<Routing>,
) {
    // --- Tab: toggle edit mode; camera swap is handled by sync_edit_camera ---
    if keys.just_pressed(KeyCode::Tab) {
        edit.edit_mode = !edit.edit_mode;
        info!("[Tab] edit_mode = {}", edit.edit_mode);
    }

    // --- Esc: cancel any pending Connect/Move source (Space is Play/Pause) ---
    if keys.just_pressed(KeyCode::Escape) {
        edit.connect_from = None;
        edit.move_from = None;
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
    // R resets the sim ONLY when not mid-draw; during a routing chain R is the elbow
    // flip (owned by routing_interaction). (Phase E finalizes reset → button-only.)
    if keys.just_pressed(KeyCode::KeyR) && !routing.fsm.is_routing() {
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
    if keys.just_pressed(KeyCode::KeyD) {
        edit.tool = Tool::Draw;
        edit.connect_from = None;
        edit.move_from = None;
        info!("[D] tool = Draw (hand-draw wiring, §3)");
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
        pending_fit.0 = true; // new layer plane → reframe
        info!("[]] layer = {}", edit.layer);
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        edit.layer -= 1;
        pending_fit.0 = true;
        info!("[[] layer = {}", edit.layer);
    }

    // --- Fit: frame the camera on the content ---
    if keys.just_pressed(KeyCode::KeyF) {
        pending_fit.0 = true;
        info!("[F] fit");
    }
}

/// Run condition: PanOrbitCamera's system set runs only in view mode (see main).
fn in_view_mode(edit: Res<EditState>) -> bool {
    !edit.edit_mode
}

/// On an edit/view mode change: toggle the orbit controller, set the projection
/// type, and request a fit (`apply_fit` does the geometry). Both Tab and the egui
/// Edit/View buttons drive `edit.edit_mode`, so both land here. The Local also makes
/// this run once on the first frame (`last == None`) to initialise the view.
fn sync_edit_camera(
    edit: Res<EditState>,
    mut last: Local<Option<bool>>,
    mut cam_q: Query<(&mut Projection, &mut PanOrbitCamera), With<MainCamera>>,
    mut pending_fit: ResMut<PendingFit>,
) {
    if *last == Some(edit.edit_mode) {
        return;
    }
    *last = Some(edit.edit_mode);
    let Ok((mut proj, mut pan)) = cam_q.get_single_mut() else {
        return;
    };
    if edit.edit_mode {
        // Hand-controlled top-down ortho (edit_pan_zoom). Disable the orbit so Left
        // stays free for picking. apply_fit sets the exact transform + scale.
        pan.enabled = false;
        // FixedVertical = "show N world units tall", resolution-independent (unlike
        // WindowSize, where scale is world-units-per-pixel). apply_fit overrides the
        // exact height the same frame; this is just a sane placeholder.
        *proj = Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical {
                viewport_height: 30.0,
            },
            ..OrthographicProjection::default_3d()
        });
    } else {
        // PanOrbitCamera drives a perspective orbit.
        pan.enabled = true;
        *proj = Projection::default();
    }
    pending_fit.0 = true;
}

/// World-space AABB (min, max) over occupied cells, optionally one layer. None if
/// nothing is occupied in scope. Half-cell margins so a single cell has real extent.
fn content_bounds(grid: &Grid, only_layer: Option<i32>) -> Option<(Vec3, Vec3)> {
    let half = Vec3::new(CELL_PITCH * 0.5, LAYER_PITCH * 0.5, CELL_PITCH * 0.5);
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    for (c, _) in grid.occupied_cells() {
        if only_layer.is_some_and(|l| c.layer != l) {
            continue;
        }
        let w = c.to_world();
        min = min.min(w - half);
        max = max.max(w + half);
        any = true;
    }
    any.then_some((min, max))
}

/// Frame the camera on the current content (or the origin when empty). Edit:
/// top-down ortho over the current layer. View: set the orbit focus + radius.
/// Consumes a `PendingFit`. This framing IS the fix for the edit empty-screen case.
fn apply_fit(
    mut pending: ResMut<PendingFit>,
    edit: Res<EditState>,
    grid: Res<GridRes>,
    mut cam_q: Query<(&mut Transform, &mut Projection, &mut PanOrbitCamera), With<MainCamera>>,
) {
    if !pending.0 {
        return;
    }
    pending.0 = false;
    let Ok((mut tf, mut proj, mut pan)) = cam_q.get_single_mut() else {
        return;
    };
    if edit.edit_mode {
        let plane_y = edit.layer as f32 * LAYER_PITCH;
        let (min, max) = content_bounds(&grid.0, Some(edit.layer))
            .unwrap_or((Vec3::new(-3.0, plane_y, -3.0), Vec3::new(3.0, plane_y, 3.0)));
        let center = (min + max) * 0.5;
        let span = (max - min).max(Vec3::splat(2.0));
        *tf = Transform::from_xyz(center.x, plane_y + 100.0, center.z)
            .looking_at(Vec3::new(center.x, plane_y, center.z), Vec3::Z);
        // World units shown vertically = content span + margin (FixedVertical is in
        // world units, so this fits the layer regardless of window resolution).
        *proj = Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical {
                viewport_height: (span.x.max(span.z) + 4.0).max(6.0),
            },
            ..OrthographicProjection::default_3d()
        });
    } else {
        let (min, max) =
            content_bounds(&grid.0, None).unwrap_or((Vec3::splat(-3.0), Vec3::splat(3.0)));
        let center = (min + max) * 0.5;
        let radius = (max - min).length().max(4.0) + 4.0;
        pan.focus = center;
        pan.target_focus = center;
        pan.radius = Some(radius);
        pan.target_radius = radius;
        // We set current == target, so panorbit's "did anything change?" guard would
        // otherwise skip rewriting the transform — leaving the stale edit-camera
        // transform on screen until the user drags. force_update makes it rewrite now.
        pan.force_update = true;
    }
}

/// Edit-mode camera control: right-drag pans across the layer plane, scroll zooms
/// the orthographic scale. (View mode is PanOrbitCamera's job.) Left is untouched so
/// picking owns it. Skips frames where egui wants the pointer.
fn edit_pan_zoom(
    edit: Res<EditState>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut motion: EventReader<MouseMotion>,
    mut wheel: EventReader<MouseWheel>,
    windows: Query<&Window>,
    mut cam_q: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
    mut contexts: EguiContexts,
) {
    if !edit.edit_mode || contexts.ctx_mut().wants_pointer_input() {
        motion.clear();
        wheel.clear();
        return;
    }
    // Drain inputs up front so they never accumulate across the early returns below.
    let scroll = wheel.read().fold(0.0, |a, w| a + w.y);
    let pan_delta = if mouse.pressed(MouseButton::Right) {
        motion.read().fold(Vec2::ZERO, |a, m| a + m.delta)
    } else {
        motion.clear();
        Vec2::ZERO
    };

    let Ok((mut tf, mut proj)) = cam_q.get_single_mut() else {
        return;
    };
    let Projection::Orthographic(o) = &mut *proj else {
        return;
    };
    let ScalingMode::FixedVertical { viewport_height } = &mut o.scaling_mode else {
        return;
    };
    // Zoom: scale the visible world height (bigger = zoomed out).
    if scroll != 0.0 {
        *viewport_height = (*viewport_height * (1.0 - scroll * 0.1)).clamp(2.0, 500.0);
    }
    // Pan (right-drag, grab feel): world units per pixel = visible world height /
    // window pixel height, so content tracks the cursor 1:1. Flip a sign if inverted.
    if pan_delta != Vec2::ZERO {
        let window_h = windows.iter().next().map(|w| w.height()).unwrap_or(720.0);
        let k = *viewport_height / window_h.max(1.0);
        tf.translation.x -= pan_delta.x * k;
        tf.translation.z += pan_delta.y * k;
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
    mut history: ResMut<History>,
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

    // Raycast cursor → current-layer cell (shared with routing_interaction).
    let Some(cell) = cursor_cell(&windows, &cam_q, edit.layer) else {
        return;
    };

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
                history.record(&grid.0, &routes.0);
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
                if edit.connect_from.take().is_some() {
                    info!("[Connect] cancelled (clicked empty cell)");
                } else {
                    warn!("[Connect] cell {:?} is not a neuron", cell);
                }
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
                    let path = route(&grid.0, &routes.0, from, cell);
                    match path {
                        None => {
                            warn!("[Connect] no route from {:?} to {:?}", from, cell);
                        }
                        Some(path) => {
                            let tree = PathTree::from_path(path).unwrap();
                            history.record(&grid.0, &routes.0);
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
            history.record(&grid.0, &routes.0);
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
            history.record(&grid.0, &routes.0);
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
                history.record(&grid.0, &routes.0);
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
                    if let Some(path) = route(&grid.0, &routes.0, from, to) {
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

        // Hand-draw wiring is driven by `routing_interaction` (it owns the click);
        // this handler must not also act on the same press.
        Tool::Draw => {}
    }
}

/// Raycast the cursor onto the current edit layer's plane and snap to a cell. Shared
/// by `handle_edit_click`, `routing_interaction`, and `draw_live_route` so all three
/// agree on which cell the pointer is over. `None` when there's no window/cursor/camera
/// or the ray misses the plane.
fn cursor_cell(
    windows: &Query<&Window>,
    cam_q: &Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    layer: i32,
) -> Option<CellCoord> {
    let cursor = windows.get_single().ok().and_then(|w| w.cursor_position())?;
    let (camera, cam_transform) = cam_q.get_single().ok()?;
    let ray = camera.viewport_to_world(cam_transform, cursor).ok()?;
    let plane_y = layer as f32 * LAYER_PITCH;
    let dir = *ray.direction;
    if dir.y.abs() < 1e-6 {
        return None;
    }
    let t = (plane_y - ray.origin.y) / dir.y;
    if t < 0.0 {
        return None;
    }
    let p = ray.origin + dir * t;
    let cx = (p.x / CELL_PITCH).round() as i32;
    let cy = (p.z / CELL_PITCH).round() as i32;
    Some(CellCoord::new(layer, cx, cy))
}

// ── Hand-draw routing driver (§3, Phase C4) ───────────────────────────────────

/// Drive the ROUTING FSM from pointer + keys while the `Draw` tool is active. This is
/// the thin Bevy glue over `build_ui::routing_fsm` — all wiring logic lives there.
///
/// - Press on a neuron (idle) → `grab` (chain starts at that pin/neuron).
/// - Click an empty cell (routing) → `commit_anchor` (drop an elbow anchor).
/// - Click a *different* neuron (routing) → `finish` → `place_edge` with params from
///   `routing.context` (`Fresh` ⇒ defaults; `MoveRedraw` ⇒ original params, fix ①).
/// - `R` flip elbow · `Backspace` retract last anchor · `Esc` cancel (while routing).
///
/// `history.record` runs before a committed edge unless `routing.suppress_record`
/// (fix ③ seam, always false in Phase C). The legacy Connect/Move tools stay until
/// Phase D; `handle_edit_click` no-ops on `Tool::Draw`, so there's no double-fire.
#[allow(clippy::too_many_arguments)]
fn routing_interaction(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    cam_q: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    edit: Res<EditState>,
    mut routing: ResMut<Routing>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut sim: ResMut<Sim>,
    mut cost: ResMut<CostReadout>,
    mut history: ResMut<History>,
    mut contexts: EguiContexts,
) {
    // Leaving the Draw tool (or edit mode) mid-chain abandons the in-progress route.
    if !edit.edit_mode || edit.tool != Tool::Draw {
        if routing.fsm.is_routing() {
            routing.fsm.cancel();
        }
        return;
    }

    // Keys act only while a chain is in progress (so R stays sim-reset otherwise).
    if routing.fsm.is_routing() {
        if keys.just_pressed(KeyCode::KeyR) {
            routing.fsm.flip();
            info!("[Draw] flip elbow");
        }
        if keys.just_pressed(KeyCode::Backspace) {
            routing.fsm.backspace();
            info!("[Draw] backspace");
        }
        if keys.just_pressed(KeyCode::Escape) {
            routing.fsm.cancel();
            info!("[Draw] cancel");
        }
    }

    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    if contexts.ctx_mut().wants_pointer_input() {
        return; // egui consumed this click
    }
    let Some(cell) = cursor_cell(&windows, &cam_q, edit.layer) else {
        return;
    };
    let on_neuron = matches!(grid.0.get(cell), CellContents::Neuron(_));

    if !routing.fsm.is_routing() {
        // Idle: grab a route from a neuron/pin (any cell with a neuron).
        if on_neuron {
            routing.fsm.grab(cell);
            info!("[Draw] grab from {:?}", cell);
        } else {
            warn!("[Draw] {:?} is not a neuron — click a pin to start", cell);
        }
        return;
    }

    // Routing: a different neuron finishes; an empty cell drops an anchor.
    let source = routing.fsm.chain()[0];
    if on_neuron && cell != source {
        // Snapshot the params BEFORE the mutable finish() borrow.
        let params = match &routing.context {
            RouteContext::Fresh => EdgeParams::fresh(),
            RouteContext::MoveRedraw(p) => p.clone(),
        };
        let suppress = routing.suppress_record;
        match routing.fsm.finish(cell, &grid.0, &routes.0) {
            Some(path) => match PathTree::from_path(path) {
                Ok(tree) => {
                    if !suppress {
                        history.record(&grid.0, &routes.0);
                    }
                    let ok = {
                        let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                        ops.place_edge(tree, params.d, params.weight, params.plastic, params.mod_source)
                    };
                    match ok {
                        Ok(_) => {
                            info!("[Draw] edge {:?} → {:?} placed", source, cell);
                            sim.recompile(&grid.0, &routes.0);
                            refresh_cost(&grid.0, &routes.0, &mut cost);
                        }
                        Err(e) => warn!("[Draw] place_edge error: {:?}", e),
                    }
                }
                Err(e) => warn!("[Draw] bad path: {:?}", e),
            },
            None => warn!("[Draw] blocked finish to {:?} — still routing", cell),
        }
    } else if on_neuron {
        warn!("[Draw] clicked the source pin — pick a different target or Esc");
    } else if !routing.fsm.commit_anchor(cell, &grid.0, &routes.0) {
        warn!("[Draw] anchor at {:?} is blocked", cell);
    }
}

/// Render the in-progress route: the committed chain (dim) + the live segment from the
/// last anchor to the cursor, WHITE if clear / RED if blocked (§3④, a visible refusal,
/// not a silent no-op). `live_segment` is `&mut self` (it caches the resolved elbow
/// orientation for hysteresis), so this takes `ResMut<Routing>`. Draw tool + edit only.
fn draw_live_route(
    edit: Res<EditState>,
    mut routing: ResMut<Routing>,
    windows: Query<&Window>,
    cam_q: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    grid: Res<GridRes>,
    routes: Res<RoutesRes>,
    mut gizmos: Gizmos,
) {
    if !edit.edit_mode || edit.tool != Tool::Draw || !routing.fsm.is_routing() {
        return;
    }
    // Committed chain (dim white) — clone first: live_segment borrows `routing` mutably.
    let chain: Vec<CellCoord> = routing.fsm.chain().to_vec();
    if chain.len() >= 2 {
        gizmos.linestrip(strut_polyline(&chain), Color::srgba(0.8, 0.8, 0.8, 0.6));
    }
    let Some(cursor) = cursor_cell(&windows, &cam_q, edit.layer) else {
        return;
    };
    let seg = routing.fsm.live_segment(cursor, &grid.0, &routes.0);
    if seg.cells.len() < 2 {
        return;
    }
    let color = if seg.blocked {
        Color::srgb(1.0, 0.3, 0.3) // blocked → red
    } else {
        Color::srgb(1.0, 1.0, 1.0) // clear → white
    };
    gizmos.linestrip(strut_polyline(&seg.cells), color);
}

/// A cell path lifted to a strut polyline: stub from the first cell's center onto the
/// strut lattice, ride the min-corners, stub back to the last cell's center. Same look
/// as `draw_struts` (NOT center-to-center).
fn strut_polyline(cells: &[CellCoord]) -> Vec<Vec3> {
    let mut pts: Vec<Vec3> = Vec::with_capacity(cells.len() + 2);
    pts.push(cells[0].to_world());
    for c in cells {
        pts.push(cell_min_corner(*c));
    }
    pts.push(cells[cells.len() - 1].to_world());
    pts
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

/// When a Connect source is pending, mark its (x,y) projected onto the CURRENT
/// edit layer (white cuboid) + a short vertical stub toward the real source
/// layer — so the user sees where they're connecting from after switching layers
/// (the source itself is off on another layer, off-screen). Edit mode only.
fn draw_connect_source(edit: Res<EditState>, mut gizmos: Gizmos) {
    if !edit.edit_mode {
        return;
    }
    let Some(src) = edit.connect_from else {
        return;
    };
    let proj = CellCoord::new(edit.layer, src.x, src.y).to_world();
    let mark = Color::srgb(1.0, 1.0, 1.0);
    gizmos.cuboid(
        Transform::from_translation(proj).with_scale(Vec3::splat(0.7)),
        mark,
    );
    let dl = (src.layer - edit.layer) as f32;
    if dl != 0.0 {
        // Layer maps to world-Y (see to_world / draw_lattice); stub points up/down.
        let tip = proj + Vec3::new(0.0, dl.signum() * CELL_PITCH * 0.8, 0.0);
        gizmos.linestrip([proj, tip], mark);
    }
}

// ── Lattice gizmo ─────────────────────────────────────────────────────────────

/// Inclusive cell-index bounds (min_x, max_x, min_y, max_y) over occupied cells,
/// optionally one layer. None if empty.
fn cell_xy_bounds(grid: &Grid, only_layer: Option<i32>) -> Option<(i32, i32, i32, i32)> {
    let mut b: Option<(i32, i32, i32, i32)> = None;
    for (c, _) in grid.occupied_cells() {
        if only_layer.is_some_and(|l| c.layer != l) {
            continue;
        }
        b = Some(match b {
            None => (c.x, c.x, c.y, c.y),
            Some((minx, maxx, miny, maxy)) => {
                (minx.min(c.x), maxx.max(c.x), miny.min(c.y), maxy.max(c.y))
            }
        });
    }
    b
}

/// Inclusive occupied layer range. None if empty.
fn layer_bounds(grid: &Grid) -> Option<(i32, i32)> {
    let mut b: Option<(i32, i32)> = None;
    for (c, _) in grid.occupied_cells() {
        b = Some(match b {
            None => (c.layer, c.layer),
            Some((lo, hi)) => (lo.min(c.layer), hi.max(c.layer)),
        });
    }
    b
}

/// Draw the cell lattice BOUNDED to the circuit (+1 cell of padding), so it grows
/// with the circuit instead of filling the screen. Edit mode: a clean 2D grid of the
/// current layer with a bright boundary frame. View mode: transparent wireframe
/// cells across the occupied layers (a bounded "rubik's cube"), current layer
/// brighter.
fn draw_lattice(mut gizmos: Gizmos, edit: Res<EditState>, grid: Res<GridRes>) {
    const PAD: i32 = 1;
    let h = CELL_PITCH * 0.5;
    if edit.edit_mode {
        let (minx, maxx, miny, maxy) = cell_xy_bounds(&grid.0, Some(edit.layer))
            .map(|(a, b, c, d)| (a - PAD, b + PAD, c - PAD, d + PAD))
            .unwrap_or((-4, 4, -4, 4));
        let y = edit.layer as f32 * LAYER_PITCH;
        let dim = Color::srgba(0.45, 0.45, 0.52, 0.5);
        let frame = Color::srgba(0.70, 0.70, 0.80, 0.95);
        for x in minx..=maxx {
            for yy in miny..=maxy {
                let c = CellCoord::new(edit.layer, x, yy).to_world();
                gizmos.linestrip(
                    [
                        Vec3::new(c.x - h, y, c.z - h),
                        Vec3::new(c.x + h, y, c.z - h),
                        Vec3::new(c.x + h, y, c.z + h),
                        Vec3::new(c.x - h, y, c.z + h),
                        Vec3::new(c.x - h, y, c.z - h),
                    ],
                    dim,
                );
            }
        }
        let (x0, x1) = (minx as f32 * CELL_PITCH - h, maxx as f32 * CELL_PITCH + h);
        let (z0, z1) = (miny as f32 * CELL_PITCH - h, maxy as f32 * CELL_PITCH + h);
        gizmos.linestrip(
            [
                Vec3::new(x0, y, z0),
                Vec3::new(x1, y, z0),
                Vec3::new(x1, y, z1),
                Vec3::new(x0, y, z1),
                Vec3::new(x0, y, z0),
            ],
            frame,
        );
    } else {
        let (minx, maxx, miny, maxy) = cell_xy_bounds(&grid.0, None)
            .map(|(a, b, c, d)| (a - PAD, b + PAD, c - PAD, d + PAD))
            .unwrap_or((-3, 3, -3, 3));
        let (minl, maxl) = layer_bounds(&grid.0).unwrap_or((edit.layer, edit.layer));
        for layer in minl..=maxl {
            let color = if layer == edit.layer {
                Color::srgba(0.55, 0.55, 0.62, 0.7)
            } else {
                Color::srgba(0.32, 0.32, 0.38, 0.3)
            };
            for x in minx..=maxx {
                for yy in miny..=maxy {
                    let center = CellCoord::new(layer, x, yy).to_world();
                    gizmos.cuboid(
                        Transform::from_translation(center)
                            .with_scale(Vec3::new(CELL_PITCH, LAYER_PITCH, CELL_PITCH)),
                        color,
                    );
                }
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
            (Tool::Draw, "Draw (§3)"),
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
    grid: Res<GridRes>,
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
            if let Some(src) = edit.connect_from {
                let kind_txt = match grid.0.get(src) {
                    CellContents::Neuron(k) => format!("{k:?}"),
                    _ => "?".into(),
                };
                let dl = src.layer - edit.layer;
                ui.separator();
                ui.colored_label(
                    egui::Color32::from_rgb(0xFF, 0xD0, 0x60),
                    format!(
                        "connecting from {kind_txt}@L{} ({},{})  Δlayer {dl:+}",
                        src.layer, src.x, src.y
                    ),
                );
            }
        });
    });
}

// ── egui file / history bar ─────────────────────────────────────────────────────

/// Save / Load (rough serde dump) · Undo / Redo (snapshot stacks) · Fit. All four
/// of the data ops share the §6 DTO + replay path; Fit just requests a reframe.
fn ui_file_bar(
    mut contexts: EguiContexts,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut sim: ResMut<Sim>,
    mut cost: ResMut<CostReadout>,
    mut history: ResMut<History>,
    mut pending_fit: ResMut<PendingFit>,
) {
    egui::TopBottomPanel::top("file_bar").show(contexts.ctx_mut(), |ui| {
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                save_to_file(&grid.0, &routes.0);
            }
            if ui.button("Load").clicked()
                && let Some(loaded) = load_from_file() {
                    history.record(&grid.0, &routes.0);
                    restore(&loaded, &mut grid.0, &mut routes.0);
                    sim.recompile(&grid.0, &routes.0);
                    refresh_cost(&grid.0, &routes.0, &mut cost);
                    pending_fit.0 = true;
                }
            ui.separator();
            let can_undo = !history.undo.is_empty();
            let can_redo = !history.redo.is_empty();
            if ui.add_enabled(can_undo, egui::Button::new("Undo")).clicked()
                && let Some(prev) = history.undo.pop() {
                    history.redo.push(capture(&grid.0, &routes.0));
                    restore(&prev, &mut grid.0, &mut routes.0);
                    sim.recompile(&grid.0, &routes.0);
                    refresh_cost(&grid.0, &routes.0, &mut cost);
                }
            if ui.add_enabled(can_redo, egui::Button::new("Redo")).clicked()
                && let Some(next) = history.redo.pop() {
                    history.undo.push(capture(&grid.0, &routes.0));
                    restore(&next, &mut grid.0, &mut routes.0);
                    sim.recompile(&grid.0, &routes.0);
                    refresh_cost(&grid.0, &routes.0, &mut cost);
                }
            ui.label(format!(
                "undo {} · redo {}",
                history.undo.len(),
                history.redo.len()
            ));
            ui.separator();
            if ui.button("Fit").clicked() {
                pending_fit.0 = true;
            }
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
    mut history: ResMut<History>,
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
                        // record() on drag_started → one undo entry per drag, not per frame.
                        let resp_d = ui.add(egui::Slider::new(&mut d, 0.1..=5.0).text("d (um)"));
                        if resp_d.drag_started() {
                            history.record(&grid.0, &routes.0);
                        }
                        if resp_d.changed() {
                            let _ = routes.0.set_edge_thickness(eid, d);
                            changed = true;
                        }
                        let resp_w =
                            ui.add(egui::Slider::new(&mut w, w_lo..=w_hi).text("weight"));
                        if resp_w.drag_started() {
                            history.record(&grid.0, &routes.0);
                        }
                        if resp_w.changed() {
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
        // View-mode orbit/zoom/pan. Disabled in edit mode (see sync_edit_camera);
        // initial focus/radius are refined by the startup auto-fit.
        PanOrbitCamera {
            focus: Vec3::new(1.5, 0.0, 3.0),
            radius: Some(22.0),
            ..default()
        },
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
