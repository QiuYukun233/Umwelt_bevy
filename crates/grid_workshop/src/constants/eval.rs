//! C-3 v0.3 — Eval-layer timing + JS-port constants.
//!
//! Spec: `docs/superpowers/specs/2026-05-27-bevy-subsystem-c3v3-eval-layer-design.md` §3 + §4.
//!
//! **All scale/balance constants here are inherited from JS** (`src/neural/batch.js:39-53`
//! and `src/neural/constants.js`). Per spec §7 Q4 LOCKED, they are **inherited
//! PROVISIONAL**: ported as-is so the JS oracle stays valid; allowed to be retuned
//! after puzzles run if game-feel demands it, but retuning invalidates the oracle.
//! Do NOT change without re-deriving the oracle fixtures.

// ============================================================
// Time (spec §3)
// ============================================================

/// Fixed simulation step, in seconds. Mirrors JS `CONFIG.FIXED_DT` at
/// `src/config.js:12`. Pinning dt = 1/60 lets `delay_ms` round to whole
/// integer ticks (spec §3).
pub const EVAL_DT_SECONDS: f32 = 1.0 / 60.0;

/// Same value as milliseconds — used when converting `delay_ms` → tick count.
/// Mirrors JS `refDtMs = 1000/60` (`src/neural/batch.js:88`).
pub const EVAL_DT_MS: f32 = 1000.0 / 60.0;

/// Maximum axon delay in milliseconds. Beyond this, edges saturate at
/// `DELAY_MS_MAX_TICKS` (= 30 ticks @ 1/60). Mirrors JS
/// `DELAY_MS_MAX = 500` at `src/neural/constants.js:19`.
pub const DELAY_MS_MAX: f32 = 500.0;

// ============================================================
// Edge weight bounds (batch.js:39-40)
// ============================================================

pub const EDGE_WEIGHT_MIN: f32 = 0.1;
pub const EDGE_WEIGHT_MAX: f32 = 1.0;

// ============================================================
// Modulator gain envelope (batch.js:41-43)
// ============================================================

pub const MOD_GAIN_MIN: f32 = 0.1;
pub const MOD_GAIN_MAX: f32 = 3.0;
pub const MOD_GAIN_BASELINE: f32 = 1.0;

// ============================================================
// Inter-inh Matsuoka + PIR constants (batch.js:44-53)
// ============================================================
// Spec §7 Q4 LOCKED — these are the "调了很久的振荡器" knobs. Do not retune
// during the port; they are the reason the oscillator oracle reproduces.

/// Inhibitory drive amplification inside `inter_inh` (batch.js:44).
pub const W_INH: f32 = 2.0;

/// Scale applied to inhibitory input when accumulating h_rebound
/// (batch.js:485: `h += inhSum * 0.8 * dt`).
pub const PIR_ACCUM_SCALE: f32 = 0.8;

/// How much adaptation subtracts from the effective output (batch.js:45).
pub const ADAPT_SUBTRACT_SCALE: f32 = 0.6;

/// Clamp ceiling for the PIR h_rebound state (batch.js:46).
pub const MAX_H_REBOUND: f32 = 1.5;

/// Default per-kind tau in seconds (batch.js:47). Order matches `NeuronKind`
/// discriminant in `core::kind`: SensorOn, InterExc, InterInh, Modulator, Motor.
pub const DEFAULT_TAU_SENSOR: f32 = 0.5;
pub const DEFAULT_TAU_INTER_EXC: f32 = 3.0;
pub const DEFAULT_TAU_INTER_INH: f32 = 3.0;
pub const DEFAULT_TAU_MOD: f32 = 15.0;
pub const DEFAULT_TAU_MOTOR: f32 = 0.0;

/// Default tau for inter charging dynamics (batch.js:48). Currently unused
/// in the active branches (interInh uses tau_discharge for h decay, not
/// tau_charge), but kept here to match JS so future ports don't drift.
pub const DEFAULT_TAU_CHARGE: f32 = 4.0;

/// Time constant for h_rebound discharge when not accumulating
/// (batch.js:49, used in `h *= exp(-dt / TAU_DISCHARGE)`).
pub const DEFAULT_TAU_DISCHARGE: f32 = 10.0;

/// Coupling strength of h_rebound into drive (batch.js:50).
pub const DEFAULT_G_REBOUND: f32 = 7.0;

/// Subthreshold gate for PIR accumulation: `state < REBOUND_THRESHOLD`
/// + `inhSum > 0` → accumulate (batch.js:51 + L484).
pub const DEFAULT_REBOUND_THRESHOLD: f32 = 0.5;

// ============================================================
// Plasticity (constants.js:11-12)
// ============================================================

pub const LEARNING_RATE: f32 = 0.01;
pub const WEIGHT_DECAY_RATE: f32 = 0.001;

// ============================================================
// tau_adapt derivation: from CLAUDE.md "Post-inhibitory rebound" line +
// neural.js:70 `defaultTauAdaptForNode`: tau × 4.
// ============================================================

/// `tau_adapt = max(0.05, tau × 4)`. JS source: `neural.js:69-71`.
pub fn tau_adapt_for(tau: f32) -> f32 {
    (tau * 4.0).max(0.05)
}

// ============================================================
// Helper: delay_ms → integer tick count (spec §3)
// ============================================================

/// Round delay in ms to an integer tick count. Mirrors
/// `batch.js:230-235`: `Math.round(ms / refDtMs)`.
/// Saturates at the tick equivalent of `DELAY_MS_MAX`.
pub fn delay_ms_to_ticks(delay_ms: f32) -> i32 {
    let clamped = delay_ms.clamp(0.0, DELAY_MS_MAX);
    (clamped / EVAL_DT_MS).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dt_seconds_and_ms_consistent() {
        // f32 precision: 1.0/60.0 * 1000.0 != 1000.0/60.0 exactly (~1.9e-6 diff).
        assert!((EVAL_DT_MS - EVAL_DT_SECONDS * 1000.0).abs() < 1e-5);
    }

    #[test]
    fn delay_zero_is_zero_ticks() {
        assert_eq!(delay_ms_to_ticks(0.0), 0);
    }

    #[test]
    fn delay_one_dt_rounds_to_one_tick() {
        assert_eq!(delay_ms_to_ticks(EVAL_DT_MS), 1);
    }

    #[test]
    fn delay_above_max_saturates() {
        let max_ticks = (DELAY_MS_MAX / EVAL_DT_MS).round() as i32;
        assert_eq!(delay_ms_to_ticks(9999.0), max_ticks);
        assert_eq!(max_ticks, 30); // sanity: 500 / (1000/60) ≈ 30
    }

    #[test]
    fn tau_adapt_floor() {
        assert!((tau_adapt_for(3.0) - 12.0).abs() < 1e-6);
        assert!((tau_adapt_for(0.0) - 0.05).abs() < 1e-6);
    }
}
