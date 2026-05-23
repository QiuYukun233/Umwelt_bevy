use crate::core::grid::Grid;
use bevy::prelude::*;

#[derive(Resource, Default, Deref, DerefMut)]
pub struct GridRes(pub Grid);

pub struct GridPlugin;

impl Plugin for GridPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GridRes>();
    }
}
