//! Integration tests against JS-dumped oracle fixtures.
//!
//! Spec §5 — five oracles, `max_relative ≤ 1e-5`. The 5th (oscillator)
//! also gets a behavioral backstop `switches ≥ 6`.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

use grid_workshop::{
    core::coord::CellCoord,
    eval::{
        step::EvalState,
        step_eval,
        topology::{EdgeKindCode, NodeTypeCode},
        EvalTopology,
    },
};

#[derive(Debug, Deserialize)]
struct Fixture {
    #[allow(dead_code)]
    name: String,
    #[allow(dead_code)]
    #[serde(default)]
    source: String,
    tick_count: usize,
    #[allow(dead_code)]
    #[serde(default)]
    dt_seconds: f32,
    sensors: Vec<NodeRef>,
    motors: Vec<NodeRef>,
    neurons: Vec<NeuronRef>,
    edges: Vec<EdgeRef>,
    input_timeline: Vec<Vec<f32>>,
    motor_trace: Vec<Vec<f32>>,
    #[serde(default)]
    plastic_w_trace: Option<Vec<Vec<f32>>>,
    #[serde(default)]
    extra_assertions: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct NodeRef {
    coord: [i32; 3],
}

#[derive(Debug, Deserialize)]
struct NeuronRef {
    coord: [i32; 3],
    kind: String,
    tau: Option<f32>,
    #[serde(default)]
    tau_discharge: Option<f32>,
    #[serde(default)]
    g_rebound: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct EdgeRef {
    from: [i32; 3],
    to: [i32; 3],
    // `path` and `thickness_d` are present in the JSON schema (the JS dumper
    // emits a synthetic 6-connected path for completeness) but Task 7 builds
    // EvalTopology directly from from→to and bypasses C-2 geometry; the JS
    // fixtures use 1D-ish layouts that don't satisfy Bevy's "no path through
    // neurons" invariant. We keep the fields in the struct so deserialize
    // succeeds but ignore them at runtime.
    #[allow(dead_code)]
    path: Vec<[i32; 3]>,
    #[serde(default = "default_thickness")]
    #[allow(dead_code)]
    thickness_d: f32,
    #[serde(default)]
    plastic: bool,
    #[serde(default)]
    mod_source: Option<[i32; 3]>,
    #[serde(default)]
    delay_ticks_override: Option<i32>,
    #[serde(default)]
    attenuation_override: Option<f32>,
    #[serde(default)]
    init_w_override: Option<f32>,
}

fn default_thickness() -> f32 {
    1.0
}

fn coord(c: [i32; 3]) -> CellCoord {
    CellCoord::new(c[0], c[1], c[2])
}

fn node_type_from_str(s: &str) -> NodeTypeCode {
    match s {
        "SensorOn" => NodeTypeCode::Sensor,
        "InterExc" => NodeTypeCode::InterExc,
        "InterInh" => NodeTypeCode::InterInh,
        "Modulator" => NodeTypeCode::Modulator,
        "Motor" => NodeTypeCode::Motor,
        other => panic!("unknown neuron kind in fixture: {other}"),
    }
}

fn default_tau_for(k: NodeTypeCode) -> f32 {
    use grid_workshop::constants::eval as econst;
    match k {
        NodeTypeCode::Sensor => econst::DEFAULT_TAU_SENSOR,
        NodeTypeCode::InterExc => econst::DEFAULT_TAU_INTER_EXC,
        NodeTypeCode::InterInh => econst::DEFAULT_TAU_INTER_INH,
        NodeTypeCode::Modulator => econst::DEFAULT_TAU_MOD,
        NodeTypeCode::Motor => econst::DEFAULT_TAU_MOTOR,
    }
}


fn load_fixture(name: &str) -> Fixture {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.push("tests/fixtures/eval");
    path.push(format!("{name}.json"));
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read fixture {path:?}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("bad fixture {name}: {e}"))
}

/// Build an EvalTopology directly from a fixture, bypassing Bevy's geometric
/// routing constraints. JS oracle fixtures use 1D-ish layouts where edge paths
/// thread through other neurons' cells — geometrically illegal in Bevy's grid
/// world but irrelevant to the eval layer (which only cares about the
/// from→to graph plus per-edge delay/atten/init_w/plastic). All those fields
/// are pub on EvalTopology, so we assemble it ourselves.
///
/// Per-edge `delay_ticks_override` / `attenuation_override` / `init_w_override`
/// are applied here as the canonical values for the synthesized topology.
///
/// **Mirrors `EvalTopology::compile`'s invariants** — sensors first in node
/// layout, both partitions lex-sorted by `(layer, x, y)`, CSR-style
/// `incoming_start`/`incoming_list`, `eval_order = sensor_count..node_count`.
/// Keep in sync with `eval::topology::EvalTopology::compile` if either side
/// changes — a silent divergence here would mask port bugs at the oracle.
fn build_topo(fx: &Fixture) -> (EvalTopology, Vec<usize>, Vec<usize>) {
    // The fixture's `neurons` list often labels intermediate path cells as
    // "neurons" too (a JS dumper quirk). The real eval-graph nodes are the
    // ones referenced as edge `from`/`to`/`mod_source`. We trust the
    // fixture's `kind` and `tau` annotations at those coords. (The JS side
    // clamps tau to per-type ranges — e.g. modulator MAX_TAU is 10 in JS,
    // not the Bevy default 15 — so the fixture's tau value is canonical.)
    let neuron_kind_at: HashMap<CellCoord, NodeTypeCode> = fx
        .neurons
        .iter()
        .map(|n| (coord(n.coord), node_type_from_str(&n.kind)))
        .collect();
    let neuron_tau_at: HashMap<CellCoord, Option<f32>> = fx
        .neurons
        .iter()
        .map(|n| (coord(n.coord), n.tau))
        .collect();
    let neuron_tau_discharge_at: HashMap<CellCoord, Option<f32>> = fx
        .neurons
        .iter()
        .map(|n| (coord(n.coord), n.tau_discharge))
        .collect();
    let neuron_g_rebound_at: HashMap<CellCoord, Option<f32>> = fx
        .neurons
        .iter()
        .map(|n| (coord(n.coord), n.g_rebound))
        .collect();

    let mut real: std::collections::HashSet<CellCoord> = std::collections::HashSet::new();
    for ed in &fx.edges {
        real.insert(coord(ed.from));
        real.insert(coord(ed.to));
        if let Some(ms) = ed.mod_source {
            real.insert(coord(ms));
        }
    }
    // The explicit sensors/motors arrays should also be considered nodes
    // (they always coincide with edge endpoints in our 5 fixtures, but be
    // defensive).
    for s in &fx.sensors {
        real.insert(coord(s.coord));
    }
    for m in &fx.motors {
        real.insert(coord(m.coord));
    }

    // Split into sensors / non-sensors, lex-sort each — match `compile()`.
    let lex_key = |c: &CellCoord| (c.layer, c.x, c.y);
    let mut sensors: Vec<CellCoord> = Vec::new();
    let mut others: Vec<CellCoord> = Vec::new();
    for c in &real {
        let kind = *neuron_kind_at
            .get(c)
            .unwrap_or_else(|| panic!("real node {c:?} has no kind in fixture.neurons"));
        if matches!(kind, NodeTypeCode::Sensor) {
            sensors.push(*c);
        } else {
            others.push(*c);
        }
    }
    sensors.sort_by_key(lex_key);
    others.sort_by_key(lex_key);

    let sensor_count = sensors.len();
    let node_count = sensor_count + others.len();
    let mut node_coord: Vec<CellCoord> = Vec::with_capacity(node_count);
    let mut node_kind: Vec<NodeTypeCode> = Vec::with_capacity(node_count);
    let mut tau: Vec<f32> = Vec::with_capacity(node_count);
    let mut tau_adapt: Vec<f32> = Vec::with_capacity(node_count);
    let mut tau_discharge: Vec<f32> = Vec::with_capacity(node_count);
    let mut g_rebound: Vec<f32> = Vec::with_capacity(node_count);
    for c in sensors.iter().chain(others.iter()) {
        let k = neuron_kind_at[c];
        node_coord.push(*c);
        node_kind.push(k);
        // Use fixture's tau if present (it reflects JS-side clamping which
        // differs from Bevy defaults, e.g. modulator max 10 vs default 15).
        // Match JS `Math.max(0.05, tVal)` floor.
        let t = neuron_tau_at[c]
            .filter(|v| v.is_finite())
            .map(|v| v.max(0.05))
            .unwrap_or_else(|| default_tau_for(k));
        tau.push(t);
        tau_adapt.push(grid_workshop::constants::eval::tau_adapt_for(t));
        let td = neuron_tau_discharge_at[c]
            .filter(|v| v.is_finite())
            .map(|v| v.max(0.05))
            .unwrap_or(grid_workshop::constants::eval::DEFAULT_TAU_DISCHARGE);
        tau_discharge.push(td);
        let gr = neuron_g_rebound_at[c]
            .filter(|v| v.is_finite())
            .map(|v| v.max(0.0))
            .unwrap_or(grid_workshop::constants::eval::DEFAULT_G_REBOUND);
        g_rebound.push(gr);
    }
    let coord_to_idx: HashMap<CellCoord, usize> = node_coord
        .iter()
        .enumerate()
        .map(|(i, c)| (*c, i))
        .collect();
    let eval_order: Vec<usize> = (sensor_count..node_count).collect();

    // Edges, in fixture order (all 5 fixtures use single-leaf edges, so
    // 1 fixture edge → 1 eval edge).
    let mut edge_from = Vec::new();
    let mut edge_to = Vec::new();
    let mut edge_kind = Vec::new();
    let mut edge_weight = Vec::new();
    let mut edge_attenuation = Vec::new();
    let mut edge_delay_ticks = Vec::new();
    let mut edge_plastic = Vec::new();
    let mut edge_mod_src = Vec::new();
    let mut edge_init_w = Vec::new();
    for ed in &fx.edges {
        let from_idx = *coord_to_idx
            .get(&coord(ed.from))
            .unwrap_or_else(|| panic!("edge.from {:?} not a known node", ed.from));
        let to_idx = *coord_to_idx
            .get(&coord(ed.to))
            .unwrap_or_else(|| panic!("edge.to {:?} not a known node", ed.to));
        let kind_code = EdgeKindCode::from_node_type(node_kind[from_idx]);
        let mod_idx = if ed.plastic {
            let ms = ed.mod_source.expect("plastic edge must have mod_source");
            *coord_to_idx
                .get(&coord(ms))
                .unwrap_or_else(|| panic!("mod_source {ms:?} not a known node"))
        } else {
            usize::MAX
        };
        edge_from.push(from_idx);
        edge_to.push(to_idx);
        edge_kind.push(kind_code);
        // JS fixture `init_w_override` reflects an authored edge where the
        // test sets `edge.weight = edge.init_w = X` (both fields take the
        // override). In Bevy these are separate slots; both must be set so
        // plastic decay pulls toward the correct baseline.
        let init_w_val = ed.init_w_override.unwrap_or(1.0);
        edge_weight.push(init_w_val);
        edge_attenuation.push(ed.attenuation_override.unwrap_or(1.0));
        edge_delay_ticks.push(ed.delay_ticks_override.unwrap_or(0));
        edge_plastic.push(ed.plastic);
        edge_mod_src.push(mod_idx);
        edge_init_w.push(init_w_val);
    }
    let edge_count = edge_from.len();

    let max_delay = edge_delay_ticks.iter().copied().max().unwrap_or(0).max(0);
    let ring_size = (max_delay as usize) + 1;

    let mut counts = vec![0usize; node_count];
    for &to in &edge_to {
        counts[to] += 1;
    }
    let mut incoming_start = vec![0usize; node_count + 1];
    for i in 0..node_count {
        incoming_start[i + 1] = incoming_start[i] + counts[i];
    }
    let mut cursor = vec![0usize; node_count];
    let mut incoming_list = vec![0usize; edge_count];
    for (e, &to) in edge_to.iter().enumerate() {
        incoming_list[incoming_start[to] + cursor[to]] = e;
        cursor[to] += 1;
    }

    let topo = EvalTopology {
        node_count,
        sensor_count,
        node_coord,
        node_kind,
        tau,
        tau_adapt,
        tau_discharge,
        g_rebound,
        eval_order,
        edge_count,
        edge_from,
        edge_to,
        edge_kind,
        edge_weight,
        edge_attenuation,
        edge_delay_ticks,
        edge_plastic,
        edge_mod_src,
        edge_init_w,
        ring_size,
        incoming_start,
        incoming_list,
    };

    let sensor_indices: Vec<usize> = fx
        .sensors
        .iter()
        .map(|s| *coord_to_idx.get(&coord(s.coord)).unwrap())
        .collect();
    let motor_indices: Vec<usize> = fx
        .motors
        .iter()
        .map(|m| *coord_to_idx.get(&coord(m.coord)).unwrap())
        .collect();
    (topo, sensor_indices, motor_indices)
}

/// Run all ticks; return per-tick motor trace.
fn run_for_motor_trace(fx: &Fixture) -> Vec<Vec<f32>> {
    let (topo, _sensor_indices, motor_indices) = build_topo(fx);
    let mut s = EvalState::new(&topo);
    let mut motor_trace: Vec<Vec<f32>> = Vec::with_capacity(fx.tick_count);

    // Map fixture sensor index → topology sensor slot.
    let topo_sensor_to_fixture_input: Vec<usize> = (0..topo.sensor_count)
        .map(|topo_s| {
            fx.sensors
                .iter()
                .position(|fs| coord(fs.coord) == topo.node_coord[topo_s])
                .expect("topology sensor must appear in fixture sensors")
        })
        .collect();

    for tick in 0..fx.tick_count {
        let mut inputs = vec![0.0f32; topo.sensor_count];
        for topo_s in 0..topo.sensor_count {
            let fx_s = topo_sensor_to_fixture_input[topo_s];
            inputs[topo_s] = fx.input_timeline[tick][fx_s];
        }
        step_eval(&topo, &mut s, &inputs);
        let row: Vec<f32> = motor_indices.iter().map(|&i| s.output[i]).collect();
        motor_trace.push(row);
    }
    motor_trace
}

/// Run all ticks; capture per-tick plastic_w for the (sole) plastic edge.
fn run_for_plastic_w_trace(fx: &Fixture) -> Vec<Vec<f32>> {
    let (topo, _sensor_indices, _motor_indices) = build_topo(fx);
    let plastic_edge = (0..topo.edge_count)
        .find(|&e| topo.edge_plastic[e])
        .expect("hebbian fixture must have a plastic edge");
    let mut s = EvalState::new(&topo);

    let topo_sensor_to_fixture_input: Vec<usize> = (0..topo.sensor_count)
        .map(|topo_s| {
            fx.sensors
                .iter()
                .position(|fs| coord(fs.coord) == topo.node_coord[topo_s])
                .expect("topology sensor must appear in fixture sensors")
        })
        .collect();

    let mut trace: Vec<Vec<f32>> = Vec::with_capacity(fx.tick_count);
    for tick in 0..fx.tick_count {
        let mut inputs = vec![0.0f32; topo.sensor_count];
        for topo_s in 0..topo.sensor_count {
            let fx_s = topo_sensor_to_fixture_input[topo_s];
            inputs[topo_s] = fx.input_timeline[tick][fx_s];
        }
        step_eval(&topo, &mut s, &inputs);
        trace.push(vec![s.plastic_w[plastic_edge]]);
    }
    trace
}

fn assert_trace_match(name: &str, expected: &[Vec<f32>], actual: &[Vec<f32>], tol: f32) {
    assert_eq!(
        expected.len(),
        actual.len(),
        "[{name}] tick count mismatch: expected {} actual {}",
        expected.len(),
        actual.len()
    );
    let mut peak_rel = 0.0f32;
    let mut peak_loc = (0usize, 0usize, 0.0f32, 0.0f32);
    for (t, (er, ar)) in expected.iter().zip(actual.iter()).enumerate() {
        assert_eq!(er.len(), ar.len(), "[{name}] tick {t} motor count mismatch");
        for (m, (&e, &a)) in er.iter().zip(ar.iter()).enumerate() {
            let abs_diff = (e - a).abs();
            let rel_denom = e.abs().max(a.abs()).max(1e-7);
            let rel = abs_diff / rel_denom;
            if rel > peak_rel && abs_diff > 1e-7 {
                peak_rel = rel;
                peak_loc = (t, m, e, a);
            }
            assert!(
                rel <= tol || abs_diff <= 1e-7,
                "[{name}] tick {t} motor {m}: expected {e:.8}, got {a:.8} (rel {rel:.2e}); \
                 peak so far: tick {} motor {} expected {:.8} got {:.8} (rel {:.2e})",
                peak_loc.0, peak_loc.1, peak_loc.2, peak_loc.3, peak_rel
            );
        }
    }
}

#[test]
fn oracle_delay_echo() {
    let fx = load_fixture("delay-echo");
    let actual = run_for_motor_trace(&fx);
    assert_trace_match("delay-echo", &fx.motor_trace, &actual, 1e-5);
}

#[test]
fn oracle_attenuation_half() {
    let fx = load_fixture("attenuation-half");
    let actual = run_for_motor_trace(&fx);
    assert_trace_match("attenuation-half", &fx.motor_trace, &actual, 1e-5);
}

#[test]
fn oracle_hebbian_saturation() {
    let fx = load_fixture("hebbian-saturation");
    let expected = fx
        .plastic_w_trace
        .as_ref()
        .expect("hebbian fixture must carry plastic_w_trace")
        .clone();
    let actual = run_for_plastic_w_trace(&fx);
    assert_trace_match("hebbian-saturation", &expected, &actual, 1e-5);
}

#[test]
fn oracle_parity_no_delay() {
    let fx = load_fixture("parity-no-delay");
    let actual = run_for_motor_trace(&fx);
    assert_trace_match("parity-no-delay", &fx.motor_trace, &actual, 1e-5);
}

#[test]
fn oracle_oscillator_mutual_inhibition() {
    let fx = load_fixture("oscillator-mutual-inhibition");
    let actual = run_for_motor_trace(&fx);

    // Strong numerical trace match.
    assert_trace_match("oscillator-mutual-inhibition", &fx.motor_trace, &actual, 1e-5);

    // Weak: behavioral switches ≥ 6 backstop. Compute on the actual trace.
    let tol = fx
        .extra_assertions
        .get("switch_tol")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.02) as f32;
    let min_switches = fx
        .extra_assertions
        .get("switches_min")
        .and_then(|v| v.as_u64())
        .unwrap_or(6) as u32;
    let mut switches = 0u32;
    let mut last = ' ';
    for row in actual.iter().step_by(30) {
        if row.len() < 2 {
            continue;
        }
        let l = row[0];
        let r = row[1];
        let dom = if l > r + tol {
            'L'
        } else if r > l + tol {
            'R'
        } else {
            '-'
        };
        if dom != '-' && dom != last {
            switches += 1;
            last = dom;
        }
    }
    assert!(
        switches >= min_switches,
        "oscillator: only {switches} switches (need >= {min_switches})"
    );
}
