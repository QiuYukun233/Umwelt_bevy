//! C-3 物理常数。所有单位真实(μm、μm²、μm³、m/s、pJ/s)。
//!
//! 数值来源:`docs/superpowers/plans/2026-05-27-c3-constants-ledger.md`
//! (APPROVED 2026-05-27;每常数附 ESTIMATE 标记或文献引用)。
//!
//! # 强制项(宪法 §4 + C-3 spec §5.3 + ledger 分类节)
//!
//! 1. `velocity_m_s(d)` 和 `lambda_um(d)` 共享同一个 `sqrt(d / D_REF_UM)` 因子 ——
//!    这是 cable-theory 的"两面一根",同一根号不要拆开调。改一个必须同步改另一个。
//!
//! 2. 代谢挂**膜面积** ∝ d·len(本模块的 `K_MEMB_EDGE`、`P_MAINT_PER_MEMBRANE_AREA_PJ_S_UM2`)。
//!    体积 ∝ d²·len(`K_VOL_EDGE`、`vol_edge_um3`)**只算空间成本,不进代谢公式**。
//!    膜上有泵和漏电流,膜面积随 d 线性增长。两个不同幂次是对的,不要强行统一。
//!
//! 3. 突触维持(`P_MAINT_PER_SYNAPSE_PJ_S`)按端点数计,**与 d 无关**。
//!
//! 4. **静息功率不存成独立常数**。胞体静息 = 同一个膜密度 × 胞体膜面积,即
//!    `neuron_rest_pj_s() = NEURON_BODY_MEMB_UM2 × P_MAINT_PER_MEMBRANE_AREA_PJ_S_UM2`。
//!    一旦改膜密度,胞体 + 轴突同步随之改,语义统一。**不要回插 `P_REST_PER_NEURON_PJ_S`。**
//!
//! # 锁死的比例 vs 可调的标度(ledger 分类节)
//!
//! - **锁死(不要动)**:`√d`、`d`、`d²`、`exp(−x/λ)`、`K_VOL_EDGE = π/4`、`K_MEMB_EDGE = π`、突触与 d 无关。
//! - **可调(配比旋钮,游戏跑起来调,不要追真实脑的绝对数)**:各 pJ/s 绝对值、`V_REF_M_S` 的绝对值、rest:活动 比。
//!
//! 实现 task 注释里区分这两类:锁死项**不允许独立调整其中之一**(改一个必须同步改另一个);
//! 可调项是 game-feel 旋钮。

use std::f32::consts::PI;

// ============================================================
// A. 几何常数(公式定义,锁死)
// ============================================================

/// 圆截面常数:轴突横截面面积 = K_VOL_EDGE × d²,d 是直径。
pub const K_VOL_EDGE: f32 = PI / 4.0;

/// 圆柱侧面常数:轴突膜面积 = K_MEMB_EDGE × d × len。
pub const K_MEMB_EDGE: f32 = PI;

// ============================================================
// B. 标定锚(user APPROVED 2026-05-27)
// ============================================================

/// 单 cell 同层边长(x / y)。所有 μm 量从此伸缩。
/// 对齐 Drosophila medulla 列间距 / Kenyon cell 胞体尺度。
pub const CELL_PITCH_UM: f32 = 5.0;

/// 层间距(z 方向)。对齐 medulla M 层典型厚度 5–15 μm。
/// 整数比 LAYER_HEIGHT / CELL_PITCH = 2 让"换一层 ≈ 两同层 cell"心理可读。
pub const LAYER_HEIGHT_UM: f32 = 10.0;

// ============================================================
// C. 物理常数(ESTIMATE,见 ledger 各 §C.x 出处)
// ============================================================

/// 参考轴突直径 d₀。ESTIMATE: 昆虫 graded interneuron 中值(Burrows & Siegler 1978
/// 蝗虫电生理 + Niven et al. 2007 Drosophila photoreceptor 形态)。见 ledger §C.1。
pub const D_REF_UM: f32 = 1.0;

/// d = D_REF_UM 时的电紧张长度常数 λ₀。ESTIMATE: 由 Rall 1959 cable theory
/// λ = √(R_m·d / (4·R_i)) 在 R_m ≈ 10000 Ω·cm² / R_i ≈ 150 Ω·cm / d = 1 μm
/// 算得 ≈ 408 μm;取保守中值 300。Burrows & Siegler 1978 实验范围 200–600 μm。
/// 见 ledger §C.2。
pub const LAMBDA_REF_UM: f32 = 300.0;

/// d = D_REF_UM 时的传导速度 v₀。**PROVISIONAL** — 待求值层 dt 定后再定。
/// v ∝ √d 比例锁死;0.3 这个绝对值是 game-feel 旋钮(被动 cable ≈ 0.03 m/s,主动 ≈ 1 m/s,
/// 0.3 是折中)。见 ledger §C.3 PROVISIONAL 块。
///
/// MODEL FINDING (2026-05-28): at puzzle scale (5 μm cells, 16.7 ms ticks),
/// conduction delay is sub-tick (~1000 cells per tick), so `delay_ms_to_ticks`
/// is ~0 for any normal circuit. This model computes in the amplitude / slow-
/// dynamics regime (attenuation, oscillation, inhibition, gating), NOT fine
/// timing (coincidence / Reichardt detection). Don't design timing puzzles here.
pub const V_REF_M_S: f32 = 0.3;

/// 单神经元胞体体积(空间成本)。ESTIMATE: Kenyon cell d ≈ 5 μm 球体 = (π/6)·125 ≈ 65 μm³。
/// Bates et al. 2020 (eLife 9:e57443) Drosophila KC 胞体范围 30–100 μm³。见 ledger §C.4。
pub const NEURON_BODY_VOL_UM3: f32 = 65.0;

/// 单神经元胞体膜面积。ESTIMATE: 同 V_body 的 d ≈ 5 μm 球体,A = π·d² ≈ 78.54 μm²。
/// 见 ledger §C.5。
pub const NEURON_BODY_MEMB_UM2: f32 = 78.5;

/// 单神经元每单位激活(∈ [0,1])的活动功率。**PROVISIONAL** — rest:活动 比是调参旋钮。
/// 当前 rest ≈ 102 pJ/s,4× 比 → 400 pJ/s。游戏跑起来调。见 ledger §C.6 PROVISIONAL 块。
/// 注意:活动项在**运行时层**乘激活,不在 C-3 数据里。
pub const P_ACTIVITY_COEF_PER_NEURON_PJ_S: f32 = 400.0;

/// 每 μm² 膜面积的维持功率(代谢主项,胞体 + 轴突共享同一密度)。
/// ESTIMATE: 反算自典型静息漏电流 i_leak ≈ 2 μA/cm² × ΔV ≈ 70 mV ≈ 1.4 pJ/s/μm²;
/// Niven & Laughlin 2008 (J Exp Biol 211:1792) 报告昆虫光感受器 0.5–3 pJ/s/μm²。取 1.3。
/// 见 ledger §C.7。
pub const P_MAINT_PER_MEMBRANE_AREA_PJ_S_UM2: f32 = 1.3;

/// 单突触维持功率(按端点数计,与 d 无关)。ESTIMATE: 哺乳静息维持 5–14 pJ/s →
/// 缩昆虫面积 0.5× → 2.5–7;调高使突触代价在小器官里可见,取 200。可接受范围 50–500。
/// 见 ledger §C.8。
pub const P_MAINT_PER_SYNAPSE_PJ_S: f32 = 200.0;

// ============================================================
// D. √d / 物理 helper(spec §5.3;锁死项,改一个必须同步改另一个)
// ============================================================

/// λ(d) = LAMBDA_REF_UM × √(d / D_REF_UM)。单位 μm。
/// **共享 √d 与 `velocity_m_s` —— 不要独立调整其中之一。**
pub fn lambda_um(d_um: f32) -> f32 {
    LAMBDA_REF_UM * (d_um / D_REF_UM).sqrt()
}

/// v(d) = V_REF_M_S × √(d / D_REF_UM)。单位 m/s。
/// **共享 √d 与 `lambda_um` —— 不要独立调整其中之一。**
pub fn velocity_m_s(d_um: f32) -> f32 {
    V_REF_M_S * (d_um / D_REF_UM).sqrt()
}

/// 边体积(空间成本):K_VOL_EDGE × d² × len。**只算空间,不进代谢。**
pub fn vol_edge_um3(d_um: f32, pathlen_um: f32) -> f32 {
    K_VOL_EDGE * d_um * d_um * pathlen_um
}

/// 边膜面积(代谢驱动):K_MEMB_EDGE × d × len。
pub fn membrane_edge_um2(d_um: f32, pathlen_um: f32) -> f32 {
    K_MEMB_EDGE * d_um * pathlen_um
}

/// 延迟:pathlen → 信号穿越时间(ms)。pathlen 换算到米后除以速度,再 × 1000 转 ms。
pub fn delay_ms(d_um: f32, pathlen_um: f32) -> f32 {
    let pathlen_m = pathlen_um * 1.0e-6;
    pathlen_m / velocity_m_s(d_um) * 1.0e3
}

/// 衰减系数:exp(−pathlen / λ(d))。无量纲 ∈ (0, 1]。
pub fn attenuation_coef(d_um: f32, pathlen_um: f32) -> f32 {
    (-pathlen_um / lambda_um(d_um)).exp()
}

/// 单神经元静息功率(派生,非独立常数)。
/// 同一个膜密度 × 胞体膜面积 —— 与轴突维持共用规则(宪法 §4 + ledger §C.0)。
pub fn neuron_rest_pj_s() -> f32 {
    NEURON_BODY_MEMB_UM2 * P_MAINT_PER_MEMBRANE_AREA_PJ_S_UM2
}
