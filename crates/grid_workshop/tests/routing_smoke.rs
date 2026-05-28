use bevy::prelude::*;
use grid_workshop::{
    CellCoord, EdgeOps, GridPlugin, GridRes, NeuronKind, PathTree,
    RoutesPlugin, RoutesRes, Routes, Grid,
};

#[test]
fn routes_plugin_initializes_empty_resource() {
    let mut app = App::new();
    app.add_plugins((GridPlugin, RoutesPlugin));
    app.update();
    let routes = &app.world().resource::<RoutesRes>().0;
    assert_eq!(routes.edges().count(), 0);
}

#[test]
fn edge_ops_round_trip_through_app() {
    let mut app = App::new();
    app.add_plugins((GridPlugin, RoutesPlugin));
    {
        let world = app.world_mut();
        // Take both resources by value via std::mem::take to construct EdgeOps,
        // then put them back. This bypasses Bevy's mutual-borrow restriction
        // for two ResMut at once. In a real system, callers would build a
        // single system that takes both ResMut params.
        let mut grid_inner: Grid = {
            let mut grid_res = world.resource_mut::<GridRes>();
            std::mem::take(&mut grid_res.0)
        };

        let mut routes_inner: Routes = {
            let mut routes_res = world.resource_mut::<RoutesRes>();
            std::mem::take(&mut routes_res.0)
        };

        {
            let mut ops = EdgeOps::new(&mut grid_inner, &mut routes_inner);
            ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn).unwrap();
            ops.place_neuron(CellCoord::new(0, 2, 0), NeuronKind::Motor).unwrap();
            let t = PathTree::from_path(vec![
                CellCoord::new(0, 0, 0),
                CellCoord::new(0, 1, 0),
                CellCoord::new(0, 2, 0),
            ])
            .unwrap();
            ops.place_edge(t, 1.0, 1.0, false, None).unwrap();
        }

        world.resource_mut::<GridRes>().0 = grid_inner;
        world.resource_mut::<RoutesRes>().0 = routes_inner;
    }

    // Update runs the debug invariant validator system — must not panic.
    app.update();

    let routes = &app.world().resource::<RoutesRes>().0;
    assert_eq!(routes.edges().count(), 1);
}
