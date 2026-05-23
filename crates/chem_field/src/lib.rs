pub mod core;
pub mod plugin;
pub mod debug_viz;

pub use core::channel::{Channel, CombineOp};
pub use core::contributor::{ChemicalPointSource, Contributor};
pub use core::field::Field;
pub use core::phase::{PhaseSchedule, PhaseSpec};
pub use core::scene::{ChemFieldScene, SceneBuilder};
pub use plugin::{ChemFieldPlugin, ChemFieldSceneRes};
