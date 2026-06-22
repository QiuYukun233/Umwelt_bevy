//! Snapshot history + Saved* DTOs (extracted from `examples/eval_viewer.rs`, PR1 Phase 1).
//!
//! `apply_undo`/`apply_redo` stay in the example until PR2 (they bridge to Sim/CostReadout,
//! which haven't migrated yet). The data layer + capture/restore live here so they can be
//! reused by harness tests in a future PR.

use bevy::prelude::Resource;
use serde::{Deserialize, Serialize};

use crate::{
    CellContents, CellCoord, EdgeOps, Grid, NeuronKind, PathEndpoint, PathTree, Routes,
};

// ── Save / undo DTO (example-owned; engine types get no serde derive) ──────────

/// A rough, unversioned snapshot of the whole circuit as primitives. Used for BOTH
/// the serde save file AND the undo/redo stacks. Restored by replaying through
/// `EdgeOps`, so the renderer (an occupancy reconciler) and `Sim` resync for free
/// and the load is validated by the same `place_*` path the tools use.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SavedCircuit {
    pub neurons: Vec<SavedNeuron>,
    pub edges: Vec<SavedEdge>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SavedNeuron {
    pub layer: i32,
    pub x: i32,
    pub y: i32,
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SavedEdge {
    /// Cell path as [layer, x, y] per cell.
    pub path: Vec<[i32; 3]>,
    pub d: f32,
    pub weight: f32,
    pub plastic: bool,
    pub mod_source: Option<[i32; 3]>,
}

/// Snapshot history. Cheap (circuits are tens of cells); a full DTO per edit.
#[derive(Resource, Default)]
pub struct History {
    pub undo: Vec<SavedCircuit>,
    pub redo: Vec<SavedCircuit>,
}

impl History {
    /// Record the pre-edit state. Call right before a mutation that should be
    /// undoable; clears the redo stack (new branch).
    pub fn record(&mut self, grid: &Grid, routes: &Routes) {
        self.undo.push(capture(grid, routes));
        self.redo.clear();
        if self.undo.len() > 100 {
            self.undo.remove(0); // bound memory; rough
        }
    }
}

pub fn kind_to_str(k: NeuronKind) -> &'static str {
    match k {
        NeuronKind::SensorOn => "sensor_on",
        NeuronKind::InterExc => "inter_exc",
        NeuronKind::InterInh => "inter_inh",
        NeuronKind::Modulator => "modulator",
        NeuronKind::Motor => "motor",
    }
}

pub fn str_to_kind(s: &str) -> Option<NeuronKind> {
    Some(match s {
        "sensor_on" => NeuronKind::SensorOn,
        "inter_exc" => NeuronKind::InterExc,
        "inter_inh" => NeuronKind::InterInh,
        "modulator" => NeuronKind::Modulator,
        "motor" => NeuronKind::Motor,
        _ => return None,
    })
}

/// Snapshot the grid + routes into the primitive DTO.
pub fn capture(grid: &Grid, routes: &Routes) -> SavedCircuit {
    let neurons = grid
        .occupied_cells()
        .filter_map(|(c, ct)| match ct {
            CellContents::Neuron(k) => Some(SavedNeuron {
                layer: c.layer,
                x: c.x,
                y: c.y,
                kind: kind_to_str(k).into(),
            }),
            _ => None,
        })
        .collect();
    let edges = routes
        .edges()
        .map(|(_id, e)| SavedEdge {
            path: e.tree.cells().iter().map(|c| [c.layer, c.x, c.y]).collect(),
            d: e.thickness_d,
            weight: e.weight,
            plastic: e.plastic,
            mod_source: e.mod_source.map(|m| {
                let c = m.coord();
                [c.layer, c.x, c.y]
            }),
        })
        .collect();
    SavedCircuit { neurons, edges }
}

/// Replace the live grid + routes with `saved`, replaying through `EdgeOps`. Removes
/// all current neurons (cascades their edges), then re-places all neurons, then all
/// edges. Order (neurons before edges) is required; HashMap order is harmless since
/// a valid layout has non-contending cells.
pub fn restore(saved: &SavedCircuit, grid: &mut Grid, routes: &mut Routes) {
    let existing: Vec<CellCoord> = grid
        .occupied_cells()
        .filter_map(|(c, ct)| matches!(ct, CellContents::Neuron(_)).then_some(c))
        .collect();
    {
        let mut ops = EdgeOps::new(grid, routes);
        for c in existing {
            let _ = ops.remove_neuron(c);
        }
    }
    {
        let mut ops = EdgeOps::new(grid, routes);
        for n in &saved.neurons {
            match str_to_kind(&n.kind) {
                Some(kind) => {
                    if let Err(e) = ops.place_neuron(CellCoord::new(n.layer, n.x, n.y), kind) {
                        bevy::log::warn!("[restore] place_neuron {:?} failed: {:?}", n, e);
                    }
                }
                None => bevy::log::warn!("[restore] unknown kind {:?}", n.kind),
            }
        }
    }
    {
        let mut ops = EdgeOps::new(grid, routes);
        for e in &saved.edges {
            let cells: Vec<CellCoord> =
                e.path.iter().map(|p| CellCoord::new(p[0], p[1], p[2])).collect();
            match PathTree::from_path(cells) {
                Ok(tree) => {
                    let ms = e
                        .mod_source
                        .map(|m| PathEndpoint(CellCoord::new(m[0], m[1], m[2])));
                    if let Err(err) = ops.place_edge(tree, e.d, e.weight, e.plastic, ms) {
                        bevy::log::warn!("[restore] place_edge failed: {:?}", err);
                    }
                }
                Err(err) => bevy::log::warn!("[restore] bad path {:?}: {:?}", e.path, err),
            }
        }
    }
}
