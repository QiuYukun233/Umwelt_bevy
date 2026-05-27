//! C-3 v0.3 — Single-circuit evaluation layer.
//!
//! Spec: `docs/superpowers/specs/2026-05-27-bevy-subsystem-c3v3-eval-layer-design.md`.
//!
//! Ports `src/neural/batch.js:stepBatch` to Bevy. Single ant only (A = 1 hard-coded).

pub mod topology;
pub mod step;

pub use topology::EvalTopology;
pub use step::{EvalState, step_eval};
