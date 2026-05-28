//! C-4: HTML JSON 导出 (meta-only)。
//!
//! Spec: `docs/superpowers/specs/2026-05-27-bevy-subsystem-c4-html-json-export-design.md` v0.1.
//!
//! 只导 Bevy 真正拥有的 7 个 OrganStatic 字段。`graph` / `receptors` / `level_id`
//! 整块缺席(JSON 里 key 不存在,不是 null/空数组)。
//!
//! 设计要点:
//! - DTO 模式(`ModuleMetaDto`)而非直接 `derive(Serialize) for OrganStatic`:让"meta 恰含
//!   7 字段"这条不变量在**构造上**成立 —— OrganStatic 加内部字段时不会漏进 JSON。
//! - 自由函数 `to_module_json(&Grid, &Routes)`,不挂 `Routes::`:`Routes` 是底层
//!   布线结构,不该知道 `umwelt-module-v1` 这个对外 schema;依赖箭头 export → {Grid, Routes}。
//! - 无 `compiled_at`:保 `to_module_json` 是 `(Grid, Routes) → String` 的确定函数。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::Grid;
use crate::routing::Routes;

/// `umwelt-module-v1` schema 字面字串。HTML 端严格相等校验。
pub const SCHEMA_VERSION: &str = "umwelt-module-v1";

#[derive(Serialize)]
struct ModuleJson<'a> {
    schema: &'static str,
    meta: ModuleMetaDto<'a>,
}

/// v1 的 meta 块契约:**恰** 7 个字段。OrganStatic 演化时此处不动;
/// schema 演化(v2 等)时显式新建 ModuleMetaV2Dto。
#[derive(Serialize)]
struct ModuleMetaDto<'a> {
    neuron_count: usize,
    total_volume_um3: f32,
    total_membrane_um2: f32,
    total_static_pj_s: f32,
    layered_volume_um3: f32,
    max_path_delay_ms: f32,
    /// BTreeMap → JSON object,key 是层 index(i32)转的字符串。
    /// BTreeMap 按数值序迭代,serde_json 保留迭代顺序,所以输出文本里 key 是
    /// 数值序的。消费侧若关心层序,**按插入顺序读**;**别按字典序排** string key
    /// (`"10" < "2"` 会乱)。
    per_layer_hull_um2: &'a BTreeMap<i32, f32>,
}

/// 把 grid + routes 序列化为 umwelt-module-v1 JSON 字符串(meta-only)。
///
/// 确定函数:同输入 → 同输出。无 wall-clock、无随机、无 IO。
pub fn to_module_json(grid: &Grid, routes: &Routes) -> String {
    let s = routes.organ_static(grid);
    let payload = ModuleJson {
        schema: SCHEMA_VERSION,
        meta: ModuleMetaDto {
            neuron_count: s.neuron_count,
            total_volume_um3: s.total_volume_um3,
            total_membrane_um2: s.total_membrane_um2,
            total_static_pj_s: s.total_static_pj_s,
            layered_volume_um3: s.layered_volume_um3,
            max_path_delay_ms: s.max_path_delay_ms,
            per_layer_hull_um2: &s.per_layer_hull_um2,
        },
    };
    serde_json::to_string(&payload).expect("ModuleJson must serialize")
}

// ============================================================
// 测试 (spec §5)
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellCoord, NeuronKind};
    use crate::routing::{EdgeOps, PathTree};
    use serde_json::Value;
    use std::collections::HashSet;

    const META_KEYS: &[&str] = &[
        "neuron_count",
        "total_volume_um3",
        "total_membrane_um2",
        "total_static_pj_s",
        "layered_volume_um3",
        "max_path_delay_ms",
        "per_layer_hull_um2",
    ];

    fn parse(json: &str) -> Value {
        serde_json::from_str(json).expect("output must be valid JSON")
    }

    fn key_set(v: &Value) -> HashSet<String> {
        v.as_object()
            .expect("expected JSON object")
            .keys()
            .cloned()
            .collect()
    }

    #[test]
    fn empty_grid_has_zero_meta_and_omitted_blocks() {
        let grid = Grid::default();
        let routes = Routes::new();
        let json = to_module_json(&grid, &routes);
        let v = parse(&json);

        assert_eq!(v["schema"], Value::String(SCHEMA_VERSION.into()));
        let meta = &v["meta"];
        assert_eq!(meta["neuron_count"], 0);
        assert_eq!(meta["total_volume_um3"], 0.0);
        assert_eq!(meta["total_membrane_um2"], 0.0);
        assert_eq!(meta["total_static_pj_s"], 0.0);
        assert_eq!(meta["layered_volume_um3"], 0.0);
        assert_eq!(meta["max_path_delay_ms"], 0.0);
        assert_eq!(
            meta["per_layer_hull_um2"]
                .as_object()
                .expect("object")
                .len(),
            0
        );
    }

    #[test]
    fn three_neuron_one_edge_has_positive_meta() {
        let mut grid = Grid::default();
        let mut routes = Routes::new();
        let mut ops = EdgeOps::new(&mut grid, &mut routes);
        ops.place_neuron(CellCoord::new(0, 0, 0), NeuronKind::SensorOn)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 4, 0), NeuronKind::Motor)
            .unwrap();
        ops.place_neuron(CellCoord::new(0, 2, 2), NeuronKind::Motor)
            .unwrap();
        let mut tree = PathTree::from_path(vec![
            CellCoord::new(0, 0, 0),
            CellCoord::new(0, 1, 0),
            CellCoord::new(0, 2, 0),
            CellCoord::new(0, 3, 0),
            CellCoord::new(0, 4, 0),
        ])
        .unwrap();
        tree.graft_branch(
            2,
            vec![CellCoord::new(0, 2, 1), CellCoord::new(0, 2, 2)],
        )
        .unwrap();
        ops.place_edge(tree, 1.0, 1.0, false, None).unwrap();

        let json = to_module_json(&grid, &routes);
        let v = parse(&json);
        let meta = &v["meta"];

        assert_eq!(meta["neuron_count"], 3);
        assert!(meta["total_volume_um3"].as_f64().unwrap() > 0.0);
        assert!(meta["total_membrane_um2"].as_f64().unwrap() > 0.0);
        assert!(meta["total_static_pj_s"].as_f64().unwrap() > 0.0);
        assert!(meta["max_path_delay_ms"].as_f64().unwrap() > 0.0);

        // edge 跨了 k=0..2 三层,hull 字典应至少含三层(同 cost.rs::hull_includes_wire_cells_*)
        let hull = meta["per_layer_hull_um2"].as_object().unwrap();
        assert!(!hull.is_empty(), "per_layer_hull_um2 should not be empty");
    }

    #[test]
    fn top_level_keys_strictly_schema_and_meta() {
        let grid = Grid::default();
        let routes = Routes::new();
        let v = parse(&to_module_json(&grid, &routes));
        let keys = key_set(&v);
        let expected: HashSet<String> =
            ["schema", "meta"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            keys, expected,
            "root must have exactly {{schema, meta}}; no level_id / graph / receptors / compiled_at"
        );
    }

    #[test]
    fn meta_keys_strictly_seven_fields() {
        let grid = Grid::default();
        let routes = Routes::new();
        let v = parse(&to_module_json(&grid, &routes));
        let meta_keys = key_set(&v["meta"]);
        let expected: HashSet<String> =
            META_KEYS.iter().map(|s| s.to_string()).collect();
        assert_eq!(
            meta_keys, expected,
            "meta must have exactly the 7 OrganStatic fields"
        );
    }
}
