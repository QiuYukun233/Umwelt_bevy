use bevy::prelude::*;
use grid_workshop::{
    CellCoord, EdgeOps, Grid, GridPlugin, GridRes, NeuronKind, PathTree, Routes,
    RoutesPlugin, RoutesRes,
};

#[test]
fn organ_static_reachable_through_app_resources() {
    let mut app = App::new();
    app.add_plugins((GridPlugin, RoutesPlugin));

    {
        let world = app.world_mut();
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

    app.update();

    let grid = &app.world().resource::<GridRes>().0;
    let routes = &app.world().resource::<RoutesRes>().0;
    let s = routes.organ_static(grid);

    assert_eq!(s.neuron_count, 2, "expected 2 neurons");
    assert!(s.total_volume_um3 > 0.0, "total_volume should be > 0");
    assert!(s.total_membrane_um2 > 0.0, "total_membrane should be > 0");
    assert!(s.total_static_pj_s > 0.0, "total_static should be > 0");
    assert!(s.max_path_delay_ms > 0.0, "max_delay should be > 0");
    assert_eq!(s.per_layer_hull_um2.len(), 1, "only layer 0 has cells");
}
