use crate::routing::routes::Routes;
use bevy::prelude::*;

#[cfg(debug_assertions)]
use crate::plugin::GridRes;

#[derive(Resource, Default, Deref, DerefMut)]
pub struct RoutesRes(pub Routes);

pub struct RoutesPlugin;

impl Plugin for RoutesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RoutesRes>();

        #[cfg(debug_assertions)]
        app.add_systems(Update, validate_invariants_in_debug);
    }
}

#[cfg(debug_assertions)]
fn validate_invariants_in_debug(grid: Res<GridRes>, routes: Res<RoutesRes>) {
    if let Err(e) = routes.0.validate_invariants(&grid.0) {
        panic!("Routes invariant broken: {}", e);
    }
}
