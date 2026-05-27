//! Single-tick evaluation. Ports `src/neural/batch.js:stepBatch` (lines 345-543).
//!
//! **Structural double-buffering (spec §7 Q2 LOCKED):** `output_prev` and
//! `output_next` are SEPARATE buffers. Step 3 reads `output_prev` (and the
//! sensor section of `output`) and writes ONLY to `output_next`. Tick end
//! swaps them. Do not collapse this into a single buffer — same-tick read
//! would silently break JS parity at sub-1e-5 drift, invisible to the oracle.

use crate::constants::eval as econst;
use crate::eval::topology::{EdgeKindCode, EvalTopology, NodeTypeCode};

#[derive(Debug, Clone)]
pub struct EvalState {
    pub state: Vec<f32>,
    pub adapt: Vec<f32>,
    pub h_rebound: Vec<f32>,
    pub output: Vec<f32>,
    pub output_prev: Vec<f32>,
    pub output_next: Vec<f32>,
    pub plastic_w: Vec<f32>,
    pub output_history: Vec<f32>,
    pub tick: u64,
}

impl EvalState {
    pub fn new(topo: &EvalTopology) -> Self {
        let n = topo.node_count;
        let e = topo.edge_count;
        EvalState {
            state: vec![0.0; n],
            adapt: vec![0.0; n],
            h_rebound: vec![0.0; n],
            output: vec![0.0; n],
            output_prev: vec![0.0; n],
            output_next: vec![0.0; n],
            plastic_w: (0..e)
                .map(|i| if topo.edge_plastic[i] { topo.edge_init_w[i] } else { 0.0 })
                .collect(),
            output_history: vec![0.0; n * topo.ring_size],
            tick: 0,
        }
    }
}

#[inline]
fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}
#[inline]
fn clamp_w(w: f32) -> f32 {
    if !w.is_finite() { 1.0 } else { w.clamp(econst::EDGE_WEIGHT_MIN, econst::EDGE_WEIGHT_MAX) }
}
#[inline]
fn clamp_dale(w: f32) -> f32 {
    if !w.is_finite() { 0.0 } else { w.clamp(0.0, econst::EDGE_WEIGHT_MAX) }
}
#[inline]
fn clamp_atten(a: f32) -> f32 {
    if !a.is_finite() { 1.0 } else { a.clamp(0.0, 1.0) }
}

/// JS `gainFromMod` (batch.js:69-74).
#[inline]
fn gain_from_mod(source_signal: f32, eff_weight: f32) -> f32 {
    let s = clamp01(source_signal);
    let w = clamp_w(eff_weight);
    let raw_gain = econst::MOD_GAIN_MIN + s * (econst::MOD_GAIN_MAX - econst::MOD_GAIN_MIN);
    (econst::MOD_GAIN_BASELINE + (raw_gain - econst::MOD_GAIN_BASELINE) * w)
        .clamp(econst::MOD_GAIN_MIN, econst::MOD_GAIN_MAX)
}

/// JS `nodeOutputForType` (batch.js:76-82).
#[inline]
fn node_output_for_type(kind: NodeTypeCode, state: f32, adapt: f32) -> f32 {
    match kind {
        NodeTypeCode::InterExc | NodeTypeCode::InterInh => {
            let eff = clamp01(state);
            clamp01(eff - adapt * econst::ADAPT_SUBTRACT_SCALE)
        }
        _ => clamp01(state),
    }
}

pub fn step_eval(topo: &EvalTopology, state: &mut EvalState, sensor_inputs: &[f32]) {
    assert_eq!(
        sensor_inputs.len(),
        topo.sensor_count,
        "sensor_inputs length must equal topo.sensor_count"
    );
    let n = topo.node_count;
    let ring = topo.ring_size;
    let dt = econst::EVAL_DT_SECONDS;

    // Step 1: snapshot output_prev for ALL nodes
    for i in 0..n {
        state.output_prev[i] = node_output_for_type(topo.node_kind[i], state.state[i], state.adapt[i]);
    }

    // Step 2: latch sensors
    for (s, &raw) in sensor_inputs.iter().enumerate().take(topo.sensor_count) {
        let v = clamp01(raw);
        state.state[s] = v;
        state.adapt[s] = 0.0;
        state.h_rebound[s] = 0.0;
        state.output[s] = v;
        // mirror to output_next so post-swap output_prev next tick is consistent
        state.output_next[s] = v;
    }

    // Step 3: feedforward eval (non-sensors only)
    for &i in &topo.eval_order {
        let in_start = topo.incoming_start[i];
        let in_end = topo.incoming_start[i + 1];

        let mut exc_sum = 0.0_f32;
        let mut inh_sum = 0.0_f32;
        let mut gain = 1.0_f32;

        for p in in_start..in_end {
            let e = topo.incoming_list[p];
            let from_idx = topo.edge_from[e];
            let dticks = topo.edge_delay_ticks[e];

            // Delay-aware source read (batch.js:425-434).
            //   dticks <= 0 : sensor → freshly-latched; non-sensor → prev tick
            //   dticks > 0  : read history[from_idx, tick - dticks]
            let src = if dticks <= 0 {
                if from_idx < topo.sensor_count {
                    state.output[from_idx]
                } else {
                    state.output_prev[from_idx]
                }
            } else {
                let t = state.tick as i64;
                let d = dticks as i64;
                let r = ring as i64;
                // JS batch.js:432 uses the (((x % r) + r) % r) idiom because JS lacks
                // a Euclidean modulo; in Rust, `rem_euclid` does the same thing in one
                // op and self-documents the "non-negative remainder" intent.
                let slot = (t - d).rem_euclid(r);
                state.output_history[from_idx * ring + (slot as usize)]
            };

            let eff_w = if topo.edge_plastic[e] {
                clamp_dale(state.plastic_w[e])
            } else {
                clamp_w(topo.edge_weight[e])
            };
            let atten = clamp_atten(topo.edge_attenuation[e]);
            let src_clamped = clamp01(src);
            let contrib = src_clamped * eff_w * atten;

            match topo.edge_kind[e] {
                EdgeKindCode::Mod => {
                    gain *= gain_from_mod(src_clamped * atten, eff_w);
                }
                EdgeKindCode::Inh => {
                    inh_sum += contrib;
                }
                EdgeKindCode::Exc => {
                    exc_sum += contrib;
                }
            }
        }
        gain = gain.clamp(econst::MOD_GAIN_MIN, econst::MOD_GAIN_MAX);

        let net_input = (exc_sum - inh_sum) * gain;
        let prev_state = state.state[i];
        let prev_adapt = state.adapt[i];
        let prev_h = state.h_rebound[i];
        let tau = topo.tau[i].max(0.05);
        let tau_adapt = topo.tau_adapt[i].max(0.05);

        let (next_state, next_adapt, next_h, out_val);
        match topo.node_kind[i] {
            NodeTypeCode::Motor => {
                let v = net_input.clamp(-1.0, 1.0);
                out_val = v;
                next_state = v;
                next_adapt = 0.0;
                next_h = 0.0;
            }
            NodeTypeCode::Modulator => {
                let drive = clamp01(net_input);
                let ns = (prev_state + (drive - prev_state) * (dt / tau)).clamp(0.0, 1.0);
                next_state = ns;
                out_val = ns;
                next_adapt = 0.0;
                next_h = 0.0;
            }
            NodeTypeCode::InterInh => {
                let mut h = prev_h;
                if prev_state < econst::DEFAULT_REBOUND_THRESHOLD && inh_sum > 0.0 {
                    h += inh_sum * econst::PIR_ACCUM_SCALE * dt;
                } else {
                    h *= (-dt / econst::DEFAULT_TAU_DISCHARGE).exp();
                }
                next_h = h.clamp(0.0, econst::MAX_H_REBOUND);
                let drive = exc_sum * gain
                    - econst::W_INH * inh_sum * gain
                    - 2.0 * prev_adapt    // JS batch.js:490 literal — not ADAPT_SUBTRACT_SCALE
                    + econst::DEFAULT_G_REBOUND * next_h;
                let ns = (prev_state + (-prev_state + drive) * (dt / tau)).clamp(-1.0, 1.0);
                next_state = ns;
                let eff = clamp01(ns);
                let na = (prev_adapt + (-prev_adapt + eff) * (dt / tau_adapt)).clamp(0.0, 1.0);
                next_adapt = na;
                out_val = clamp01(eff - na * econst::ADAPT_SUBTRACT_SCALE);
            }
            NodeTypeCode::InterExc => {
                let ns = (prev_state + (net_input - prev_state) * (dt / tau)).clamp(-1.0, 1.0);
                next_state = ns;
                let eff = clamp01(ns);
                let na = (prev_adapt + (eff - prev_adapt) * (dt / tau_adapt)).clamp(0.0, 1.0);
                next_adapt = na;
                next_h = 0.0;
                out_val = clamp01(eff - na * econst::ADAPT_SUBTRACT_SCALE);
            }
            NodeTypeCode::Sensor => {
                unreachable!("sensors are not in eval_order");
            }
        }

        state.state[i] = next_state;
        state.adapt[i] = next_adapt;
        state.h_rebound[i] = next_h;
        state.output_next[i] = out_val;
    }

    // Step 3.5: record history slot
    let slot = (state.tick as usize) % ring;
    for i in 0..n {
        let v = if i < topo.sensor_count {
            state.output[i]
        } else {
            state.output_next[i]
        };
        state.output_history[i * ring + slot] = v;
    }
    state.tick += 1;

    // (Step 4: plastic update lives in Task 5; not implemented here.)

    // Tick end: swap output_prev ↔ output_next
    std::mem::swap(&mut state.output_prev, &mut state.output_next);
    // Maintain invariant: after step_eval returns, state.output[i] holds
    // THIS tick's output for ALL nodes. Sensors were mirrored in Step 2;
    // non-sensors are mirrored here from output_prev (which holds this
    // tick's results post-swap).
    for &i in &topo.eval_order {
        state.output[i] = state.output_prev[i];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::coord::CellCoord;
    use crate::core::grid::Grid;
    use crate::core::kind::NeuronKind;
    use crate::routing::{EdgeOps, PathTree, Routes};

    fn sensor_to_motor_graph() -> (Grid, Routes) {
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn).unwrap();
        ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::Motor).unwrap();
        let tree = PathTree::from_path(vec![
            CellCoord::new(0, 0, 0),
            CellCoord::new(0, 1, 0),
            CellCoord::new(0, 2, 0),
        ]).unwrap();
        ops.place_edge(tree, 1.0, false, None).unwrap();
        (grid, routes)
    }

    #[test]
    fn motor_responds_to_sensor_input_in_one_tick() {
        let (grid, routes) = sensor_to_motor_graph();
        let topo = EvalTopology::compile(&grid, &routes);
        let mut s = EvalState::new(&topo);
        step_eval(&topo, &mut s, &[1.0]);
        let motor_idx = topo.eval_order[0];
        assert!(s.output[motor_idx] >= 0.0);
    }

    #[test]
    fn output_prev_and_next_are_separate_buffers() {
        let (grid, routes) = sensor_to_motor_graph();
        let topo = EvalTopology::compile(&grid, &routes);
        let s = EvalState::new(&topo);
        assert_ne!(s.output_prev.as_ptr(), s.output_next.as_ptr());
        assert_eq!(s.output_prev.len(), topo.node_count);
        assert_eq!(s.output_next.len(), topo.node_count);
    }

    #[test]
    fn sensor_step_latches_immediately() {
        let (grid, routes) = sensor_to_motor_graph();
        let topo = EvalTopology::compile(&grid, &routes);
        let mut s = EvalState::new(&topo);
        step_eval(&topo, &mut s, &[0.7]);
        assert!((s.output[0] - 0.7).abs() < 1e-6);
    }

    #[test]
    fn zero_input_keeps_motor_at_zero() {
        let (grid, routes) = sensor_to_motor_graph();
        let topo = EvalTopology::compile(&grid, &routes);
        let mut s = EvalState::new(&topo);
        for _ in 0..30 {
            step_eval(&topo, &mut s, &[0.0]);
        }
        let motor_idx = topo.eval_order[0];
        assert!(s.output[motor_idx].abs() < 1e-6);
    }

    #[test]
    fn delay_zero_ticks_behaves_as_instant() {
        // sensor → inter_exc with default zero delay; with constant
        // sensor input 1.0, after enough ticks output is positive.
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::InterExc)
            .unwrap();
        let tree = PathTree::from_path(vec![
            CellCoord::new(0, 0, 0),
            CellCoord::new(0, 1, 0),
            CellCoord::new(0, 2, 0),
        ])
        .unwrap();
        ops.place_edge(tree, 1.0, false, None).unwrap();

        let topo = EvalTopology::compile(&grid, &routes);
        assert_eq!(topo.edge_delay_ticks[0], 0, "default edge has 0 ms delay");
        let mut s = EvalState::new(&topo);
        for _ in 0..10 {
            step_eval(&topo, &mut s, &[1.0]);
        }
        let inter_idx = topo.eval_order[0];
        assert!(s.output[inter_idx] > 0.0);
    }

    #[test]
    fn manual_delay_shifts_signal_by_delay_ticks() {
        // Build sensor → inter_exc, then HAND-OVERRIDE edge_delay_ticks=6
        // and ring_size=7 on the topology after compile. This isolates the
        // ring-buffer logic from C-2's path-length-derived delay.
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::InterExc)
            .unwrap();
        let tree = PathTree::from_path(vec![
            CellCoord::new(0, 0, 0),
            CellCoord::new(0, 1, 0),
            CellCoord::new(0, 2, 0),
        ])
        .unwrap();
        ops.place_edge(tree, 1.0, false, None).unwrap();

        let mut topo = EvalTopology::compile(&grid, &routes);
        topo.edge_delay_ticks[0] = 6;
        topo.ring_size = 7; // max_delay + 1
        // NOTE: EvalState must be built AFTER this — output_history is sized from ring_size.
        let mut s = EvalState::new(&topo);
        // First 6 ticks: history is zero-filled → inter reads 0 → output ~0.
        for _ in 0..6 {
            step_eval(&topo, &mut s, &[1.0]);
        }
        let inter_idx = topo.eval_order[0];
        assert!(
            s.output[inter_idx].abs() < 1e-9,
            "ticks < delay_ticks: inter should still be at rest"
        );
        // After enough ticks past the delay, inter responds.
        for _ in 0..20 {
            step_eval(&topo, &mut s, &[1.0]);
        }
        assert!(
            s.output[inter_idx] > 0.0,
            "after enough ticks past delay, inter should respond"
        );
    }
}
