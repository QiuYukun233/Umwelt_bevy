//! Bevy-free pure interaction logic for the build-loop UI (spec
//! `docs/superpowers/specs/2026-06-08-build-loop-refactor-design.md`). Unit-tested
//! under `cargo test --lib`.
//!
//! **One-way dependency invariant (spec §6 台账小结):** `build_ui` consumes
//! `core`/`routing` types READ-ONLY; the engine (`core`/`routing`/`eval`/`cost`)
//! never imports `build_ui`. This keeps it a respectful sibling module, not an
//! engine-coupling backdoor.

pub mod fixture;
pub mod hit_region;
pub mod keymap;
pub mod kind_policy;
pub mod orientation;
pub mod overlap;
pub mod routing_fsm;
pub mod viewer;
