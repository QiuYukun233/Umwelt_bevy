//! Build-loop viewer subtree (extracted from `examples/eval_viewer.rs`, PR1).
//! PR1 contains pure logic + tests only — no Bevy `Plugin` / `ViewerPluginGroup`
//! yet (that's PR2 once `Sim`/`CostReadout` can migrate too).

pub mod state;
pub mod history;
