//! Build-loop viewer subtree (extracted from `examples/eval_viewer.rs`, PR1).
//! PR1 contains pure logic + tests only — no Bevy `Plugin` / `ViewerPluginGroup`
//! yet (that's PR2 once `Sim`/`CostReadout` can migrate too).

pub mod history;
pub mod input;
pub mod inspector_state;
pub mod state;
pub mod toast;
