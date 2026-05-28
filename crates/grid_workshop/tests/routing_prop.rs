use grid_workshop::{
    CellCoord, EdgeOps, Grid, NeuronKind, PathEndpoint, PathTree, Routes,
};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Op {
    PlaceNeuron { coord: (i32, i32, i32), kind: NeuronKindTag },
    RemoveNeuron { coord: (i32, i32, i32) },
    PlaceEdge { path: Vec<(i32, i32, i32)>, plastic_with_mod: Option<(i32, i32, i32)> },
    ReplaceKind { coord: (i32, i32, i32), new_kind: NeuronKindTag },
}

#[derive(Debug, Clone, Copy)]
enum NeuronKindTag { S, IE, II, Mod, Mot }

impl From<NeuronKindTag> for NeuronKind {
    fn from(t: NeuronKindTag) -> Self {
        match t {
            NeuronKindTag::S => NeuronKind::SensorOn,
            NeuronKindTag::IE => NeuronKind::InterExc,
            NeuronKindTag::II => NeuronKind::InterInh,
            NeuronKindTag::Mod => NeuronKind::Modulator,
            NeuronKindTag::Mot => NeuronKind::Motor,
        }
    }
}

fn coord_strategy() -> impl Strategy<Value = (i32, i32, i32)> {
    // 小范围便于多神经元拥挤(强迫共享端点 / 共享邻格冲突场景)
    (-2i32..3, -2i32..3, -2i32..3)
}

fn kind_strategy() -> impl Strategy<Value = NeuronKindTag> {
    prop_oneof![
        Just(NeuronKindTag::S),
        Just(NeuronKindTag::IE),
        Just(NeuronKindTag::II),
        Just(NeuronKindTag::Mod),
        Just(NeuronKindTag::Mot),
    ]
}

fn path_strategy() -> impl Strategy<Value = Vec<(i32, i32, i32)>> {
    // start + 1..6 random 6-neighbor steps
    (coord_strategy(), prop::collection::vec(0u8..6, 1..6)).prop_map(|(start, steps)| {
        let mut path = vec![start];
        let (mut l, mut x, mut y) = start;
        for s in steps {
            match s {
                0 => x += 1,
                1 => x -= 1,
                2 => y += 1,
                3 => y -= 1,
                4 => l += 1,
                _ => l -= 1,
            }
            path.push((l, x, y));
        }
        path
    })
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (coord_strategy(), kind_strategy()).prop_map(|(c, k)| Op::PlaceNeuron { coord: c, kind: k }),
        2 => coord_strategy().prop_map(|c| Op::RemoveNeuron { coord: c }),
        3 => (path_strategy(), prop::option::of(coord_strategy())).prop_map(|(p, m)| Op::PlaceEdge { path: p, plastic_with_mod: m }),
        1 => (coord_strategy(), kind_strategy()).prop_map(|(c, k)| Op::ReplaceKind { coord: c, new_kind: k }),
    ]
}

fn to_coord(t: (i32, i32, i32)) -> CellCoord {
    CellCoord::new(t.0, t.1, t.2)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]
    #[test]
    fn random_ops_keep_invariants(ops in prop::collection::vec(op_strategy(), 5..40)) {
        let mut grid = Grid::new();
        let mut routes = Routes::new();
        for op in ops {
            {
                let mut e = EdgeOps::new(&mut grid, &mut routes);
                match op {
                    Op::PlaceNeuron { coord, kind } => {
                        let _ = e.place_neuron(to_coord(coord), kind.into());
                    }
                    Op::RemoveNeuron { coord } => {
                        let _ = e.remove_neuron(to_coord(coord));
                    }
                    Op::PlaceEdge { path, plastic_with_mod } => {
                        let cells: Vec<CellCoord> = path.into_iter().map(to_coord).collect();
                        let tree = match PathTree::from_path(cells) {
                            Ok(t) => t,
                            Err(_) => continue,
                        };
                        let mod_src = plastic_with_mod.map(|c| PathEndpoint(to_coord(c)));
                        let plastic = mod_src.is_some();
                        let _ = e.place_edge(tree, 1.0, 1.0, plastic, mod_src);
                    }
                    Op::ReplaceKind { coord, new_kind } => {
                        let _ = e.replace_kind(to_coord(coord), new_kind.into());
                    }
                }
            }
            // After each op, invariants must hold
            routes
                .validate_invariants(&grid)
                .expect("invariant broken mid-sequence");
        }
    }
}
