//! C-2: routing / edge model.
//!
//! Spec: `docs/superpowers/specs/2026-05-26-bevy-subsystem-c2-routing-design.md` v0.2.
//! Constitution: `docs/umwelt_design_constitution.md` §1–§5.

pub mod ids;
pub mod path_tree;
pub mod edge;
pub mod routes;
pub mod ops;
pub mod plugin;
pub mod render;

// pub-use 待后续 task 逐步加回 — 见每 task 的 Step "更新 mod.rs"。
