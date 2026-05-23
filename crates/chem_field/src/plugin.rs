use crate::core::scene::ChemFieldScene;
use bevy::prelude::*;

#[derive(Resource, Deref, DerefMut)]
pub struct ChemFieldSceneRes(pub ChemFieldScene);

pub struct ChemFieldPlugin;

impl Plugin for ChemFieldPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, step_chem_field);
    }
}

fn step_chem_field(time: Res<Time>, scene: Option<ResMut<ChemFieldSceneRes>>) {
    if let Some(mut scene) = scene {
        scene.0.step(time.delta_secs());
    }
}
