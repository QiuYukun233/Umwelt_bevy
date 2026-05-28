//! C-3 静态成本派生层(spec §3 / §4 / §5)。
//!
//! 纯函数 view:输入 (Grid, Routes, Edge, 常数),输出 *Static 类型。
//! 不缓存、不持久化、不挂 Bevy 系统(spec §3.4)。
//!
//! 静息功率从 `biology::neuron_rest_pj_s()` 派生(膜面积 × 密度,见 biology.rs 强制项 #4)。

use crate::constants::biology;
use crate::core::grid::Grid;
use crate::core::kind::CellContents;
use crate::routing::edge::Edge;
use crate::routing::routes::Routes;
use std::collections::BTreeMap;

// ============================================================
// Edge 的静态派生方法
// ============================================================

impl Edge {
    /// 树上所有 cell-邻接段长度之和(μm)。
    pub fn pathlen_total_um(&self) -> f32 {
        self.tree.pathlen_total_um()
    }

    /// 从 root 到指定 leaf 的 parent 链长度(μm)。
    pub fn pathlen_to_leaf_um(&self, leaf_idx: u16) -> f32 {
        self.tree.pathlen_to_leaf_um(leaf_idx)
    }

    /// 空间成本:K_VOL_EDGE × d² × pathlen_total(μm³)。
    pub fn volume_um3(&self) -> f32 {
        biology::vol_edge_um3(self.thickness_d, self.pathlen_total_um())
    }

    /// 代谢驱动:K_MEMB_EDGE × d × pathlen_total(μm²)。
    pub fn membrane_um2(&self) -> f32 {
        biology::membrane_edge_um2(self.thickness_d, self.pathlen_total_um())
    }

    /// 沿 root→leaf 的传导延迟(ms)。
    pub fn delay_ms_to_leaf(&self, leaf_idx: u16) -> f32 {
        biology::delay_ms(self.thickness_d, self.pathlen_to_leaf_um(leaf_idx))
    }

    /// 沿 root→leaf 的衰减系数 exp(−len/λ(d))。无量纲 ∈ (0, 1]。
    pub fn attenuation_to_leaf(&self, leaf_idx: u16) -> f32 {
        biology::attenuation_coef(self.thickness_d, self.pathlen_to_leaf_um(leaf_idx))
    }

    /// 边静态维持功率(pJ/s)= 膜面积维持 + 突触维持。
    pub fn static_power_pj_s(&self) -> f32 {
        let membrane = self.membrane_um2() * biology::P_MAINT_PER_MEMBRANE_AREA_PJ_S_UM2;
        let n_leaves = self.tree.leaves().count() as f32;
        let synapse = n_leaves * biology::P_MAINT_PER_SYNAPSE_PJ_S;
        membrane + synapse
    }
}

// ============================================================
// OrganStatic 聚合类型
// ============================================================

#[derive(Debug, Clone, PartialEq)]
pub struct OrganStatic {
    pub neuron_count: usize,
    pub total_volume_um3: f32,
    pub total_membrane_um2: f32,
    pub total_static_pj_s: f32,
    pub per_layer_hull_um2: BTreeMap<i32, f32>,
    pub layered_volume_um3: f32,
    pub max_path_delay_ms: f32,
}

impl Routes {
    /// spec §3.3:一次性算所有 organ 级量。静息项走 biology::neuron_rest_pj_s()。
    pub fn organ_static(&self, grid: &Grid) -> OrganStatic {
        // 1) 数神经元;累加胞体体积 / 膜面积 / 静息功率
        let mut neuron_count: usize = 0;
        let mut total_volume = 0.0_f32;
        let mut total_membrane = 0.0_f32;
        let mut total_static = 0.0_f32;
        let per_neuron_rest = biology::neuron_rest_pj_s();
        for (_coord, contents) in grid.occupied_cells() {
            if matches!(contents, CellContents::Neuron(_)) {
                neuron_count += 1;
                total_volume += biology::NEURON_BODY_VOL_UM3;
                total_membrane += biology::NEURON_BODY_MEMB_UM2;
                total_static += per_neuron_rest;
            }
        }

        // 2) 累加 edge 体积 / 膜面积 / 静态功率,顺手求 max delay
        let mut max_delay = 0.0_f32;
        for (_eid, edge) in self.edges() {
            total_volume += edge.volume_um3();
            total_membrane += edge.membrane_um2();
            total_static += edge.static_power_pj_s();
            for (leaf_idx, _coord) in edge.tree.leaves() {
                let d = edge.delay_ms_to_leaf(leaf_idx);
                if d > max_delay {
                    max_delay = d;
                }
            }
        }

        // 3) 逐层凸包(含 wire 线格,宪法 §1)
        let per_layer_hull_um2 = compute_per_layer_hulls(grid, self);
        let layered_volume = per_layer_hull_um2
            .values()
            .map(|a| a * biology::LAYER_HEIGHT_UM)
            .sum();

        OrganStatic {
            neuron_count,
            total_volume_um3: total_volume,
            total_membrane_um2: total_membrane,
            total_static_pj_s: total_static,
            per_layer_hull_um2,
            layered_volume_um3: layered_volume,
            max_path_delay_ms: max_delay,
        }
    }
}

// ============================================================
// 凸包(Andrew monotone chain)
// ============================================================

/// 每层占用 cell 集合 → 投影到 (x, y) → 2D 凸包 → 面积(μm²)。
/// **占用 = Grid 神经元 + Edge 所有 cells(含 wire)**;宪法 §1 行 13。
fn compute_per_layer_hulls(grid: &Grid, routes: &Routes) -> BTreeMap<i32, f32> {
    use std::collections::HashMap;
    let mut per_layer: HashMap<i32, Vec<(i32, i32)>> = HashMap::new();
    for (coord, _) in grid.occupied_cells() {
        per_layer.entry(coord.layer).or_default().push((coord.x, coord.y));
    }
    for (_eid, edge) in routes.edges() {
        for c in edge.tree.cells() {
            per_layer.entry(c.layer).or_default().push((c.x, c.y));
        }
    }
    let mut result = BTreeMap::new();
    for (layer, mut pts) in per_layer {
        pts.sort();
        pts.dedup();
        result.insert(layer, hull_area_um2(&pts));
    }
    result
}

/// 输入整数 cell 坐标 (x, y),返回凸包面积(μm²)。0/1/2 点退化为 0。
fn hull_area_um2(pts: &[(i32, i32)]) -> f32 {
    if pts.len() < 3 {
        return 0.0;
    }
    let hull = convex_hull(pts);
    if hull.len() < 3 {
        return 0.0;
    }
    let mut sum: i64 = 0;
    for i in 0..hull.len() {
        let (x1, y1) = hull[i];
        let (x2, y2) = hull[(i + 1) % hull.len()];
        sum += (x1 as i64) * (y2 as i64) - (x2 as i64) * (y1 as i64);
    }
    let area_cells_sq = (sum.abs() as f32) * 0.5;
    let pitch = biology::CELL_PITCH_UM;
    area_cells_sq * pitch * pitch
}

/// Andrew monotone chain。返回 CCW 凸包顶点序列(不含重复终点)。
fn convex_hull(pts: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut p = pts.to_vec();
    p.sort();
    p.dedup();
    if p.len() <= 1 {
        return p;
    }
    let mut lower: Vec<(i32, i32)> = Vec::new();
    for &pt in &p {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], pt) <= 0 {
            lower.pop();
        }
        lower.push(pt);
    }
    let mut upper: Vec<(i32, i32)> = Vec::new();
    for &pt in p.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], pt) <= 0 {
            upper.pop();
        }
        upper.push(pt);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn cross(o: (i32, i32), a: (i32, i32), b: (i32, i32)) -> i64 {
    ((a.0 - o.0) as i64) * ((b.1 - o.1) as i64) - ((a.1 - o.1) as i64) * ((b.0 - o.0) as i64)
}

// ============================================================
// Tests
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::coord::CellCoord;
    use crate::core::kind::NeuronKind;
    use crate::routing::path_tree::PathTree;

    fn c(layer: i32, x: i32, y: i32) -> CellCoord {
        CellCoord::new(layer, x, y)
    }

    fn simple_edge() -> Edge {
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        Edge { tree, thickness_d: biology::D_REF_UM, weight: 1.0, plastic: false, mod_source: None }
    }

    fn simple_grid_with_two_neurons() -> Grid {
        let mut g = Grid::new();
        g.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        g.place(c(0, 2, 0), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        g
    }

    #[test]
    fn delay_at_d_ref_no_sqrt_factor() {
        let edge = simple_edge();
        let leaf = edge.tree.leaves().last().unwrap().0;
        let pathlen = edge.pathlen_to_leaf_um(leaf);
        let expected = (pathlen * 1e-6) / biology::V_REF_M_S * 1e3;
        let got = edge.delay_ms_to_leaf(leaf);
        assert!((got - expected).abs() < 1e-3, "got {} expected {}", got, expected);
    }

    #[test]
    fn lambda_doubles_at_d_quadrupled() {
        let l_ref = biology::lambda_um(biology::D_REF_UM);
        let l_4d = biology::lambda_um(4.0 * biology::D_REF_UM);
        assert!((l_4d / l_ref - 2.0).abs() < 1e-3);
    }

    #[test]
    fn attenuation_at_lambda_is_inv_e() {
        let d = biology::D_REF_UM;
        let lam = biology::lambda_um(d);
        let a = biology::attenuation_coef(d, lam);
        assert!((a - (-1.0_f32).exp()).abs() < 1e-3);
    }

    #[test]
    fn attenuation_at_zero_is_one() {
        let a = biology::attenuation_coef(biology::D_REF_UM, 0.0);
        assert!((a - 1.0).abs() < 1e-6);
    }

    #[test]
    fn volume_quadruples_when_d_doubles() {
        let edge = simple_edge();
        let v1 = edge.volume_um3();
        let edge2 = Edge { thickness_d: 2.0 * edge.thickness_d, ..simple_edge() };
        let v2 = edge2.volume_um3();
        assert!((v2 / v1 - 4.0).abs() < 1e-3);
    }

    #[test]
    fn membrane_doubles_when_d_doubles() {
        // 显式守护宪法 §4 行 60 "两个不同幂次"。
        let edge = simple_edge();
        let m1 = edge.membrane_um2();
        let edge2 = Edge { thickness_d: 2.0 * edge.thickness_d, ..simple_edge() };
        let m2 = edge2.membrane_um2();
        assert!((m2 / m1 - 2.0).abs() < 1e-3);
    }

    #[test]
    fn synapse_maint_independent_of_d() {
        // 突触维持与 d 无关(spec §5.3 强制项 3)
        let n_leaves = simple_edge().tree.leaves().count() as f32;
        let expected = n_leaves * biology::P_MAINT_PER_SYNAPSE_PJ_S;
        let edge_thin = simple_edge();
        let edge_fat = Edge { thickness_d: 4.0 * edge_thin.thickness_d, ..simple_edge() };
        let synapse_thin = edge_thin.static_power_pj_s()
            - edge_thin.membrane_um2() * biology::P_MAINT_PER_MEMBRANE_AREA_PJ_S_UM2;
        let synapse_fat = edge_fat.static_power_pj_s()
            - edge_fat.membrane_um2() * biology::P_MAINT_PER_MEMBRANE_AREA_PJ_S_UM2;
        assert!((synapse_thin - expected).abs() < 1e-4);
        assert!((synapse_fat - expected).abs() < 1e-4);
    }

    #[test]
    fn organ_static_two_neurons_one_edge_hand_account() {
        let grid = simple_grid_with_two_neurons();
        let mut routes = Routes::new();
        let tree = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0), c(0, 2, 0)]).unwrap();
        routes
            .place_edge(&grid, tree, biology::D_REF_UM, 1.0, false, None)
            .unwrap();

        let s = routes.organ_static(&grid);
        assert_eq!(s.neuron_count, 2);
        // total volume = 2 × body_vol + edge_vol(2 cell × CELL_PITCH)
        let edge_vol = biology::vol_edge_um3(biology::D_REF_UM, 2.0 * biology::CELL_PITCH_UM);
        let expected_total_vol = 2.0 * biology::NEURON_BODY_VOL_UM3 + edge_vol;
        assert!((s.total_volume_um3 - expected_total_vol).abs() < 1e-3);
        // hull: 3 个 layer=0 cell 共线 → 面积 = 0
        assert_eq!(s.per_layer_hull_um2.len(), 1);
        assert!(s.per_layer_hull_um2[&0].abs() < 1e-6);
        // layered volume = 0(no area)
        assert!(s.layered_volume_um3.abs() < 1e-6);
        // max delay > 0
        assert!(s.max_path_delay_ms > 0.0);
        // static power 非负
        assert!(s.total_static_pj_s > 0.0);
    }

    #[test]
    fn hull_area_non_colinear_triangle() {
        let pts = vec![(0, 0), (4, 0), (0, 3)];
        let area = hull_area_um2(&pts);
        // 整数三角形 shoelace area = |4·3 − 0·0|/2 = 6;乘 pitch²
        let expected = 6.0 * biology::CELL_PITCH_UM * biology::CELL_PITCH_UM;
        assert!((area - expected).abs() < 1e-3);
    }

    #[test]
    fn hull_includes_wire_cells_sprawling_increases_hull() {
        // 两神经元同层近邻 → hull 0(共线);加一条远绕路径 wire → hull 严格变大。
        let mut grid = Grid::new();
        grid.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        grid.place(c(0, 1, 0), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        let mut routes_short = Routes::new();
        let short = PathTree::from_path(vec![c(0, 0, 0), c(0, 1, 0)]).unwrap();
        routes_short.place_edge(&grid, short, biology::D_REF_UM, 1.0, false, None).unwrap();
        let s_short = routes_short.organ_static(&grid);
        let hull_short = s_short.per_layer_hull_um2[&0];

        let mut grid2 = Grid::new();
        grid2.place(c(0, 0, 0), CellContents::Neuron(NeuronKind::SensorOn)).unwrap();
        grid2.place(c(0, 1, 0), CellContents::Neuron(NeuronKind::Motor)).unwrap();
        let mut routes_long = Routes::new();
        // 绕一圈:0,0,0 -> (0,0..5) -> (0,5,5) -> (0,5,0) -> (0,1,0)
        let long = PathTree::from_path(vec![
            c(0, 0, 0), c(0, 0, 1), c(0, 0, 2), c(0, 0, 3), c(0, 0, 4), c(0, 0, 5),
            c(0, 1, 5), c(0, 2, 5), c(0, 3, 5), c(0, 4, 5), c(0, 5, 5),
            c(0, 5, 4), c(0, 5, 3), c(0, 5, 2), c(0, 5, 1), c(0, 5, 0),
            c(0, 4, 0), c(0, 3, 0), c(0, 2, 0), c(0, 1, 0),
        ])
        .unwrap();
        routes_long.place_edge(&grid2, long, biology::D_REF_UM, 1.0, false, None).unwrap();
        let s_long = routes_long.organ_static(&grid2);
        let hull_long = s_long.per_layer_hull_um2[&0];
        assert!(hull_long > hull_short);
    }
}
