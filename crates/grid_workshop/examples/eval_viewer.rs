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
//! Keys (§5.1 finalized keymap — resolved by the pure `build_ui::keymap` table):
//!   Space play/pause · S step · F fit · Esc cancel chain / clear selection
//!   `[` `]` view layer −/+ (outside routing) — via single-step inside routing (parked)
//!   1–3 rack swatch (inter+ / inter− / mod)
//!   In a wire chain: R flip elbow · Backspace retract anchor.
//!   Retired: Tab (no edit mode — 2D/3D same-screen), tool letters, R-as-reset (button).
//!
//! Modeless 2D left-click: rim = start wire · body = select/drag (move). 3D = read-only.

use bevy::gizmos::config::GizmoConfigGroup;
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::reflect::Reflect;
use bevy::render::camera::{ScalingMode, Viewport};
use bevy::window::PrimaryWindow;
use bevy_egui::{egui, EguiContexts, EguiPlugin};
use bevy_panorbit_camera::{PanOrbitCamera, PanOrbitCameraPlugin};
use grid_workshop::eval::{step_eval, EvalState, EvalTopology};
use grid_workshop::render::{CellEntities, GridRenderPlugin};
use grid_workshop::build_ui::hit_region::{hit_region, HitRegion, DEFAULT_INNER_FRAC};
use grid_workshop::build_ui::keymap::{self, Key, KeyAction};
use grid_workshop::build_ui::kind_policy::{swap_action, SwapAction};
use grid_workshop::{
    CellContents, CellCoord, EdgeId, EdgeOps, Grid, GridPlugin, GridRes, NeuronKind, PathEndpoint,
    PathTree, Routes, RoutesPlugin, RoutesRes, CELL_PITCH, LAYER_PITCH,
};
use serde::{Deserialize, Serialize};

// ── Gizmo config groups ───────────────────────────────────────────────────────

/// Wires (committed struts + live preview) get their OWN gizmo group so they can be
/// drawn thick WITHOUT thickening the lattice / neuron outlines / hover (which, when
/// thickened globally, cluttered the neurons out of view).
#[derive(Default, Reflect, GizmoConfigGroup)]
struct WireGizmos;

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
    /// One tick. `over` is the per-sensor input override (§4.3); sensors past its end
    /// (or when empty) default to 1.0 (held ON), so the default behaviour is unchanged
    /// and a stale-length override after a recompile is harmless. eval is untouched —
    /// only this caller chooses the inputs (§6).
    fn step(&mut self, over: &[f32]) {
        let inputs: Vec<f32> = (0..self.topo.sensor_count)
            .map(|i| over.get(i).copied().unwrap_or(1.0))
            .collect();
        step_eval(&self.topo, &mut self.state, &inputs);
    }
    fn recompile(&mut self, grid: &grid_workshop::Grid, routes: &grid_workshop::Routes) {
        self.topo = EvalTopology::compile(grid, routes);
        self.state = EvalState::new(&self.topo);
        info!("[edit] sim recompiled ({} nodes)", self.topo.node_count);
    }
}

// ── Input override (§4.3 cybernetics: drive sensors live) ─────────────────────

/// Per-sensor input the player drives via sliders (default 1.0 = held ON). Indexed by
/// the topology's sensor order (`topo.node_coord[0..sensor_count]`). View/test state —
/// never enters undo (§5.2). The eval crate is untouched; this is just the value
/// `Sim::step` feeds in (§6).
#[derive(Resource, Default)]
struct InputOverride(Vec<f32>);

/// Front-end display history for the all-neuron waveform (§4.3): one rolling ring of
/// the last `WAVE_N` outputs PER node. This is a DISPLAY buffer, distinct from eval's
/// `output_history` delay ring (sized by max-delay, engine-internal) — so the engine
/// stays untouched. Reset on topology change / sim reset.
const WAVE_N: usize = 128;

#[derive(Resource, Default)]
struct NodeHistory {
    traces: Vec<std::collections::VecDeque<f32>>,
    node_count: usize,
    last_tick: u64,
}

// ── Edit state ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selection {
    Neuron(CellCoord),
    Edge(EdgeId),
}

/// Modeless edit state (§2: no `Tool` enum, no edit/view mode — interaction is always
/// on the 2D surface; the 3D view is read-only). `place_kind` is the active rack
/// swatch; `hover` is the neuron the cursor is over (for the §8-A rim hover hint);
/// `layer` is the 2D build plane.
#[derive(Resource)]
struct EditState {
    layer: i32,
    place_kind: NeuronKind,
    selected: Option<Selection>,
    hover: Option<CellCoord>,
    cursor_cell: Option<CellCoord>, // 解析格(未过滤,over-egui/3D 时 None);喂高光 + 读数
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            layer: 0,
            place_kind: NeuronKind::InterExc, // rack holds free tissue only (exc/inh/mod)
            selected: None,
            hover: None,
            cursor_cell: None,
        }
    }
}

// ── Modeless pointer state (§2) ───────────────────────────────────────────────

/// A picked-up rack swatch (drag in progress) + the trash slot's screen rect, so a
/// world drop can place/swap and a drop on trash can delete. egui captures the pointer
/// for the whole swatch drag, so the drop is resolved on mouse-release (not via the
/// `wants_pointer_input` gate, which stays true during the capture).
#[derive(Resource, Default)]
struct Rack {
    armed: Option<NeuronKind>,
    trash_rect: Option<egui::Rect>,
}

/// Left-press bookkeeping for click-vs-drag disambiguation on a neuron body / wire /
/// empty cell. (Rim presses start a wire immediately and don't record here.)
#[derive(Resource, Default)]
struct Pointer {
    press: Option<Press>,
}

#[derive(Clone, Copy)]
struct Press {
    screen: Vec2,
    target: PressTarget,
}

#[derive(Clone, Copy)]
enum PressTarget {
    Body(CellCoord),
    Edge(EdgeId),
    Empty,
}

/// Click-vs-drag screen-distance threshold (logical px).
const DRAG_PX: f32 = 6.0;

// ── Routing resource (§3 ROUTING FSM driver state) ─────────────────────────────

/// Live hand-draw routing state: the pure `RoutingFsm` plus the seams Phase D needs.
/// In Phase C `context` is always `Fresh`, `suppress_record` is always false, and
/// `redraw_queue` is empty — they exist so D3's move=relocate+hand-redraw can preserve
/// the original edge params (fix ①) and commit the whole move as one undo unit (fix ③)
/// without reshaping this resource later.
#[derive(Resource, Default)]
struct Routing {
    fsm: grid_workshop::build_ui::routing_fsm::RoutingFsm,
    /// Params a finished wire adopts: Fresh ⇒ defaults; MoveRedraw ⇒ the moved edge's
    /// original params during a move's guided redraw (fix ①).
    context: RouteContext,
    /// True while a move's redraw queue drains, so per-finish `history.record` is
    /// skipped — the whole move stays one compound undo unit (fix ③).
    suppress_record: bool,
    /// Edges torn by a move, awaiting hand-redraw (fix ①/③); the front item's params
    /// are mirrored into `context`.
    redraw_queue: Vec<RedrawItem>,
}

/// What params a finished route adopts. `Fresh` = a brand-new edge (FSM defaults);
/// `MoveRedraw` = redrawing a relocated edge, carrying its ORIGINAL params so a moved
/// plastic/weighted/mod edge is not silently degraded to a default edge (fix ①, §4.2).
#[derive(Default)]
enum RouteContext {
    #[default]
    Fresh,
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

/// One edge the player must hand-redraw after a move; `from`/`to` are the endpoints
/// (the moved end already swapped to the destination), `params` the original edge's.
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

// ── Cameras: 2D build surface + 3D read-only cube, same screen (§1/§5.3) ──────

/// The left 2D top-down orthographic build surface — owns picking + pan/zoom.
#[derive(Component)]
struct TwoDCamera;

/// The right read-only 3D orbit camera.
#[derive(Component)]
struct ThreeDCamera;

/// Split fraction: the 2D viewport takes this fraction of the window width, the 3D
/// viewport the rest (§5.3 — divider is draggable via `drag_divider`).
#[derive(Resource)]
struct Split {
    frac: f32,
}
impl Default for Split {
    fn default() -> Self {
        Self { frac: 0.6 }
    }
}

/// True while the user is dragging the 2D|3D divider (so `pointer_interaction` ignores
/// that drag).
#[derive(Resource, Default)]
struct DividerDrag(bool);

/// One-shot request to frame BOTH cameras on the current content (set by the Fit
/// button, the `F` key, on load, on layer change). Consumed by `apply_fit`.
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

/// A transient, NON-BLOCKING notification (§4.2.1): an edit with connected consequences
/// (cascade-delete tearing N edges, mod→non-mod kind demotion dropping plastic edges)
/// pops one of these — never a modal confirm. Carries an Undo affordance and ages out on
/// a timer. View/test state: never enters the undo stack (§5.2).
#[derive(Resource, Default)]
struct Toast {
    message: Option<String>,
    ttl: f32,
}
impl Toast {
    const SHOW_SECS: f32 = 6.0;
    fn show(&mut self, msg: impl Into<String>) {
        self.message = Some(msg.into());
        self.ttl = Self::SHOW_SECS;
    }
    fn clear(&mut self) {
        self.message = None;
        self.ttl = 0.0;
    }
}

/// Undo one circuit edit: pop the latest snapshot, push the current state to redo, and
/// resync sim + cost. Returns false if the undo stack was empty. Shared by the file bar
/// and the undo-toast so both paths stay identical (§5.2 one-unit-per-edit).
fn apply_undo(
    history: &mut History,
    grid: &mut Grid,
    routes: &mut Routes,
    sim: &mut Sim,
    cost: &mut CostReadout,
) -> bool {
    let Some(prev) = history.undo.pop() else {
        return false;
    };
    history.redo.push(capture(grid, routes));
    restore(&prev, grid, routes);
    sim.recompile(grid, routes);
    refresh_cost(grid, routes, cost);
    true
}

/// `Ctrl+Z` = undo, `Ctrl+Shift+Z` or `Ctrl+Y` = redo. Sits OUTSIDE `keymap` because
/// §5.1 owns single-key bindings and `Key` has no modifier dimension — adding chord
/// support would mean a wider refactor than this drift-bug fix warrants. Both branches
/// route through the shared `apply_undo`/`apply_redo` helpers so the file-bar buttons,
/// the undo-toast, and the keyboard stay one code path. Gated off while a wire chain
/// is in progress to avoid undoing the grid/routes underneath a live routing FSM
/// (Esc the chain first, then undo).
fn handle_undo_redo(
    keys: Res<ButtonInput<KeyCode>>,
    mut history: ResMut<History>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut sim: ResMut<Sim>,
    mut cost: ResMut<CostReadout>,
    routing: Res<Routing>,
) {
    if routing.fsm.is_routing() {
        return;
    }
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    if !ctrl {
        return;
    }
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if keys.just_pressed(KeyCode::KeyZ) {
        if shift {
            apply_redo(&mut history, &mut grid.0, &mut routes.0, &mut sim, &mut cost);
        } else {
            apply_undo(&mut history, &mut grid.0, &mut routes.0, &mut sim, &mut cost);
        }
    } else if keys.just_pressed(KeyCode::KeyY) {
        apply_redo(&mut history, &mut grid.0, &mut routes.0, &mut sim, &mut cost);
    }
}

/// Redo: the mirror of [`apply_undo`].
fn apply_redo(
    history: &mut History,
    grid: &mut Grid,
    routes: &mut Routes,
    sim: &mut Sim,
    cost: &mut CostReadout,
) -> bool {
    let Some(next) = history.redo.pop() else {
        return false;
    };
    history.undo.push(capture(grid, routes));
    restore(&next, grid, routes);
    sim.recompile(grid, routes);
    refresh_cost(grid, routes, cost);
    true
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
        .init_gizmo_group::<WireGizmos>()
        .init_resource::<EditState>()
        .init_resource::<Routing>()
        .init_resource::<Rack>()
        .init_resource::<Pointer>()
        .init_resource::<Split>()
        .init_resource::<DividerDrag>()
        .init_resource::<InputOverride>()
        .init_resource::<NodeHistory>()
        .init_resource::<CostReadout>()
        .init_resource::<History>()
        .init_resource::<Toast>()
        .init_resource::<PendingFit>()
        .add_systems(Startup, (build_scene, spawn_cameras_and_light, configure_gizmos, apply_scale_override))
        // Both cameras live at once (no mode): frame content, split the window into the
        // 2D|3D viewports, gate orbit input to the 3D side, drive the 2D pan/zoom.
        .add_systems(
            Update,
            (apply_fit, layout_viewports, panorbit_gate, edit_pan_zoom),
        )
        .add_systems(
            Update,
            (
                handle_keys,
                drag_divider,
                pointer_interaction.run_if(not_dragging_divider),
                advance_sim,
                record_history,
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
                draw_hover,
                draw_live_route,
                draw_overridden_sensors,
                draw_cursor_cell,
                draw_selection,
                draw_wire_source,
                draw_move_ghost,
            ),
        )
        // egui panels run before the world pick AND before edit_pan_zoom, so the
        // pointer-over-panel gate (`wants_pointer_input`) reads fresh state.
        .add_systems(
            Update,
            (
                ui_top_bar,
                ui_file_bar,
                ui_left_panel,
                ui_inspector,
                ui_input_override,
                ui_waveform,
                ui_toast,
                ui_cursor_readout,
            )
                .before(pointer_interaction)
                .before(edit_pan_zoom),
        )
        .add_systems(Update, handle_delete_key)
        .add_systems(Update, handle_undo_redo)
        .run();
}

// ── Scene setup ───────────────────────────────────────────────────────────────

/// Coords occupied by fixed I/O pins — front-end consults this to make pins
/// non-deletable / non-movable / reject-drop (§4.2.2). Populated by `build_scene`.
#[derive(Resource)]
struct FixedPins(grid_workshop::build_ui::fixture::FixedPinSet);

fn build_scene(mut commands: Commands, mut grid: ResMut<GridRes>, mut routes: ResMut<RoutesRes>) {
    // Whole-ant integration fixture: 20 fixed I/O pins, no edges (the player wires
    // free tissue between them). Replaces the old hand-built demo circuit. (§4.2.2①)
    let fixed_pins = grid_workshop::build_ui::fixture::build_whole_ant(&mut grid.0, &mut routes.0);

    let topo = EvalTopology::compile(&grid.0, &routes.0);
    let state = EvalState::new(&topo);
    let cost = routes.0.organ_static(&grid.0);
    info!(
        "eval_viewer ready (2D|3D same-screen §1, MODELESS §2). Keys: Space play/pause | S step | F fit | [ ] layer | 1/2/3 swatch.\n\
         LEFT = 2D build surface (always editable): neuron RIM press = start a wire (click-chain: click empties to anchor, R flip, Backspace retract, Esc cancel, click a target neuron/pin to finish).\n\
         Neuron BODY: click = select, drag = move. Drag a rack swatch onto the grid = place / swap; drop a neuron on trash = delete.\n\
         RIGHT = 3D read-only cube (orbit/zoom there). Drag the middle divider to resize. 2D mouse: right-drag pan, scroll zoom.\n\
         egui bar: Save/Load (rough json) · Undo/Redo · Fit.\n\
         COST volume={:.0} um3  membrane={:.0} um2  static={:.0} pJ/s",
        cost.total_volume_um3, cost.total_membrane_um2, cost.total_static_pj_s
    );
    commands.insert_resource(PendingFit(true)); // frame both cameras on the first frame
    commands.insert_resource(InputOverride(vec![1.0; topo.sensor_count]));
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

/// Wires thick (so they read), everything else thin (so the lattice/outlines don't
/// clutter the neurons). The global-width attempt thickened everything and buried the
/// neurons; this scopes the weight to the `WireGizmos` group only.
fn configure_gizmos(mut store: ResMut<GizmoConfigStore>) {
    store.config_mut::<DefaultGizmoConfigGroup>().0.line_width = 1.5; // lattice/outlines/hover
    store.config_mut::<WireGizmos>().0.line_width = 4.0; // committed struts + live preview
}

/// Dev-only: force a fake window scale factor via `UMWELT_SCALE_OVERRIDE` env var
/// (e.g. `UMWELT_SCALE_OVERRIDE=1.5`). Use to exercise the HiDPI picking code path
/// without changing Windows display scaling. Unset = system default, unchanged.
fn apply_scale_override(mut windows: Query<&mut Window, With<PrimaryWindow>>) {
    let Ok(val) = std::env::var("UMWELT_SCALE_OVERRIDE") else { return };
    let Ok(sf) = val.parse::<f32>() else {
        warn!("[scale-override] UMWELT_SCALE_OVERRIDE={val:?} not a number — ignored");
        return;
    };
    if let Ok(mut window) = windows.get_single_mut() {
        window.resolution.set_scale_factor_override(Some(sf));
        info!("[scale-override] forced scale_factor = {sf}");
    }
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
    over: Res<InputOverride>,
) {
    // Every key goes through the pure §5.1 table (`build_ui::keymap`) — one decision
    // site, machine-tested, no per-system drift. This system executes only the GLOBAL
    // actions; the routing-context actions (ElbowFlip / AnchorBack / Cancel) are owned
    // by `pointer_interaction`, which holds the FSM. `Via` is parked (E1-step2): during
    // routing `[`/`]` becomes a logged no-op here instead of drifting the view layer.
    let routing_active = routing.fsm.is_routing();
    for keycode in keys.get_just_pressed() {
        let Some(key) = to_keymap_key(*keycode) else {
            continue;
        };
        match keymap::resolve(key, routing_active) {
            KeyAction::PlayPause => {
                sim.playing = !sim.playing;
                info!(
                    "[Space] {} @ tick {}",
                    if sim.playing { "play" } else { "pause" },
                    sim.state.tick
                );
            }
            KeyAction::Step => {
                sim.step(&over.0);
                info!("[S] step -> tick {}", sim.state.tick);
            }
            KeyAction::Fit => {
                pending_fit.0 = true;
                info!("[F] fit");
            }
            KeyAction::ViewLayer(d) => {
                edit.layer += d;
                pending_fit.0 = true; // new layer plane → reframe
                info!("[{}] view layer = {}", if d > 0 { "]" } else { "[" }, edit.layer);
            }
            KeyAction::Via(d) => {
                // Executor parked (E1-step2: via single-step + view-follows-head). A
                // no-op beats today's wrong "view layer drifts mid-chain" (§5.1 类 2).
                info!("[{}] via (parked) — no-op during routing", if d > 0 { "]" } else { "[" });
            }
            KeyAction::PickSwatch(kind) => {
                edit.place_kind = kind;
                info!("[1-3] swatch = {:?}", kind);
            }
            // Routing-context / unbound: owned elsewhere or no live binding here.
            KeyAction::ElbowFlip
            | KeyAction::AnchorBack
            | KeyAction::Cancel
            | KeyAction::None => {}
        }
    }
}

/// Map a Bevy `KeyCode` to the §5.1 keymap's `Key`, or `None` for any unbound key.
fn to_keymap_key(code: KeyCode) -> Option<Key> {
    Some(match code {
        KeyCode::Space => Key::Space,
        KeyCode::KeyS => Key::S,
        KeyCode::KeyF => Key::F,
        KeyCode::Escape => Key::Esc,
        KeyCode::BracketLeft => Key::BracketLeft,
        KeyCode::BracketRight => Key::BracketRight,
        KeyCode::KeyR => Key::R,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Digit1 => Key::Digit1,
        KeyCode::Digit2 => Key::Digit2,
        KeyCode::Digit3 => Key::Digit3,
        _ => return None,
    })
}

/// Split the window into the 2D (left) and 3D (right) viewports each frame, by the
/// `Split` fraction (physical px). Disjoint rects so each camera owns its half.
fn layout_viewports(
    windows: Query<&Window>,
    split: Res<Split>,
    mut twod: Query<&mut Camera, (With<TwoDCamera>, Without<ThreeDCamera>)>,
    mut threed: Query<&mut Camera, (With<ThreeDCamera>, Without<TwoDCamera>)>,
) {
    let Ok(window) = windows.get_single() else {
        return;
    };
    let (w, h) = (window.physical_width(), window.physical_height());
    // Degenerate surface (minimized / mid-resize): the render target can drop to ~1x1
    // for a frame while a stale, full-size viewport scissor is still set — wgpu rejects
    // an out-of-bounds scissor and hard-panics. Below 2px on either axis, clear both
    // viewports so the cameras fall back to the full (tiny) target until the window
    // recovers. This also sidesteps the `clamp(1, w-1)` panic when `w == 1`.
    if w < 2 || h < 2 {
        if let Ok(mut cam) = twod.get_single_mut() {
            cam.viewport = None;
        }
        if let Ok(mut cam) = threed.get_single_mut() {
            cam.viewport = None;
        }
        return;
    }
    // Defensive clamp (drag_divider already bounds frac): keep both halves ≥ 1px so
    // neither viewport size can reach zero.
    let frac = split.frac.clamp(0.01, 0.99);
    let sx = ((w as f32 * frac) as u32).clamp(1, w - 1);
    if let Ok(mut cam) = twod.get_single_mut() {
        cam.viewport = Some(Viewport {
            physical_position: UVec2::new(0, 0),
            physical_size: UVec2::new(sx, h),
            ..default()
        });
    }
    if let Ok(mut cam) = threed.get_single_mut() {
        cam.viewport = Some(Viewport {
            physical_position: UVec2::new(sx, 0),
            physical_size: UVec2::new(w - sx, h),
            ..default()
        });
    }
}

/// Orbit input is live only when the cursor is over the 3D (right) viewport and not
/// over egui — so dragging on the 2D side never orbits the cube.
fn panorbit_gate(
    windows: Query<&Window>,
    split: Res<Split>,
    mut threed: Query<&mut PanOrbitCamera, With<ThreeDCamera>>,
    mut contexts: EguiContexts,
) {
    let over_egui = contexts.ctx_mut().wants_pointer_input();
    let in_3d = windows
        .get_single()
        .ok()
        .and_then(|w| w.cursor_position().map(|c| (c.x, w.width())))
        .map(|(cx, ww)| cx >= ww * split.frac)
        .unwrap_or(false);
    if let Ok(mut pan) = threed.get_single_mut() {
        pan.enabled = in_3d && !over_egui;
    }
}

/// Run condition: skip `pointer_interaction` while the divider is being dragged.
fn not_dragging_divider(dragging: Res<DividerDrag>) -> bool {
    !dragging.0
}

/// Drag the 2D|3D divider: pressing within ~8px of the split line starts a drag that
/// tracks the cursor (clamped 0.2–0.85). `pointer_interaction` skips while this is on.
fn drag_divider(
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    mut split: ResMut<Split>,
    mut dragging: ResMut<DividerDrag>,
    mut contexts: EguiContexts,
) {
    let over_egui = contexts.ctx_mut().wants_pointer_input();
    let Some((cx, ww)) = windows
        .get_single()
        .ok()
        .and_then(|w| w.cursor_position().map(|c| (c.x, w.width())))
    else {
        return;
    };
    if !mouse.pressed(MouseButton::Left) {
        dragging.0 = false;
    } else if mouse.just_pressed(MouseButton::Left)
        && !over_egui
        && (cx - ww * split.frac).abs() < 8.0
    {
        dragging.0 = true;
    }
    if dragging.0 {
        split.frac = (cx / ww.max(1.0)).clamp(0.2, 0.85);
    }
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

/// Frame BOTH cameras on the current content (or the origin when empty): the 2D camera
/// top-down ortho over the current layer, the 3D camera's orbit focus + radius over all
/// content. Consumes a `PendingFit`. (Disjoint marker queries, no conflict.)
fn apply_fit(
    mut pending: ResMut<PendingFit>,
    edit: Res<EditState>,
    grid: Res<GridRes>,
    mut twod: Query<(&mut Transform, &mut Projection), With<TwoDCamera>>,
    mut threed: Query<&mut PanOrbitCamera, With<ThreeDCamera>>,
) {
    if !pending.0 {
        return;
    }
    pending.0 = false;
    if let Ok((mut tf, mut proj)) = twod.get_single_mut() {
        let plane_y = edit.layer as f32 * LAYER_PITCH;
        let (min, max) = content_bounds(&grid.0, Some(edit.layer))
            .unwrap_or((Vec3::new(-3.0, plane_y, -3.0), Vec3::new(3.0, plane_y, 3.0)));
        let center = (min + max) * 0.5;
        let span = (max - min).max(Vec3::splat(2.0));
        *tf = Transform::from_xyz(center.x, plane_y + 100.0, center.z)
            .looking_at(Vec3::new(center.x, plane_y, center.z), Vec3::Z);
        *proj = Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical {
                viewport_height: (span.x.max(span.z) + 4.0).max(6.0),
            },
            ..OrthographicProjection::default_3d()
        });
    }
    if let Ok(mut pan) = threed.get_single_mut() {
        let (min, max) =
            content_bounds(&grid.0, None).unwrap_or((Vec3::splat(-3.0), Vec3::splat(3.0)));
        let center = (min + max) * 0.5;
        let radius = (max - min).length().max(4.0) + 4.0;
        pan.focus = center;
        pan.target_focus = center;
        pan.radius = Some(radius);
        pan.target_radius = radius;
        pan.force_update = true; // current==target → force the rewrite now
    }
}

/// 2D build-surface camera control: right-drag pans across the layer plane, scroll
/// zooms the ortho scale. Active only when the cursor is over the 2D viewport and not
/// over egui (the 3D side is PanOrbitCamera's). Left is untouched so picking owns it.
fn edit_pan_zoom(
    split: Res<Split>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut motion: EventReader<MouseMotion>,
    mut wheel: EventReader<MouseWheel>,
    windows: Query<&Window>,
    mut cam_q: Query<(&mut Transform, &mut Projection), With<TwoDCamera>>,
    mut contexts: EguiContexts,
) {
    let over_egui = contexts.ctx_mut().wants_pointer_input();
    let in_2d = windows
        .get_single()
        .ok()
        .and_then(|w| w.cursor_position().map(|c| (c.x, w.width())))
        .map(|(cx, ww)| cx < ww * split.frac)
        .unwrap_or(false);
    if over_egui || !in_2d {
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
        tf.translation.x += pan_delta.x * k;
        tf.translation.z += pan_delta.y * k;
    }
}

// ── Modeless pointer dispatch (§2: press-target × gesture) ─────────────────────

/// The single modeless interaction system (§2). No tools: what happens is decided by
/// WHERE the press landed (neuron rim vs body, wire, empty, rack swatch) × the GESTURE
/// (click vs drag). Subsumes the old per-tool handler and the Phase-C routing driver.
///
/// - neuron RIM press → start a wire (ROUTING grab, §3 click-chain; §8-A hitbox A).
/// - neuron BODY click → select · BODY drag → move (relocate+redraw is D3; here gated+logged).
/// - wire click → select edge · empty click → deselect.
/// - rack swatch drag → drop: place on empty / `swap_action` in place / reject on a pin.
/// - drop on the trash slot → delete (cascades). While a wire is in progress, clicks
///   drive the chain and everything else is inert (§3).
#[allow(clippy::too_many_arguments)]
fn pointer_interaction(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    cam_q: Query<(&Camera, &GlobalTransform), With<TwoDCamera>>,
    // `split` + `fixed` bundled into ONE tuple param so we stay under Bevy's 16-param
    // limit while adding `toast`; the bindings are unchanged in the body.
    (split, fixed): (Res<Split>, Res<FixedPins>),
    mut edit: ResMut<EditState>,
    mut routing: ResMut<Routing>,
    mut rack: ResMut<Rack>,
    mut pointer: ResMut<Pointer>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut sim: ResMut<Sim>,
    mut cost: ResMut<CostReadout>,
    mut history: ResMut<History>,
    mut toast: ResMut<Toast>,
    mut contexts: EguiContexts,
) {
    let over_egui = contexts.ctx_mut().wants_pointer_input();
    let sf = split.frac;

    // (Divider-drag frames are skipped via the `not_dragging_divider` run condition.)

    // Hover (drives draw_hover's rim hint): the neuron under the cursor on the 2D side.
    let resolved = if over_egui {
        None
    } else {
        cursor_cell(&windows, &cam_q, edit.layer, sf)
    };
    edit.cursor_cell = resolved;
    edit.hover = resolved.filter(|&c| matches!(grid.0.get(c), CellContents::Neuron(_)));

    // Move-redraw abandon: Esc clears the remaining guided-redraw queue. The move stays
    // ONE undo unit (Undo restores the whole pre-move circuit), so abandoning mid-queue
    // is safe; the un-redrawn edges are simply gone.
    if !routing.redraw_queue.is_empty() && keys.just_pressed(KeyCode::Escape) {
        let n = routing.redraw_queue.len();
        routing.redraw_queue.clear();
        routing.suppress_record = false;
        routing.context = RouteContext::Fresh;
        routing.fsm.cancel();
        warn!("[move] redraw abandoned — {} edge(s) not redrawn (Undo to restore the move)", n);
        return;
    }

    // ── 1. Wire in progress: clicks drive the chain (§3 click-chain) ──
    if routing.fsm.is_routing() {
        if keys.just_pressed(KeyCode::KeyR) {
            routing.fsm.flip();
            info!("[wire] flip elbow");
        }
        if keys.just_pressed(KeyCode::Backspace) {
            routing.fsm.backspace();
            info!("[wire] backspace");
        }
        if keys.just_pressed(KeyCode::Escape) {
            routing.fsm.cancel();
            info!("[wire] cancel");
        }
        if mouse.just_pressed(MouseButton::Left) && !over_egui {
            if let Some(cell) = cursor_cell(&windows, &cam_q, edit.layer, sf) {
                let on_neuron = matches!(grid.0.get(cell), CellContents::Neuron(_));
                let source = routing.fsm.chain()[0];
                if on_neuron && cell != source {
                    // Snapshot params BEFORE the mutable finish() borrow (fix ① seam).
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
                                    ops.place_edge(
                                        tree,
                                        params.d,
                                        params.weight,
                                        params.plastic,
                                        params.mod_source,
                                    )
                                };
                                match ok {
                                    Ok(_) => {
                                        info!("[wire] edge {:?} → {:?} placed", source, cell);
                                        sim.recompile(&grid.0, &routes.0);
                                        refresh_cost(&grid.0, &routes.0, &mut cost);
                                        // Guided move-redraw advance (fix ①/③): consume the
                                        // item whose params we just used, then arm the next
                                        // edge or close the move as ONE undo unit.
                                        if !routing.redraw_queue.is_empty() {
                                            routing.redraw_queue.remove(0);
                                            let next = routing
                                                .redraw_queue
                                                .first()
                                                .map(|it| (it.params.clone(), it.from, it.to));
                                            match next {
                                                Some((p, nf, nt)) => {
                                                    routing.context = RouteContext::MoveRedraw(p);
                                                    info!("[move] redraw next: {:?} → {:?}", nf, nt);
                                                }
                                                None => {
                                                    routing.suppress_record = false;
                                                    routing.context = RouteContext::Fresh;
                                                    info!("[move] redraw complete — the whole move is one undo unit");
                                                }
                                            }
                                        }
                                    }
                                    Err(e) => warn!("[wire] place_edge error: {:?}", e),
                                }
                            }
                            Err(e) => warn!("[wire] bad path: {:?}", e),
                        },
                        None => warn!("[wire] blocked finish to {:?} — still routing", cell),
                    }
                } else if on_neuron {
                    warn!("[wire] that's the source — pick a different target or Esc");
                } else if !routing.fsm.commit_anchor(cell, &grid.0, &routes.0) {
                    warn!("[wire] anchor at {:?} blocked", cell);
                }
            }
        }
        pointer.press = None;
        return;
    }

    // ── 2. Idle: record a world press; dispatch on release (click vs drag) ──
    if mouse.just_pressed(MouseButton::Left) && !over_egui {
        if let Some((cell, frac)) = cursor_cell_frac(&windows, &cam_q, edit.layer, sf) {
            let screen = cursor_screen(&windows).unwrap_or(Vec2::ZERO);
            match grid.0.get(cell) {
                CellContents::Neuron(_) => {
                    if hit_region(frac.x, frac.y, DEFAULT_INNER_FRAC) == HitRegion::Rim {
                        routing.fsm.grab(cell); // rim = wire-stub → start a wire now
                        info!("[wire] grab from {:?} (rim)", cell);
                        pointer.press = None;
                    } else {
                        pointer.press = Some(Press { screen, target: PressTarget::Body(cell) });
                    }
                }
                _ => {
                    let target = routes
                        .0
                        .edge_at_wire_cell(cell)
                        .map(PressTarget::Edge)
                        .unwrap_or(PressTarget::Empty);
                    pointer.press = Some(Press { screen, target });
                }
            }
        }
    }

    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let press = pointer.press.take();
    let release_cell = cursor_cell(&windows, &cam_q, edit.layer, sf);
    let release_screen = cursor_screen(&windows);

    // ── §5.2 move = ONE undo unit: seal the guided-redraw seam. Between redraw items the
    //    FSM is Idle (not routing), so a stray release here (rack drop / trash / a NEW
    //    body-move) would either split the move's single snapshot or overwrite the pending
    //    redraw_queue. While a queue is pending, the only valid actions are continue-redraw
    //    (rim-grab, handled in the press branch) and Esc-abandon (handled at the top); block
    //    every other mutating gesture.
    if !routing.redraw_queue.is_empty() {
        rack.armed = None; // discard any swatch grabbed mid-redraw
        warn!("[move] finish the guided redraw (rim-press the next source) or Esc to abandon");
        return;
    }

    // ── 2a. Rack swatch drop. egui captures the pointer for the whole swatch drag, so
    //        `over_egui` stays true — resolve on release by the armed flag, not the gate.
    if let Some(kind) = rack.armed.take() {
        if let (Some(rs), Some(tr)) = (release_screen, rack.trash_rect) {
            if tr.contains(egui::pos2(rs.x, rs.y)) {
                info!("[rack] swatch on trash — nothing to delete");
                return;
            }
        }
        let Some(cell) = release_cell else {
            return;
        };
        if let CellContents::Neuron(old) = grid.0.get(cell) {
            match swap_action(old, kind, fixed.0.contains(cell)) {
                SwapAction::RejectFixedPin => {
                    warn!("[rack] {:?} is a fixed I/O pin — not overwritable", cell)
                }
                SwapAction::InPlace => {
                    history.record(&grid.0, &routes.0);
                    let r = {
                        let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                        ops.replace_kind(cell, kind)
                    };
                    match r {
                        Ok(impact) => {
                            info!("[rack] {:?} → {:?} @ {:?} (impact {:?})", old, kind, cell, impact);
                            sim.recompile(&grid.0, &routes.0);
                            refresh_cost(&grid.0, &routes.0, &mut cost);
                            // §4.2.1: mod→non-mod demotes its dependent plastic edges to
                            // fixed — a connected consequence → non-blocking undo-toast.
                            let demoted = impact.demoted_plastic.len();
                            if demoted > 0 {
                                toast.show(format!(
                                    "{old:?}→{kind:?}: {demoted} plastic edge(s) demoted to fixed — Undo to restore"
                                ));
                            }
                        }
                        Err(e) => warn!("[rack] replace_kind error: {:?}", e),
                    }
                }
            }
        } else if routes.0.edge_at_wire_cell(cell).is_some() {
            warn!("[rack] {:?} has a wire — can't place there", cell);
        } else {
            history.record(&grid.0, &routes.0);
            let r = {
                let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                ops.place_neuron(cell, kind)
            };
            match r {
                Ok(_) => {
                    info!("[rack] placed {:?} @ {:?}", kind, cell);
                    sim.recompile(&grid.0, &routes.0);
                    refresh_cost(&grid.0, &routes.0, &mut cost);
                }
                Err(e) => warn!("[rack] place error @ {:?}: {:?}", cell, e),
            }
        }
        return;
    }

    // ── 2b. World press → click vs drag ──
    let Some(press) = press else {
        return;
    };
    let moved = match release_screen {
        Some(r) => (r - press.screen).length() > DRAG_PX,
        None => false,
    };
    match press.target {
        PressTarget::Body(src) => {
            if !matches!(grid.0.get(src), CellContents::Neuron(_)) {
                return; // moved/deleted out from under us
            }
            if moved {
                // Drop on the trash slot → delete the neuron (its edges cascade away).
                // egui owns the pointer over the trash button, so test the screen rect,
                // not a grid cell (mirrors the rack-swatch path). §4.2.1 cascade → toast.
                if let (Some(rs), Some(tr)) = (release_screen, rack.trash_rect) {
                    if tr.contains(egui::pos2(rs.x, rs.y)) {
                        if fixed.0.contains(src) {
                            warn!("[trash] {:?} is a fixed I/O pin — not deletable (§4.2.2)", src);
                        } else {
                            history.record(&grid.0, &routes.0);
                            let r = {
                                let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                                ops.remove_neuron(src)
                            };
                            match r {
                                Ok(impact) => {
                                    let n = impact.removed_edges.len();
                                    if edit.selected == Some(Selection::Neuron(src)) {
                                        edit.selected = None;
                                    }
                                    sim.recompile(&grid.0, &routes.0);
                                    refresh_cost(&grid.0, &routes.0, &mut cost);
                                    info!("[trash] deleted {:?} (+{} edge(s) cascaded)", src, n);
                                    if n > 0 {
                                        toast.show(format!(
                                            "Deleted neuron + {n} edge(s) cascaded — Undo to restore"
                                        ));
                                    }
                                }
                                Err(e) => warn!("[trash] delete {:?} failed: {:?}", src, e),
                            }
                        }
                        return;
                    }
                }
                // body drag = move (model B, §4.2): relocate + GUIDED hand-redraw with the
                // original params preserved (fix ①), all one undo unit (fix ③). Pins are
                // immovable (§4.2.2④); free tissue needs the movability gate.
                if fixed.0.contains(src) {
                    warn!("[move] {:?} is a fixed I/O pin — connectable, not movable", src);
                    toast.show("Fixed pin — connectable, not movable");
                } else if let Some(reason) = movability_reason(&routes.0, src) {
                    warn!("[move] {:?} not movable: {}", src, reason);
                    toast.show(format!("Not movable: {reason} — delete & rebuild"));
                } else if let Some(dest) = release_cell {
                    let dest_free = matches!(grid.0.get(dest), CellContents::Empty)
                        && routes.0.edge_at_wire_cell(dest).is_none();
                    let CellContents::Neuron(kind) = grid.0.get(src) else {
                        return;
                    };
                    if dest == src {
                        // dropped on itself — no move
                    } else if !dest_free {
                        warn!("[move] destination {:?} not free — drop on an empty cell", dest);
                    } else {
                        // (a) Capture ORIGINAL params per incident edge (fix ①), with the
                        // moved end swapped to `dest`. A movable neuron has only single-leaf
                        // non-plastic edges, so plastic/mod are false/None today — we carry
                        // them anyway so the seam stays correct if movability loosens.
                        let mut items: Vec<RedrawItem> = Vec::new();
                        for &eid in routes.0.edges_at_endpoint(src) {
                            let edge = routes.0.get(eid).expect("endpoint edge exists");
                            let root = edge.tree.root();
                            let leaf = edge.tree.leaves().next().expect("movable => single leaf").1;
                            let src_is_root = root == src;
                            let other = if src_is_root { leaf } else { root };
                            let (from, to) = if src_is_root { (dest, other) } else { (other, dest) };
                            items.push(RedrawItem {
                                from,
                                to,
                                params: EdgeParams {
                                    d: edge.thickness_d,
                                    weight: edge.weight,
                                    plastic: edge.plastic,
                                    mod_source: edge.mod_source,
                                },
                            });
                        }
                        // (b) Open the compound undo unit (fix ③): one snapshot for the
                        // whole move; suppress per-finish records while the queue drains.
                        history.record(&grid.0, &routes.0);
                        routing.suppress_record = true;
                        // (c) Relocate (its edges cascade away).
                        let mut relocate_err: Option<String> = None;
                        {
                            let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                            if let Err(e) = ops.remove_neuron(src) {
                                relocate_err = Some(format!("remove: {e:?}"));
                            } else if let Err(e) = ops.place_neuron(dest, kind) {
                                relocate_err = Some(format!("place: {e:?}"));
                            }
                        }
                        if let Some(msg) = relocate_err {
                            warn!("[move] relocate {:?}→{:?} failed: {}", src, dest, msg);
                            routing.suppress_record = false;
                            return;
                        }
                        sim.recompile(&grid.0, &routes.0);
                        refresh_cost(&grid.0, &routes.0, &mut cost);
                        // (d) Load the guided-redraw queue + arm the first edge's params.
                        let n = items.len();
                        routing.redraw_queue = items;
                        let first = routing
                            .redraw_queue
                            .first()
                            .map(|it| (it.params.clone(), it.from, it.to));
                        match first {
                            Some((p, ff, ft)) => {
                                routing.context = RouteContext::MoveRedraw(p);
                                info!(
                                    "[move] {:?}→{:?}; redraw {} edge(s) by hand — first {:?}→{:?} (rim-press to draw, Esc to abandon)",
                                    src, dest, n, ff, ft
                                );
                            }
                            None => {
                                // (e) No edges → close the unit immediately.
                                routing.suppress_record = false;
                                routing.context = RouteContext::Fresh;
                                info!("[move] {:?}→{:?} (no edges) — one undo unit", src, dest);
                            }
                        }
                    }
                } else {
                    warn!("[move] dropped off-grid — move cancelled");
                }
            } else {
                edit.selected = Some(Selection::Neuron(src));
                info!("[select] neuron {:?}", src);
            }
        }
        PressTarget::Edge(eid) => {
            if !moved {
                edit.selected = Some(Selection::Edge(eid));
                info!("[select] edge {:?}", eid);
            }
        }
        PressTarget::Empty => {
            if !moved {
                edit.selected = None;
                info!("[select] cleared");
            }
        }
    }
}

/// The window's cursor position in logical px (≈ egui points), or `None`.
fn cursor_screen(windows: &Query<&Window>) -> Option<Vec2> {
    windows.get_single().ok().and_then(|w| w.cursor_position())
}

/// Raycast the cursor onto the current layer's plane and return the cell PLUS the
/// in-cell fractional offset from the cell center, each component in `[-0.5, 0.5]`
/// (cell edges at ±0.5). The fraction feeds `hit_region` for the body/rim split (§8-A).
/// `None` when there's no window/cursor/camera or the ray misses the plane.
fn cursor_cell_frac(
    windows: &Query<&Window>,
    cam_q: &Query<(&Camera, &GlobalTransform), With<TwoDCamera>>,
    layer: i32,
    split_frac: f32,
) -> Option<(CellCoord, Vec2)> {
    let window = windows.get_single().ok()?;
    let cursor = window.cursor_position()?;
    if cursor.x >= window.width() * split_frac {
        return None; // cursor is over the 3D viewport, not the 2D build surface
    }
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
    let gx = p.x / CELL_PITCH;
    let gy = p.z / CELL_PITCH;
    let (cx, cy) = (gx.round(), gy.round());
    Some((CellCoord::new(layer, cx as i32, cy as i32), Vec2::new(gx - cx, gy - cy)))
}

/// Cell under the cursor on the current layer (snap only; drops the fraction).
fn cursor_cell(
    windows: &Query<&Window>,
    cam_q: &Query<(&Camera, &GlobalTransform), With<TwoDCamera>>,
    layer: i32,
    split_frac: f32,
) -> Option<CellCoord> {
    cursor_cell_frac(windows, cam_q, layer, split_frac).map(|(c, _)| c)
}

/// Render the in-progress route: the committed chain (dim) + the live segment from the
/// last anchor to the cursor, WHITE if clear / RED if blocked (§3④, a visible refusal,
/// not a silent no-op). `live_segment` is `&mut self` (it caches the resolved elbow
/// orientation for hysteresis), so this takes `ResMut<Routing>`. Edit mode only.
fn draw_live_route(
    edit: Res<EditState>,
    split: Res<Split>,
    mut routing: ResMut<Routing>,
    windows: Query<&Window>,
    cam_q: Query<(&Camera, &GlobalTransform), With<TwoDCamera>>,
    grid: Res<GridRes>,
    routes: Res<RoutesRes>,
    mut gizmos: Gizmos<WireGizmos>,
) {
    if !routing.fsm.is_routing() {
        return;
    }
    // Committed chain (dim white) — clone first: live_segment borrows `routing` mutably.
    let chain: Vec<CellCoord> = routing.fsm.chain().to_vec();
    if chain.len() >= 2 {
        gizmos.linestrip(strut_polyline(&chain), Color::srgba(0.8, 0.8, 0.8, 0.6));
    }
    let Some(cursor) = cursor_cell(&windows, &cam_q, edit.layer, split.frac) else {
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

fn advance_sim(mut sim: ResMut<Sim>, over: Res<InputOverride>) {
    if sim.playing {
        sim.step(&over.0); // one tick per frame ≈ real time (dt = 1/60)
    }
}

/// Push one sample per node into the display ring whenever the sim tick advances; reset
/// the rings on a topology change or a tick rewind (reset/recompile). One sample per
/// tick (nothing while paused).
fn record_history(sim: Res<Sim>, mut hist: ResMut<NodeHistory>) {
    use std::collections::VecDeque;
    let (nc, tick) = (sim.topo.node_count, sim.state.tick);
    if hist.node_count != nc || tick < hist.last_tick {
        hist.traces = vec![VecDeque::with_capacity(WAVE_N); nc];
        hist.node_count = nc;
        hist.last_tick = tick;
        // fall through to record the first sample of the new topology
    } else if tick == hist.last_tick {
        return; // no new tick → no sample
    }
    hist.last_tick = tick;
    for i in 0..nc {
        let t = &mut hist.traces[i];
        if t.len() == WAVE_N {
            t.pop_front();
        }
        t.push_back(sim.state.output[i].clamp(0.0, 1.0));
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
fn draw_struts(routes: Res<RoutesRes>, grid: Res<GridRes>, mut gizmos: Gizmos<WireGizmos>) {
    for (_eid, edge) in routes.0.edges() {
        let cells = edge.tree.cells();
        if cells.len() < 2 {
            continue;
        }
        let base = match grid.0.get(edge.tree.root()) {
            CellContents::Neuron(k) => kind_color_bevy(k),
            _ => Color::srgb(0.8, 0.8, 0.85),
        };
        // Lighten toward white so a committed edge reads on the dark background — as
        // vivid as the live preview, which the mid-tone kind-colors at 1px were not
        // (the placement was fine; only this color was too dim). Keeps the source-kind
        // hue for identity, forces full alpha. (Per-linestrip width isn't in the gizmo
        // API; line_width is a global GizmoConfig, left unchanged.)
        let s = base.to_srgba();
        let lift = |c: f32| c + (1.0 - c) * 0.55;
        let color = Color::srgb(lift(s.red), lift(s.green), lift(s.blue));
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

/// §8-A hover hint (hitbox A rider ①): when the cursor is over a neuron, reveal the
/// `Delete` 删当前选中件:神经元(级联 + toast)/边(remove_edge);固定针脚拒删。
/// routing 进行中或重画队列未空时不动(那些状态有各自的 Esc/Backspace)。
#[allow(clippy::too_many_arguments)]
fn handle_delete_key(
    keys: Res<ButtonInput<KeyCode>>,
    mut contexts: EguiContexts,
    routing: Res<Routing>,
    fixed: Res<FixedPins>,
    mut edit: ResMut<EditState>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut history: ResMut<History>,
    mut sim: ResMut<Sim>,
    mut cost: ResMut<CostReadout>,
    mut toast: ResMut<Toast>,
) {
    if !keys.just_pressed(KeyCode::Delete) {
        return;
    }
    if contexts.ctx_mut().wants_keyboard_input() {
        return;
    }
    if routing.fsm.is_routing() || !routing.redraw_queue.is_empty() {
        return;
    }
    let Some(sel) = edit.selected else {
        return;
    };
    match sel {
        Selection::Neuron(cell) => {
            if fixed.0.contains(cell) {
                toast.show("Fixed pin — connectable, not deletable");
                return;
            }
            history.record(&grid.0, &routes.0);
            let r = {
                let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                ops.remove_neuron(cell)
            };
            match r {
                Ok(impact) => {
                    let n = impact.removed_edges.len();
                    edit.selected = None;
                    sim.recompile(&grid.0, &routes.0);
                    refresh_cost(&grid.0, &routes.0, &mut cost);
                    info!("[delete] {:?} (+{} edge(s) cascaded)", cell, n);
                    if n > 0 {
                        toast.show(format!(
                            "Deleted neuron + {n} edge(s) cascaded — Undo to restore"
                        ));
                    }
                }
                Err(e) => warn!("[delete] {:?} failed: {:?}", cell, e),
            }
        }
        Selection::Edge(eid) => {
            history.record(&grid.0, &routes.0);
            let removed = {
                let mut ops = EdgeOps::new(&mut grid.0, &mut routes.0);
                ops.remove_edge(eid)
            };
            if removed.is_some() {
                edit.selected = None;
                sim.recompile(&grid.0, &routes.0);
                refresh_cost(&grid.0, &routes.0, &mut cost);
                info!("[delete] edge {:?}", eid);
            }
        }
    }
}

/// 在 `cell` 处画一个轴对齐**立体**线框,半边长 `half`(世界单位)。
/// 用 `gizmos.cuboid`(像 `draw_neuron_outlines`)而非平面 linestrip:平面框会被
/// 神经元的实体 mesh 在俯视下遮挡(占用格上看不见);立体框边缘凸出 mesh,可见。
/// 解析格 / 选中 / hover / 拉线源 / 虚影等高光共用(DRY)。
fn cell_box(gizmos: &mut Gizmos, cell: CellCoord, half: f32, color: Color) {
    gizmos.cuboid(
        Transform::from_translation(cell.to_world()).with_scale(Vec3::splat(half * 2.0)),
        color,
    );
}

// 反馈层占位配色(留 playtest 调,spec §6);各色定义在其首个使用 task,避免未用 warning。
const COL_CURSOR: Color = Color::srgba(0.35, 0.90, 1.00, 0.90); // A 解析格

/// 高亮光标当前解析到的格子(空 / 占用都画)——让 picking 可见,HiDPI 偏移当场暴露。
fn draw_cursor_cell(edit: Res<EditState>, mut gizmos: Gizmos) {
    if let Some(cell) = edit.cursor_cell {
        cell_box(&mut gizmos, cell, CELL_PITCH * 0.5, COL_CURSOR);
    }
}

/// 左下角小读数:光标解析格坐标。HiDPI 验收时对照「光标在哪格 vs 读数说哪格」。
fn ui_cursor_readout(mut contexts: EguiContexts, edit: Res<EditState>) {
    egui::Area::new(egui::Id::new("cursor_readout"))
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(8.0, -8.0))
        .show(contexts.ctx_mut(), |ui| {
            let txt = match edit.cursor_cell {
                Some(c) => format!("cell: L{} ({}, {})", c.layer, c.x, c.y),
                None => "cell: —".to_string(),
            };
            ui.label(txt);
        });
}

const COL_SELECT: Color = Color::srgb(0.50, 1.00, 0.55); // B 选中

/// 持久高亮当前选中的神经元(方框)或边(沿其棱),色 B,与解析格(A)/hover 区分。
fn draw_selection(edit: Res<EditState>, routes: Res<RoutesRes>, mut gizmos: Gizmos) {
    match edit.selected {
        Some(Selection::Neuron(cell)) => {
            cell_box(&mut gizmos, cell, CELL_PITCH * 0.5, COL_SELECT);
        }
        Some(Selection::Edge(eid)) => {
            if let Some(edge) = routes.0.get(eid) {
                let cells = edge.tree.cells();
                if cells.len() >= 2 {
                    let mut pts: Vec<Vec3> = Vec::with_capacity(cells.len() + 2);
                    pts.push(cells[0].to_world());
                    for c in cells {
                        pts.push(cell_min_corner(*c));
                    }
                    pts.push(cells[cells.len() - 1].to_world());
                    gizmos.linestrip(pts, COL_SELECT);
                }
            }
        }
        None => {}
    }
}

const COL_WIRE_SRC: Color = Color::srgb(1.00, 0.45, 0.90); // C 拉线源

/// routing 进行中,高亮拉线源神经元(chain[0]),色 C —— 与 move 虚影(③)区分,
/// 一眼分清「我在连」vs「我在搬」。
fn draw_wire_source(routing: Res<Routing>, mut gizmos: Gizmos) {
    if !routing.fsm.is_routing() {
        return;
    }
    if let Some(&src) = routing.fsm.chain().first() {
        cell_box(&mut gizmos, src, CELL_PITCH * 0.5, COL_WIRE_SRC);
    }
}

const COL_GHOST_ORIGIN: Color = Color::srgba(0.60, 0.60, 0.60, 0.30); // 虚影起点标记

/// 按住可移神经元本体拖动时:半透明该-kind 方块跟随解析格(吸格),源格留淡灰标记。
/// 不可移件(固定针脚 / movability 闸)不出虚影(改由拒绝 toast 接)。每帧重算,无 resource。
fn draw_move_ghost(
    pointer: Res<Pointer>,
    edit: Res<EditState>,
    grid: Res<GridRes>,
    routes: Res<RoutesRes>,
    fixed: Res<FixedPins>,
    mut gizmos: Gizmos,
) {
    let Some(press) = pointer.press else {
        return;
    };
    let PressTarget::Body(src) = press.target else {
        return;
    };
    if fixed.0.contains(src) || movability_reason(&routes.0, src).is_some() {
        return; // 不可移 → 无虚影
    }
    let Some(dest) = edit.cursor_cell else {
        return;
    };
    if dest == src {
        return; // 还在源格 = 可能只是 click-select,先不出虚影
    }
    let CellContents::Neuron(kind) = grid.0.get(src) else {
        return;
    };
    let base = kind_color_bevy(kind).to_srgba();
    let ghost = Color::srgba(base.red, base.green, base.blue, 0.40);
    cell_box(&mut gizmos, src, CELL_PITCH * 0.5, COL_GHOST_ORIGIN); // 源格淡灰起点
    cell_box(&mut gizmos, dest, CELL_PITCH * 0.5 * DEFAULT_INNER_FRAC, ghost); // 跟手虚影
}

/// body/rim split — an inner body square + the cell-edge rim outline — so the otherwise
/// invisible boundary is visible ON HOVER ONLY (the rest state stays clean on the 20-pin
/// fixture). A fixed pin's rim is tinted blue to read "connectable, not movable"; free
/// tissue is warm. Edit mode only.
fn draw_hover(
    edit: Res<EditState>,
    fixed: Res<FixedPins>,
    windows: Query<&Window>,
    cam_q: Query<(&Camera, &GlobalTransform), With<TwoDCamera>>,
    split: Res<Split>,
    mut gizmos: Gizmos,
) {
    let Some(cell) = edit.hover else {
        return;
    };
    let body = CELL_PITCH * 0.5 * DEFAULT_INNER_FRAC; // body half-extent (world)
    let edge = CELL_PITCH * 0.5;
    // 光标落 body 还是 rim:亮所在区、淡另一区(按下前就知道这一 press 会移动还是拉线)。
    let in_body = cursor_cell_frac(&windows, &cam_q, edit.layer, split.frac)
        .filter(|(hc, _)| *hc == cell)
        .map(|(_, frac)| hit_region(frac.x, frac.y, DEFAULT_INNER_FRAC) == HitRegion::Body)
        .unwrap_or(false);
    let rim_base = if fixed.0.contains(cell) {
        Color::srgb(0.45, 0.70, 1.0) // pin: connectable, not movable
    } else {
        Color::srgb(1.0, 0.92, 0.45) // free tissue
    };
    let dim = |col: Color| {
        let s = col.to_srgba();
        Color::srgba(s.red, s.green, s.blue, 0.25)
    };
    let body_col = Color::srgba(0.92, 0.92, 0.96, if in_body { 0.85 } else { 0.25 });
    let rim_col = if in_body { dim(rim_base) } else { rim_base };
    cell_box(&mut gizmos, cell, body, body_col); // 内 body 方块
    cell_box(&mut gizmos, cell, edge, rim_col); // 外 rim 环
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

/// Draw the current-layer cell grid (+1 cell of padding) with a bright boundary frame,
/// always — there's no view mode now. Both cameras render it: top-down it's the build
/// grid; in the 3D cube it's a flat reference plane at the current layer.
fn draw_lattice(mut gizmos: Gizmos, edit: Res<EditState>, grid: Res<GridRes>) {
    const PAD: i32 = 1;
    let h = CELL_PITCH * 0.5;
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
}

// ── egui left panel ───────────────────────────────────────────────────────────

/// The left vertical rack (§1 ASCII, Q4): source/title on top → exc / inh / mod
/// swatches (color + name + a color-INDEPENDENT glyph for colorblind safety) → trash
/// slot at the bottom. Holds FREE TISSUE ONLY — sensor/motor are fixed pins given by
/// the puzzle (§4.2.1 / §4.2.2). Drag a swatch onto the grid to place/swap; the drop is
/// resolved in `pointer_interaction` (it arms `Rack` here on drag-start).
fn ui_left_panel(
    mut contexts: EguiContexts,
    mut edit: ResMut<EditState>,
    mut rack: ResMut<Rack>,
    mut pending_fit: ResMut<PendingFit>,
) {
    egui::SidePanel::left("rack").min_width(120.0).show(contexts.ctx_mut(), |ui| {
        ui.heading("源 · Rack");
        ui.small("drag a swatch onto the grid");
        ui.separator();
        // Free-tissue swatches. Glyph is redundant with color (Q4 colorblind-safe):
        // ▲ excitatory, ▼ inhibitory, ◆ modulator.
        let w = ui.available_width();
        for (kind, name, glyph) in [
            (NeuronKind::InterExc, "inter+", "▲"),
            (NeuronKind::InterInh, "inter−", "▼"),
            (NeuronKind::Modulator, "mod", "◆"),
        ] {
            let selected = edit.place_kind == kind;
            let text = egui::RichText::new(format!("{glyph}  {name}")).color(kind_color(kind));
            let mut btn = egui::Button::new(text).sense(egui::Sense::click_and_drag());
            if selected {
                btn = btn.fill(egui::Color32::from_gray(70));
            }
            let resp = ui.add_sized([w, 30.0], btn);
            if resp.clicked() || resp.drag_started() {
                edit.place_kind = kind;
            }
            if resp.drag_started() {
                rack.armed = Some(kind);
            }
        }
        ui.separator();
        let trash = ui.add_sized([w, 32.0], egui::Button::new("🗑  trash"));
        rack.trash_rect = Some(trash.rect);
        ui.small("drop a neuron here to delete");
        ui.separator();
        ui.heading("Layer");
        ui.horizontal(|ui| {
            // These also request a fit so the camera follows the layer (no wrong-layer
            // trap: pins on L0 are clickable only when the camera is framing L0).
            if ui.button("- down").clicked() {
                edit.layer -= 1;
                pending_fit.0 = true;
            }
            ui.label(format!("L{}", edit.layer));
            if ui.button("+ up").clicked() {
                edit.layer += 1;
                pending_fit.0 = true;
            }
        });
        ui.small("1/2/3 quick-pick · [ ] layer");
    });
}

// ── egui top bar ──────────────────────────────────────────────────────────────

fn ui_top_bar(
    mut contexts: EguiContexts,
    mut sim: ResMut<Sim>,
    cost: Res<CostReadout>,
    over: Res<InputOverride>,
) {
    egui::TopBottomPanel::top("top_bar").show(contexts.ctx_mut(), |ui| {
        ui.horizontal(|ui| {
            if ui.button(if sim.playing { "Pause" } else { "Play" }).clicked() {
                sim.playing = !sim.playing;
            }
            if ui.button("Step").clicked() {
                sim.step(&over.0);
            }
            if ui.button("Reset").clicked() {
                sim.reset();
            }
            ui.separator();
            ui.label(format!("tick {}", sim.state.tick));
            ui.separator();
            ui.label("2D edit | 3D view");
            ui.separator();
            ui.label(format!(
                "cost  vol {:.0} um3   memb {:.0} um2   static {:.0} pJ/s",
                cost.volume_um3, cost.membrane_um2, cost.static_pj_s
            ));
        });
    });
}

// ── egui bottom panel: input override (§4.3) ──────────────────────────────────

/// Collapsible per-sensor input sliders [0,1] (§4.3 cybernetics): drag one LIVE during
/// play and watch its sensor's activation/trace respond. Default 1.0 = held ON; a
/// slider off 1.0 highlights its label (and `draw_overridden_sensors` rings the cell in
/// the view). Keeps the override sized to the current `sensor_count`. View/test state —
/// never undo (§5.2).
fn ui_input_override(mut contexts: EguiContexts, sim: Res<Sim>, mut over: ResMut<InputOverride>) {
    let n = sim.topo.sensor_count;
    if n == 0 {
        return;
    }
    if over.0.len() != n {
        over.0.resize(n, 1.0);
    }
    egui::TopBottomPanel::bottom("input_override")
        .resizable(true)
        .show(contexts.ctx_mut(), |ui| {
            egui::CollapsingHeader::new(format!("Sensor inputs ({n}) — drag live"))
                .default_open(false)
                .show(ui, |ui| {
                    if ui.button("reset all → 1.0").clicked() {
                        over.0.iter_mut().for_each(|v| *v = 1.0);
                    }
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        for i in 0..n {
                            let coord = sim.topo.node_coord[i];
                            let off = (over.0[i] - 1.0).abs() > 1e-3;
                            ui.horizontal(|ui| {
                                let label = format!("s{i} @L{} ({},{})", coord.layer, coord.x, coord.y);
                                let text = if off {
                                    egui::RichText::new(label)
                                        .color(egui::Color32::from_rgb(0xFF, 0xC0, 0x40))
                                        .strong()
                                } else {
                                    egui::RichText::new(label).weak()
                                };
                                ui.label(text);
                                ui.add(egui::Slider::new(&mut over.0[i], 0.0..=1.0));
                            });
                        }
                    });
                });
        });
}

/// Ring each sensor whose input override is off its 1.0 default (§4.3: "one glance to
/// see which I've overridden"). Nothing draws when all sensors are at 1.0.
fn draw_overridden_sensors(sim: Res<Sim>, over: Res<InputOverride>, mut gizmos: Gizmos) {
    let h = CELL_PITCH * 0.6;
    let amber = Color::srgb(1.0, 0.75, 0.2);
    for i in 0..sim.topo.sensor_count {
        if (over.0.get(i).copied().unwrap_or(1.0) - 1.0).abs() < 1e-3 {
            continue;
        }
        let c = sim.topo.node_coord[i].to_world();
        gizmos.linestrip(
            [
                Vec3::new(c.x - h, c.y, c.z - h),
                Vec3::new(c.x + h, c.y, c.z - h),
                Vec3::new(c.x + h, c.y, c.z + h),
                Vec3::new(c.x - h, c.y, c.z + h),
                Vec3::new(c.x - h, c.y, c.z - h),
            ],
            amber,
        );
    }
}

/// All-neuron waveform (§4.3): each node's last `WAVE_N` outputs as a polyline, Y fixed
/// [0,1], colored by kind (hand-drawn with the egui painter — no plot dependency). The
/// selected neuron's trace is drawn thick + labeled (the "pinned" trace). Newest sample
/// at the right edge; scrolls left as it fills. Teaching aid for §8-F: a wire INTO a
/// sensor leaves that sensor's trace unmoved (eval-inert) while cost rises.
fn ui_waveform(
    mut contexts: EguiContexts,
    sim: Res<Sim>,
    hist: Res<NodeHistory>,
    grid: Res<GridRes>,
    edit: Res<EditState>,
) {
    let n = hist.node_count.min(sim.topo.node_count);
    egui::TopBottomPanel::bottom("waveform").resizable(true).show(contexts.ctx_mut(), |ui| {
        egui::CollapsingHeader::new("Waveform — all neurons, [0,1]")
            .default_open(true)
            .show(ui, |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 130.0), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 2.0, egui::Color32::from_gray(18));
                // y gridlines at 0 / 0.5 / 1
                for &g in &[0.0_f32, 0.5, 1.0] {
                    let y = rect.bottom() - rect.height() * g;
                    painter.line_segment(
                        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                        egui::Stroke::new(1.0, egui::Color32::from_gray(40)),
                    );
                }
                let selected = match edit.selected {
                    Some(Selection::Neuron(c)) => Some(c),
                    _ => None,
                };
                let xy = |j: usize, len: usize, v: f32| {
                    // newest (j=len-1) at the right edge; older scroll left
                    let age = (len - 1 - j) as f32 / (WAVE_N - 1) as f32;
                    egui::pos2(rect.right() - rect.width() * age, rect.bottom() - rect.height() * v.clamp(0.0, 1.0))
                };
                let mut pinned: Option<(egui::Pos2, String, egui::Color32)> = None;
                for i in 0..n {
                    let trace = &hist.traces[i];
                    if trace.len() < 2 {
                        continue;
                    }
                    let coord = sim.topo.node_coord[i];
                    let color = match grid.0.get(coord) {
                        CellContents::Neuron(k) => kind_color(k),
                        _ => egui::Color32::GRAY,
                    };
                    let is_sel = selected == Some(coord);
                    let pts: Vec<egui::Pos2> =
                        trace.iter().enumerate().map(|(j, &v)| xy(j, trace.len(), v)).collect();
                    let width = if is_sel { 2.5 } else { 1.0 };
                    let col = if is_sel { egui::Color32::WHITE } else { color };
                    painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(width, col)));
                    if is_sel {
                        if let Some(&last) = pts.last() {
                            pinned = Some((last, format!("sel @L{} ({},{})", coord.layer, coord.x, coord.y), col));
                        }
                    }
                }
                if let Some((p, label, col)) = pinned {
                    painter.text(p, egui::Align2::RIGHT_BOTTOM, label, egui::FontId::monospace(11.0), col);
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
            if ui.add_enabled(can_undo, egui::Button::new("Undo")).clicked() {
                apply_undo(&mut history, &mut grid.0, &mut routes.0, &mut sim, &mut cost);
            }
            if ui.add_enabled(can_redo, egui::Button::new("Redo")).clicked() {
                apply_redo(&mut history, &mut grid.0, &mut routes.0, &mut sim, &mut cost);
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

// ── egui non-blocking undo-toast (§4.2.1) ─────────────────────────────────────

/// Draw the transient undo-toast if one is showing, age it out, and run its Undo. A
/// floating `Area` (NOT a modal) — it never captures input, so the build surface stays
/// live underneath. Undo here shares `apply_undo` with the file bar.
fn ui_toast(
    mut contexts: EguiContexts,
    time: Res<Time>,
    mut toast: ResMut<Toast>,
    mut history: ResMut<History>,
    mut grid: ResMut<GridRes>,
    mut routes: ResMut<RoutesRes>,
    mut sim: ResMut<Sim>,
    mut cost: ResMut<CostReadout>,
) {
    let Some(msg) = toast.message.clone() else {
        return;
    };
    toast.ttl -= time.delta_secs();
    if toast.ttl <= 0.0 {
        toast.clear();
        return;
    }
    let mut do_undo = false;
    let mut dismiss = false;
    egui::Area::new(egui::Id::new("undo_toast"))
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -48.0))
        .show(contexts.ctx_mut(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(msg);
                    if ui.button("Undo").clicked() {
                        do_undo = true;
                    }
                    if ui.button("✕").clicked() {
                        dismiss = true;
                    }
                });
            });
        });
    if do_undo {
        apply_undo(&mut history, &mut grid.0, &mut routes.0, &mut sim, &mut cost);
        toast.clear();
    } else if dismiss {
        toast.clear();
    }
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
    fixed: Res<FixedPins>,
) {
    // §5.3: empty selection → inspector collapses to 0, returning the space to the 2D
    // build surface. We simply don't draw the panel when nothing is selected.
    if edit.selected.is_none() {
        return;
    }
    egui::SidePanel::right("inspector").show(contexts.ctx_mut(), |ui| {
        ui.heading("Inspector");
        match edit.selected {
            None => {} // unreachable (early-returned above); keep the arm exhaustive.
            Some(Selection::Neuron(coord)) => {
                match grid.0.get(coord) {
                    CellContents::Neuron(k) if fixed.0.contains(coord) => {
                        // §5.3: fixed I/O terminal → read-only hardware identity, no fields.
                        ui.label(format!("Fixed I/O pin · {:?}", k));
                        let channel = grid_workshop::build_ui::fixture::pin_channel(coord)
                            .unwrap_or("(unknown channel)");
                        ui.label(format!("channel: {channel}"));
                        ui.label(format!("coord: layer {} x {} y {}", coord.layer, coord.x, coord.y));
                        ui.separator();
                        ui.label("hardware-bound · not movable / not deletable · no params");
                    }
                    CellContents::Neuron(k) => {
                        // §5.3: free-tissue neuron → kind / movability / incident edges.
                        ui.label(format!("Neuron {:?}", k));
                        ui.label(format!("coord: layer {} x {} y {}", coord.layer, coord.x, coord.y));
                        let incident = routes.0.edges_at_endpoint(coord).len();
                        ui.label(format!("incident edges: {incident}"));
                        match movability_reason(&routes.0, coord) {
                            None => ui.label("movable ✓"),
                            Some(reason) => ui.label(format!("not movable — {reason}")),
                        };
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

fn spawn_cameras_and_light(mut commands: Commands) {
    // 2D top-down orthographic build surface (left viewport, order 0). apply_fit sets
    // the exact transform/scale on the first frame; layout_viewports sets the viewport.
    commands.spawn((
        Camera3d::default(),
        Camera { order: 0, ..default() },
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical { viewport_height: 30.0 },
            ..OrthographicProjection::default_3d()
        }),
        Transform::from_xyz(0.0, 100.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z),
        TwoDCamera,
    ));
    // 3D read-only orbit (right viewport, order 1). panorbit_gate enables its input only
    // when the cursor is over the right viewport.
    commands.spawn((
        Camera3d::default(),
        Camera { order: 1, ..default() },
        Transform::from_xyz(2.0, 12.0, 14.0).looking_at(Vec3::new(1.5, 0.0, 3.0), Vec3::Y),
        PanOrbitCamera {
            focus: Vec3::new(1.5, 0.0, 3.0),
            radius: Some(22.0),
            ..default()
        },
        ThreeDCamera,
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
