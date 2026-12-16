//! Stem World Sim — Sprint 11 kernel catalog ingest (closed basin).
//!
//! Water mass (A = 1): M = h_surf + sum_i (theta_i * L_i)
//! Grid mass: sum of column M. Closed basin: M + et_lost() + extract_lost() == mass ever added.
//! Tick order: infiltrate → pond → soil → lake_snap → at_rest/awake prune; advance clock;
//! then (S19: every step) ET → occupants → lake_snap → filters → growth → stores → seed.
//! Hydro + sinks visit observed-chunk cells ∪ awake set. CHUNK=8; ignore allowed while moving.
//! Rain / add_occupant / flux / catch_up wake cell+4-nbrs.
//! After a tick, at_rest cells whose 4-neighbors are also at_rest leave the awake set.
//! Pond: every lower-H 4-neighbor with ΔH > H_REST, weights ∝ ΔH, each edge ≤ R_MAX
//! and ≤ 0.5 ΔH; donor-scale then receiver-cap; drop V ≤ V_REST. Mass conserved.
//! Soil percolate/lateral: V = min(old cap, unused pore room on receiver); unused=0 ⇒ V=0;
//! blocked volume is NOT converted into pond inside the soil pass.
//! Lake snap: 4-connected components with h > V_REST and intra |ΔH| ≤ H_REST snap to
//! mean H* with Σh conserved; mark snapped cells at_rest. S04 sleep kept.
//! ET: pond first (E_OPEN) else top-layer soil (E_SOIL, may go below θ_fc); skip ≤ V_REST.
//! ET shade: C = min(C_MAX, 1-Π(1-α)) over living alphas; E_eff = E*(1-C). PlantStub alpha 0.25; ET uses alpha_for.
//! Occupants: per-cell list ≤ MAX_OCCUPANTS; PlantStub uptake by root mask; wilt at T_WILT.
//! Catalog: typed OccupantParams from embedded kernel_catalog.csv; root_mask by depth/form.
//! S12/S12.1: world climate (T_air_c, rain_year_mm); live plant/tick use T only;
//! catch_up may still apply rain_year vs EcoCrop. Hydro: waterlog/submerge from drain_ok+height.
//! S13/S13.1/S13.2: height-band light L0=1, H_BAND=0.05; overlap cover T=max(T_MIN,1-min(C_MAX,1-Π(1-α))); dark kill T_DARK; ET same C.
//! S14/S14.1/S14.2: height_frac growth; alpha_eff=α·h²; plant_taxon mature; seedling H0; f_L from shade L_opt;
//! f_w from rooted s + drain_ok (wetland/xeric/mesic) and pond factor; wilted => 0;
//! growth once/live tick after light; catch_up advances height_frac once per calendar block (same Δ0·f_L·f_w·f_T).
//! S15: band load A_b=Σ(α·h²) in crown H_BAND; A_b>1 → s_b=1/A_b scales α_eff+uptake then S13.2; T_CROWD thin.
//! S16.2: tree/shrub canopy bucket — A_canopy=Σ(α·h²) over living form∈{tree,shrub} on the tile;
//! A_canopy>1 → s=1/A_canopy on their α_eff+uptake; T_CROWD thin weakest in bucket. Herbs keep H_BAND bands
//! (herb-only A_b). S16.3: the bucket is split into height layers (|Δh| ≤ max(1 m, 0.25·max h),
//! transitive); each layer has its own A_L, s_L and crowd thin. Light still walks H_BAND bands top-down using each member's compressed α.
//! S16: seed rain — fertile (alive, height_frac≥F=0.5) one attempt/tick after growth; dispersal wind|animal→NESW+same, water→same|pond|lower-z, else same; seedling H0.
//! catch_up(K, rain): optional source dump; then K of the same step as live (S19).
//! catch_up_chunk: same calendar on one chunk + 1-cell halo; other chunks unchanged.
//! Unique-min-H chute revoked. Capillary stays.
//! S18: one clock. A tick lasts tick_dt base units (DT_BASE_S = 1 day = the prior implicit tick; default 1).
//! Every per-tick rate scales by dt: I_max, D_max, R_MAX, E_OPEN, E_SOIL, uptake, growth Δ0. Flux rest floor
//! V_REST·min(dt,1). Stress counters still count steps (thresholds unchanged). Continuous rain adds
//! rain to each observed-chunk cell at the start of every live tick (S19: rain_per_day_m·dt per step).
//! Roots: r = root_depth_m·height_frac; layer k is reached iff the catalog mask has k and top_k < r
//! (layer 0 always). Uptake and f_w use only reached layers. No catalog depth → catalog mask as before.
//! S19: a step only advances the clock; no rule reads the step count. The N_ET gate is gone: hydro, ET,
//! uptake and every nutrient flux run every step scaled by tick_dt (legacy per-batch amounts E_OPEN,
//! E_SOIL, uptake_max are per N_ET days, so rate/day = amount/N_ET). catch_up(K) = K of the same step.
//! Rain is rain_per_day_m (step adds r·dt). Seed: one attempt per elapsed day (≤ MAX_OCCUPANTS per step).
//! Nutrient stores: each occupant carries a need list (id, source, use/day, capacity days). A step
//! recharges each store from its source and spends use·dt; any empty store kills; on death remaining
//! water → soil, soil-pool nutrients → their pool, air nutrients → air. Energy is not returned.
//! Sources: SoilWater (hydro), Light (canopy light ≥ L_min), Air (world pool; when submerged only via the
//! tile dissolved pool if takes_dissolved), SoilPool (tile pool keyed by nutrient id; nitrogen this sprint).
//! S19.1: stores are water, energy, nitrogen (no co2 store). Conditions are computed each step, not
//! stored: L (light ≥ L_min), CO2 (air; submerged only via the tile carbon pool if takes_dissolved),
//! root O2 (not waterlogged, or takes_dissolved; catalog plants only), T (envelope). Fixation (energy
//! recharge) needs L, CO2, T and a non-empty water store; submerged fixation draws the carbon pool 1:1.
//! Root O2 closed → no soil water or soil-pool uptake that step. Respiration (energy use) every step.

/// Absolute / relative tolerance for water-mass comparisons (f64).
use smallvec::SmallVec;
use std::collections::{BTreeMap, HashMap, HashSet};

pub mod catalog;
pub use catalog::{
    root_mask_from_depth, Catalog, CatalogError, Form, OccupantParams, ShadeClass,
};

pub const MASS_EPSILON: f64 = 1e-9;

/// Max pond flux per edge per tick (metres water, A = 1). S03.3.
pub const R_MAX: f64 = 0.15;

/// Pond edge ignored if ΔH ≤ H_REST (metres). S04.
pub const H_REST: f64 = 0.02;

/// Soil / infiltrate / drain flux ignored if |V| ≤ V_REST (metres water). S04.
pub const V_REST: f64 = 1e-4;

/// Pond evaporation depth per ET-step (metres). S05.
pub const E_OPEN: f64 = 0.02;

/// Top-layer soil evaporation depth per ET-step (metres water). S05.
pub const E_SOIL: f64 = 0.005;

/// Legacy S05 sink-batch length in days. S19: no longer a gate and no rule reads the step
/// count; per-batch sink amounts (E_OPEN, E_SOIL, uptake_max) are spread over N_ET days.
pub const N_ET: u64 = 10;
/// Per-day fraction of a legacy sink-batch amount (rate = amount / N_ET per day). S19.
pub const SINK_PER_DAY: f64 = 1.0 / N_ET as f64;

/// S19 nutrient ids (data, not branches).
pub const NUT_WATER: &str = "water";
pub const NUT_ENERGY: &str = "energy";
pub const NUT_NITROGEN: &str = "nitrogen";
/// S19 nutrient ids wired this sprint (display/key order).
pub const NUTRIENT_IDS: [&str; 3] = [NUT_WATER, NUT_ENERGY, NUT_NITROGEN];
/// S19.1 condition flags (computed each step, not stored on the plant).
pub const CONDITION_FLAGS: [&str; 4] = ["L", "CO2", "root O2", "T"];
/// S19.1 tile dissolved-carbon pool id (a tile pool, not a plant store).
pub const POOL_CARBON: &str = "carbon";
/// Store capacity in days of use at height_frac = 1 (capacity = use·(days − 1 + height_frac)). S19.
/// Water: T_WILT legacy sink batches of N_ET days each (same drought tolerance in time).
pub const CAP_DAYS_WATER: f64 = (T_WILT as u64 * N_ET) as f64;
pub const CAP_DAYS_ENERGY: f64 = T_DARK as f64;
pub const CAP_DAYS_NITROGEN: f64 = 30.0;
/// Energy use (respiration) per day (store units). S19/S19.1.
pub const USE_ENERGY: f64 = 1.0;
/// Nitrogen use per day by catalog fertility. S19.
pub const N_USE_LOW: f64 = 0.02;
pub const N_USE_MODERATE: f64 = 0.05;
pub const N_USE_HIGH: f64 = 0.10;
/// Initial soil nitrogen per tile (store units). S19.
pub const SOIL_N0: f64 = 50.0;
/// Initial tile dissolved-carbon pool (store units). S19.1.
pub const DISSOLVED_CARBON_0: f64 = 30.0;
/// S20 litter return: fraction of a plant's nitrogen spend returned to the tile soil pool the same day.
pub const LITTER_N_HERB: f64 = 0.80;
pub const LITTER_N_SHRUB: f64 = 0.50;
pub const LITTER_N_TREE: f64 = 0.30;
/// S20 deposition to the tile soil nitrogen pool per tile per day.
pub const N_DEPOSITION_PER_DAY: f64 = 0.005;
/// S20 world air N2 pool id and initial amount.
pub const AIR_N2: &str = "n2";
pub const AIR_N2_0: f64 = 10000.0;

/// S20 litter nitrogen return fraction by catalog form.
pub fn litter_n_fraction(form: catalog::Form) -> f64 {
    match form {
        catalog::Form::Herb => LITTER_N_HERB,
        catalog::Form::Shrub => LITTER_N_SHRUB,
        catalog::Form::Tree => LITTER_N_TREE,
    }
}

/// Max occupants per cell. S06.
pub const MAX_OCCUPANTS: usize = 8;

/// Root-mask length (matches default two-layer columns). S06.
pub const N_LAYERS: usize = 2;

/// PlantStub max uptake per sink-step (metres water, A = 1). S06.
pub const P_MAX: f64 = 0.01;

/// Dry sink-steps before PlantStub wilts (alive = false). S06.
pub const T_WILT: u32 = 3;

/// Max live hydro settle ticks inside [`World::catch_up`]. S08.
pub const T_SETTLE: u64 = 64;

/// Chunk edge length in cells (`chunk_id(x,y) = (x/CHUNK, y/CHUNK)`). S09.
pub const CHUNK: usize = 8;

/// Surface pond depth that counts as waterlogged (metres). S12.1.
pub const H_POND: f64 = 0.02;

/// Consecutive live ticks of waterlog before remove (default). S12.1.
pub const T_WL: u32 = 7;

/// Waterlog ticks when `drain_ok` is exactly `"D"` after trim. S12.1.
pub const T_WL_D: u32 = 3;

/// Consecutive live ticks submerged (h_surf >= height) before remove. S12.1.
pub const T_SUB: u32 = 7;

/// Consecutive live ticks below L_min before light-dark remove. S13.
pub const T_DARK: u32 = 7;

/// Consecutive overcrowded ticks (herb band A_b>1, or tree/shrub A_canopy>1) before thinning
/// the weakest in that bucket. S15/S16.2.
pub const T_CROWD: u32 = 7;

/// Incident light at canopy top (dimensionless). S13.
pub const L0: f64 = 1.0;

/// Same-tile height band (metres): occupants with |Δh| ≤ H_BAND share incoming L. S13.1.
pub const H_BAND: f64 = 0.05;

/// Floor on band light transmission (never black). S13.2.
pub const T_MIN: f64 = 0.05;

/// Cap on overlap cover fraction C. S13.2.
pub const C_MAX: f64 = 0.85;

/// Seedling starting height fraction. S14.
pub const H0: f64 = 0.10;

/// Fertility height_frac threshold for seed rain. S16.
pub const F_FERTILE: f64 = 0.5;

/// Growth steps to mature by form. S14.
pub const T_MATURE_HERB: f64 = 20.0;
pub const T_MATURE_SHRUB: f64 = 80.0;
pub const T_MATURE_TREE: f64 = 200.0;

/// Soil texture: porosity, field capacity, infiltrate and drain rate limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Texture {
    Sand,
    Loam,
    Clay,
}

impl Texture {
    /// Porosity φ (volume fraction).
    pub fn porosity(self) -> f64 {
        match self {
            Texture::Sand => 0.40,
            Texture::Loam => 0.45,
            Texture::Clay => 0.50,
        }
    }

    /// Field capacity θ_fc = 0.50 * φ.
    pub fn theta_fc(self) -> f64 {
        0.50 * self.porosity()
    }

    /// Permanent wilting point ≈ half field capacity (f_w ramp). S14.
    pub fn theta_pwp(self) -> f64 {
        0.50 * self.theta_fc()
    }

    /// Max infiltrate depth per tick (metres water, A = 1).
    pub fn i_max(self) -> f64 {
        match self {
            Texture::Sand => 0.20,
            Texture::Loam => 0.05,
            Texture::Clay => 0.01,
        }
    }

    /// Max gravity-drain depth per tick (metres water, A = 1).
    pub fn d_max(self) -> f64 {
        match self {
            Texture::Sand => 0.04,
            Texture::Loam => 0.01,
            Texture::Clay => 0.002,
        }
    }
}

/// Occupant kind. S06 PlantStub; later Animal, Machine, Drip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OccupantKind {
    PlantStub,
}

/// S19.1 per-step conditions (gates). Computed each step; not stored on the plant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conditions {
    /// Canopy light at or above L_min (gates fixation).
    pub light: bool,
    /// CO2 access: air, or dissolved carbon when submerged and takes_dissolved (gates fixation).
    pub co2: bool,
    /// Root O2: root zone not waterlogged, or takes_dissolved (gates soil uptake).
    pub root_o2: bool,
    /// Air temperature inside the envelope (gates fixation).
    pub temp: bool,
    /// Fully submerged (pond >= height).
    pub submerged: bool,
}

impl Conditions {
    /// Short flags in CONDITION_FLAGS order: (flag, open).
    pub fn flags(&self) -> [(&'static str, bool); 4] {
        [
            (CONDITION_FLAGS[0], self.light),
            (CONDITION_FLAGS[1], self.co2),
            (CONDITION_FLAGS[2], self.root_o2),
            (CONDITION_FLAGS[3], self.temp),
        ]
    }
}

/// Where a nutrient store recharges from. S19.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NutrientSource {
    /// Soil water reached by roots (existing hydro state).
    SoilWater,
    /// Canopy light (received L ≥ L_min charges a full step).
    Light,
    /// World air pool; while submerged only the tile dissolved pool (takes_dissolved).
    Air,
    /// Tile soil pool keyed by nutrient id.
    SoilPool,
}

/// One required nutrient store on an occupant. S19.
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    pub id: String,
    pub source: NutrientSource,
    /// Use per day (store units).
    pub use_per_day: f64,
    /// Capacity in days of use at height_frac = 1.
    pub cap_days: f64,
    /// Current store.
    pub store: f64,
    /// Net change last step (recharge − spend).
    pub last_delta: f64,
}

impl Need {
    /// New store, starting full at height_frac = 1 (clamped to capacity on the first step).
    pub fn new(id: &str, source: NutrientSource, use_per_day: f64, cap_days: f64) -> Self {
        Self {
            id: id.to_string(),
            source,
            use_per_day,
            cap_days,
            store: use_per_day * cap_days,
            last_delta: 0.0,
        }
    }

    /// Capacity grows with height_frac while use does not: use·(cap_days − 1 + hf).
    pub fn capacity(&self, height_frac: f64) -> f64 {
        self.use_per_day * (self.cap_days - 1.0 + height_frac.clamp(0.0, 1.0)).max(0.0)
    }
}

/// Nitrogen use per day from catalog `fertility` (low|moderate|high; missing → moderate). S19.
pub fn nitrogen_use_for_fertility(fertility: Option<&str>) -> f64 {
    match fertility.map(|f| f.trim().to_ascii_lowercase()) {
        Some(ref f) if f == "low" => N_USE_LOW,
        Some(ref f) if f == "high" => N_USE_HIGH,
        _ => N_USE_MODERATE,
    }
}

/// Cell occupant with root mask and uptake demand. S06.
#[derive(Clone, Debug, PartialEq)]
pub struct Occupant {
    pub kind: OccupantKind,
    pub alive: bool,
    pub uptake_max: f64,
    pub root: [f64; N_LAYERS],
    pub shade: f64,
    pub dry_steps: u32,
    /// Catalog taxon key for S12 climate envelope; None = no climate veto.
    pub taxon_id: Option<String>,
    /// Consecutive live ticks under waterlog condition. S12.1.
    pub waterlog_steps: u32,
    /// Consecutive live ticks with h_surf >= effective height. S12.1.
    pub submerge_steps: u32,
    /// Consecutive live ticks with received light < L_min. S13.
    pub dark_steps: u32,
    /// Last incoming light (before own alpha) from the light pass. S13.
    pub last_light: Option<f64>,
    /// Fractional mature height in [H0, 1]; plant_taxon=1, seedling=H0. S14.
    pub height_frac: f64,
    /// USDA shade class snapshotted at plant time. S14.
    pub shade_class: ShadeClass,
    /// Catalog `drain_ok` snapshotted at plant time (f_w shape + hydro). S14.2.
    pub drain_ok: Option<String>,
    /// Consecutive ticks this crowd bucket (herb band or canopy) had load>1. S15/S16.2.
    pub crowd_steps: u32,
    /// Crowd compress scale s (1 if load≤1); scales uptake. Herb band or canopy. S15/S16.2.
    pub band_scale: f64,
    /// Catalog mature root depth (m) snapshotted at plant time; None = static root mask. S18.
    pub root_depth_max_m: Option<f64>,
    /// S19 required nutrient stores (iterated as data).
    pub needs: Vec<Need>,
    /// S19: can recharge air nutrients from the tile dissolved pool while submerged.
    pub takes_dissolved: bool,
    /// S19: water taken from soil this step (recharge for the SoilWater store).
    pub water_taken: f64,
}

impl Occupant {
    /// Default PlantStub: root top-only, shade 0.25, uptake P_MAX, alive. S07.
    pub fn plant_stub() -> Self {
        Self {
            kind: OccupantKind::PlantStub,
            alive: true,
            uptake_max: P_MAX,
            root: [1.0, 0.0],
            shade: 0.25,
            dry_steps: 0,
            taxon_id: None,
            waterlog_steps: 0,
            submerge_steps: 0,
            dark_steps: 0,
            last_light: None,
            height_frac: 1.0,
            shade_class: ShadeClass::Empty,
            drain_ok: None,
            crowd_steps: 0,
            band_scale: 1.0,
            root_depth_max_m: None,
            needs: vec![Need::new(
                NUT_WATER,
                NutrientSource::SoilWater,
                P_MAX * SINK_PER_DAY,
                CAP_DAYS_WATER,
            )],
            takes_dissolved: false,
            water_taken: 0.0,
        }
    }

    /// PlantStub with an explicit root mask (weights should sum to 1). Shade 0.25. S07.
    pub fn plant_stub_with_root(root: [f64; N_LAYERS]) -> Self {
        Self {
            kind: OccupantKind::PlantStub,
            alive: true,
            uptake_max: P_MAX,
            root,
            shade: 0.25,
            dry_steps: 0,
            taxon_id: None,
            waterlog_steps: 0,
            submerge_steps: 0,
            dark_steps: 0,
            last_light: None,
            height_frac: 1.0,
            shade_class: ShadeClass::Empty,
            drain_ok: None,
            crowd_steps: 0,
            band_scale: 1.0,
            root_depth_max_m: None,
            needs: vec![Need::new(
                NUT_WATER,
                NutrientSource::SoilWater,
                P_MAX * SINK_PER_DAY,
                CAP_DAYS_WATER,
            )],
            takes_dissolved: false,
            water_taken: 0.0,
        }
    }
}

/// Error when [`World::add_occupant`] would exceed [`MAX_OCCUPANTS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OccupantsFull;

/// S12 climate envelope reject reason (cell last-reject query).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClimateReject {
    #[default]
    None,
    TMin,
    TMax,
    RMin,
    RMax,
}

/// S12.1 hydro reject reason (waterlog / submerge). Independent of climate_reject.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HydroReject {
    #[default]
    None,
    Waterlog,
    Submerged,
}

/// S13/S13.1 light reject reason (height-band dark). Independent of climate/hydro reject.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LightReject {
    #[default]
    None,
    Dark,
}

/// Error from [`World::plant_taxon`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlantTaxonError {
    OccupantsFull,
    UnknownTaxon,
    Climate(ClimateReject),
}

/// Live plant/tick: t_min / t_max vs current T_air only. S12.1.
fn climate_temp_reject(params: &OccupantParams, t_air_c: f64) -> ClimateReject {
    if let Some(t_min) = params.t_min_c {
        if t_air_c < t_min {
            return ClimateReject::TMin;
        }
    }
    if let Some(t_max) = params.t_max_c {
        if t_air_c > t_max {
            return ClimateReject::TMax;
        }
    }
    ClimateReject::None
}

/// Catch-up (no irrigation ledger): rain_year vs EcoCrop rain. S12.1.
fn climate_rain_reject(params: &OccupantParams, rain_year_mm: f64) -> ClimateReject {
    if let Some(r_min) = params.rain_min_mm {
        if rain_year_mm < r_min {
            return ClimateReject::RMin;
        }
    }
    if let Some(r_max) = params.rain_max_mm {
        if rain_year_mm > r_max {
            return ClimateReject::RMax;
        }
    }
    ClimateReject::None
}

/// Temp then rain; used on catch_up paths. `None` fields do not fire. S12/S12.1.
fn climate_envelope_reject(params: &OccupantParams, t_air_c: f64, rain_year_mm: f64) -> ClimateReject {
    let t = climate_temp_reject(params, t_air_c);
    if t != ClimateReject::None {
        return t;
    }
    climate_rain_reject(params, rain_year_mm)
}

/// Mature height, or form defaults when catalog height is null. S12.1.
fn effective_height_m(params: &OccupantParams) -> f64 {
    if let Some(h) = params.height_m_mature {
        return h;
    }
    match params.form {
        Form::Herb => 0.4,
        Form::Shrub => 2.0,
        Form::Tree => 8.0,
    }
}

/// Pond present or top layer at porosity. S12.1.
fn cell_waterlogged(col: &Column) -> bool {
    if col.surface_water_m >= H_POND {
        return true;
    }
    if let Some(top) = col.layers.first() {
        if top.theta >= top.texture.porosity() - MASS_EPSILON {
            return true;
        }
    }
    false
}

/// S19.1 root O2: open unless the root zone is waterlogged and the plant cannot take
/// dissolved gases. Catalog plants only; a bare PlantStub (no taxon traits) is not gated.
fn root_o2_open(col: &Column, o: &Occupant) -> bool {
    o.taxon_id.is_none() || o.takes_dissolved || !cell_waterlogged(col)
}

fn waterlog_limit(drain_ok: Option<&str>) -> u32 {
    match drain_ok.map(str::trim) {
        Some("D") => T_WL_D,
        _ => T_WL,
    }
}

fn drain_ok_has_w(drain_ok: Option<&str>) -> bool {
    drain_ok.map(|s| s.contains('W')).unwrap_or(false)
}

/// Canopy alpha from SLA or form defaults. S13.
pub fn alpha_from_params(params: &OccupantParams) -> f64 {
    if let Some(s) = params.sla_m2_kg {
        (0.55 - 0.01 * (s - 20.0)).clamp(0.15, 0.85)
    } else {
        match params.form {
            Form::Herb => 0.25,
            Form::Shrub => 0.45,
            Form::Tree => 0.60,
        }
    }
}

/// Minimum received light by form. S13.
pub fn l_min_for_form(form: Form) -> f64 {
    match form {
        Form::Herb => 0.25,
        Form::Shrub => 0.15,
        Form::Tree => 0.08,
    }
}

/// T_MATURE growth steps for a form. S14.
pub fn t_mature_for_form(form: Form) -> f64 {
    match form {
        Form::Herb => T_MATURE_HERB,
        Form::Shrub => T_MATURE_SHRUB,
        Form::Tree => T_MATURE_TREE,
    }
}

/// Base growth increment Δ0 = (1 − H0) / T_MATURE. S14.
pub fn delta0_for_form(form: Form) -> f64 {
    (1.0 - H0) / t_mature_for_form(form)
}

/// L_opt from shade class. S14.
pub fn l_opt_for_shade(shade: ShadeClass) -> f64 {
    shade.l_opt()
}

/// Growth light factor: 0 if L < L_min else clamp(1 − |L − L_opt|, 0, 1). S14.
pub fn f_l_growth(l: f64, l_min: f64, l_opt: f64) -> f64 {
    if l < l_min {
        0.0
    } else {
        (1.0 - (l - l_opt).abs()).clamp(0.0, 1.0)
    }
}

/// Triangular temperature factor in [t_min, t_max]; 1 if either bound missing. S14.
pub fn f_t_growth(t_air: f64, t_min: Option<f64>, t_max: Option<f64>) -> f64 {
    let (Some(t0), Some(t1)) = (t_min, t_max) else {
        return 1.0;
    };
    if t1 <= t0 {
        return 1.0;
    }
    if t_air <= t0 || t_air >= t1 {
        return 0.0;
    }
    let mid = 0.5 * (t0 + t1);
    if t_air <= mid {
        if mid <= t0 {
            1.0
        } else {
            (t_air - t0) / (mid - t0)
        }
    } else if t1 <= mid {
        1.0
    } else {
        (t1 - t_air) / (t1 - mid)
    }
}

/// (s_opt, pond factor p) from `drain_ok` letters. S14.2.
///
/// - wetland: has W not D → s_opt=1, p=1
/// - xeric: has D not W → s_opt=0.5, p=0
/// - mesic: else (empty, WMD, …) → s_opt=1, p=0.3
pub fn drain_fw_params(drain_ok: Option<&str>) -> (f64, f64) {
    let s = drain_ok.map(str::trim).unwrap_or("");
    let has_w = s.contains('W');
    let has_d = s.contains('D');
    if has_w && !has_d {
        (1.0, 1.0)
    } else if has_d && !has_w {
        (0.5, 0.0)
    } else {
        (1.0, 0.3)
    }
}

/// Mean rooted-layer moisture index s = clamp((θ−pwp)/(fc−pwp), 0, 1). S14/S14.2.
fn mean_rooted_s(col: &Column, occ: &Occupant) -> f64 {
    let mut wsum = 0.0;
    let mut fsum = 0.0;
    let root = root_access(col, occ);
    for k in 0..N_LAYERS {
        let w = root[k];
        if w <= 0.0 {
            continue;
        }
        if k >= col.layers.len() {
            break;
        }
        let layer = &col.layers[k];
        let fc = layer.theta_fc();
        let pwp = layer.texture.theta_pwp();
        let denom = fc - pwp;
        let factor = if denom <= MASS_EPSILON {
            if layer.theta >= fc {
                1.0
            } else {
                0.0
            }
        } else {
            ((layer.theta - pwp) / denom).clamp(0.0, 1.0)
        };
        wsum += w;
        fsum += w * factor;
    }
    if wsum <= MASS_EPSILON {
        0.0
    } else {
        fsum / wsum
    }
}

/// Drain-shaped soil moisture factor. Wilted → 0. S14/S14.2.
///
/// s = mean rooted clamp((θ−pwp)/(fc−pwp),0,1); P=1 if h_surf>0;
/// f_soil = clamp(1−|s−s_opt|,0,1); f_w = f_soil · (p if P else 1).
pub fn f_w_growth(col: &Column, occ: &Occupant) -> f64 {
    if !occ.alive {
        return 0.0;
    }
    let s = mean_rooted_s(col, occ);
    let (s_opt, p) = drain_fw_params(occ.drain_ok.as_deref());
    let f_soil = (1.0 - (s - s_opt).abs()).clamp(0.0, 1.0);
    let ponded = col.surface_water_m > 0.0;
    f_soil * if ponded { p } else { 1.0 }
}

/// Current root depth r = root_depth_m · height_frac (m). None if no catalog depth. S18.
pub fn root_depth_now_m(occ: &Occupant) -> Option<f64> {
    occ.root_depth_max_m
        .map(|d| d.max(0.0) * occ.height_frac.clamp(0.0, 1.0))
}

/// Root weights limited to soil layers the roots reach. Layer k (k ≥ 1) is reached iff
/// the catalog mask has k and its top depth (Σ thickness of layers above) < r. Layer 0 is
/// always reached. No catalog depth → the stored mask unchanged. S18.
pub fn root_access(col: &Column, occ: &Occupant) -> [f64; N_LAYERS] {
    let Some(r) = root_depth_now_m(occ) else {
        return occ.root;
    };
    let mut out = occ.root;
    let mut top = 0.0;
    for k in 0..N_LAYERS {
        if k > 0 && !(top < r) {
            out[k] = 0.0;
        }
        top += col.layers.get(k).map(|l| l.thickness_m).unwrap_or(f64::INFINITY);
    }
    out
}

/// Deepest soil layer index the roots reach (None if no layer or no root weight). S18.
pub fn max_root_layer(col: &Column, occ: &Occupant) -> Option<usize> {
    let w = root_access(col, occ);
    (0..N_LAYERS.min(col.layers.len())).rev().find(|&k| w[k] > 0.0)
}

/// S18 base unit of tick_dt: the prior implicit tick, one day (seconds).
pub const DT_BASE_S: f64 = 86_400.0;

/// S18 tick length presets in base units (days).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickUnit {
    Second,
    Day,
    Month,
    Year,
}

impl TickUnit {
    /// tick_dt in base units: 1 s = 1/86400, day = 1, month = 365.25/12, year = 365.25.
    pub fn dt(self) -> f64 {
        match self {
            TickUnit::Second => 1.0 / DT_BASE_S,
            TickUnit::Day => 1.0,
            TickUnit::Month => 365.25 / 12.0,
            TickUnit::Year => 365.25,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TickUnit::Second => "1 s",
            TickUnit::Day => "1 day",
            TickUnit::Month => "1 month",
            TickUnit::Year => "1 year",
        }
    }
}

/// Size-scaled canopy alpha: α_eff = α · height_frac². S14.
pub fn alpha_eff(alpha: f64, height_frac: f64) -> f64 {
    alpha * height_frac * height_frac
}

/// Band load A_b and compress scale s_b = 1/A_b if A_b>1 else 1. S15.
pub fn band_compress_scale<I>(alphas: I) -> (f64, f64)
where
    I: IntoIterator<Item = f64>,
{
    let a_b: f64 = alphas.into_iter().sum();
    if a_b > 1.0 {
        (a_b, 1.0 / a_b)
    } else {
        (a_b, 1.0)
    }
}

/// True when a form joins the per-tile tree/shrub canopy crowd bucket (S16.2).
/// Herbs stay on H_BAND crowd bands.
pub fn is_canopy_form(form: Form) -> bool {
    matches!(form, Form::Tree | Form::Shrub)
}

/// Minimum woody canopy-layer gap (metres). S16.3.
pub const LAYER_GAP_MIN_M: f64 = 1.0;
/// Relative woody canopy-layer gap: share when |Δh| ≤ max(1 m, 0.25·max(h)). S16.3.
pub const LAYER_GAP_FRAC: f64 = 0.25;

/// True when two woody crown heights (metres) are in the same canopy layer. S16.3.
pub fn same_canopy_layer(h_i: f64, h_j: f64) -> bool {
    (h_i - h_j).abs() <= LAYER_GAP_MIN_M.max(LAYER_GAP_FRAC * h_i.max(h_j))
}

/// Transitive canopy-layer ids for woody heights (index-aligned; ids are dense from 0,
/// assigned in input order). Deterministic union over all pairs. S16.3.
pub fn canopy_layers(heights: &[f64]) -> Vec<usize> {
    let n = heights.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut Vec<usize>, x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        let mut c = x;
        while p[c] != r {
            let nx = p[c];
            p[c] = r;
            c = nx;
        }
        r
    }
    for a in 0..n {
        for b in (a + 1)..n {
            if same_canopy_layer(heights[a], heights[b]) {
                let ra = find(&mut parent, a);
                let rb = find(&mut parent, b);
                if ra != rb {
                    parent[ra.max(rb)] = ra.min(rb);
                }
            }
        }
    }
    let mut ids = vec![usize::MAX; n];
    let mut map: Vec<(usize, usize)> = Vec::new();
    for k in 0..n {
        let r = find(&mut parent, k);
        let id = match map.iter().find(|m| m.0 == r) {
            Some(m) => m.1,
            None => {
                let id = map.len();
                map.push((r, id));
                id
            }
        };
        ids[k] = id;
    }
    ids
}

/// Canopy load A_canopy = Σ α_eff and compress scale s = 1/A_canopy if A_canopy>1 else 1. S16.2.
pub fn canopy_compress_scale<I>(alphas: I) -> (f64, f64)
where
    I: IntoIterator<Item = f64>,
{
    band_compress_scale(alphas)
}

/// Alpha for an alive occupant; PlantStub without taxon_id → herb 0.25. Dead → 0.
/// Uses alpha_eff (height_frac²). S13/S14.
pub fn alpha_for_occupant(catalog: &Catalog, occ: &Occupant) -> f64 {
    if !occ.alive {
        return 0.0;
    }
    let base = match occ.taxon_id.as_deref() {
        Some(tid) => match catalog.get(tid) {
            Ok(p) => alpha_from_params(p),
            Err(_) => 0.25,
        },
        None => 0.25,
    };
    alpha_eff(base, occ.height_frac)
}

/// Overlap cover from alphas: C_raw = 1 − Π(1−α_i); C = min(C_MAX, C_raw). S13.2.
pub fn overlap_cover_from_alphas<I>(alphas: I) -> f64
where
    I: IntoIterator<Item = f64>,
{
    let mut prod = 1.0;
    for a in alphas {
        prod *= 1.0 - a;
    }
    (1.0 - prod).min(C_MAX)
}

/// Band transmission from cover: T = max(T_MIN, 1 − C). S13.2.
pub fn cover_transmission(c: f64) -> f64 {
    (1.0 - c).max(T_MIN)
}

fn light_traits_for_occupant(catalog: &Catalog, occ: &Occupant) -> (f64, f64, f64, bool) {
    // (height_m * height_frac, alpha_eff, l_min, canopy member)
    let (h_mat, alpha, l_min, canopy) = match occ.taxon_id.as_deref() {
        Some(tid) => match catalog.get(tid) {
            Ok(p) => (
                effective_height_m(p),
                alpha_from_params(p),
                l_min_for_form(p.form),
                is_canopy_form(p.form),
            ),
            Err(_) => (0.4, 0.25, 0.25, false),
        },
        None => (0.4, 0.25, 0.25, false),
    };
    let hf = occ.height_frac.clamp(0.0, 1.0);
    (h_mat * hf, alpha_eff(alpha, hf), l_min, canopy)
}

/// Crowd bucket kind for [`TileOccupantView`]. S17.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    /// Tree/shrub canopy layer (S16.3 height layers).
    Woody,
    /// Herb crowd band (S15 H_BAND bands).
    Herb,
}

/// Read-only view of one living occupant from [`World::query_tile`]. S17.
#[derive(Clone, Debug, PartialEq)]
pub struct TileOccupantView {
    /// Index into the tile's occupant list.
    pub slot: usize,
    pub taxon: Option<String>,
    /// Crown height in metres (mature height · height_frac).
    pub height_m: f64,
    pub height_frac: f64,
    /// Woody: canopy layer id (dense from 0). Herb: herb band id (dense from 0).
    pub layer_id: usize,
    pub layer_kind: LayerKind,
    /// Crowd load of this occupant's bucket: A = Σ α·height_frac² over the bucket.
    pub a: f64,
    /// Consecutive ticks this occupant's bucket has had A > 1 (thin at T_CROWD).
    pub over: u32,
    /// Last incoming light from the kernel light pass (None before the first pass).
    pub light: Option<f64>,
    pub alive: bool,
    /// S17.2 stress counters (kernel state, read-only). Thresholds: T_WILT, T_DARK, T_WL, T_SUB, T_CROWD.
    pub dry_steps: u32,
    pub dark_steps: u32,
    pub waterlog_steps: u32,
    pub submerge_steps: u32,
    pub crowd_steps: u32,
    /// S18: current root depth r = root_depth_m · height_frac (m); None without catalog depth.
    pub root_depth_m: Option<f64>,
    /// S18: deepest soil layer index the roots reach.
    pub max_layer: Option<usize>,
    /// S19: per required nutrient (id, store / capacity, net change last step).
    pub stores: Vec<(String, f64, f64)>,
    /// S19.1: this step's conditions (gates), computed on read, not stored on the plant.
    pub conditions: Conditions,
}

/// S17.2: kernel stress thresholds, by counter, for read-only display.
/// Order: (counter, threshold name, value): dry→T_WILT, dark→T_DARK,
/// waterlog→T_WL (T_WL_D for dry-adapted), submerge→T_SUB, crowd→T_CROWD.
pub const STRESS_THRESHOLDS: [(&str, &str, u32); 6] = [
    ("dry", "T_WILT", T_WILT),
    ("dark", "T_DARK", T_DARK),
    ("waterlogged", "T_WL", T_WL),
    ("waterlogged (dry-adapted)", "T_WL_D", T_WL_D),
    ("submerged", "T_SUB", T_SUB),
    ("crowded", "T_CROWD", T_CROWD),
];

/// Snapshot of one tile from [`World::query_tile`]. S17.
#[derive(Clone, Debug, PartialEq)]
pub struct TileView {
    pub living: usize,
    pub cap: usize,
    pub occupants: Vec<TileOccupantView>,
    /// S17.2: kernel tick at query time.
    pub tick: u64,
    /// S17.2: ponded surface water (m).
    pub pond_m: f64,
    /// S17.2: per soil layer (θ, θ_fc), top first.
    pub layers: Vec<(f64, f64)>,
    /// S18: tick length in base units (days) and elapsed simulated time (s).
    pub tick_dt: f64,
    pub sim_time_s: f64,
    /// S19: continuous rain (m/day).
    pub rain_per_day_m: f64,
    /// S19: tile soil pools by nutrient id.
    pub soil_pools: Vec<(String, f64)>,
}

/// Crowd layout of living occupants with the same sort, H_BAND herb bands and
/// canopy_layers grouping the light filter uses. Returns per row
/// (occupant index, height, alpha_eff, kind, layer id, bucket load A). S17.
fn crowd_layout(catalog: &Catalog, occs: &[Occupant]) -> Vec<(usize, f64, f64, LayerKind, usize, f64)> {
    let mut rows: Vec<(usize, f64, f64, bool)> = Vec::new();
    for (oi, o) in occs.iter().enumerate() {
        if !o.alive {
            continue;
        }
        let (h, a, _lmin, canopy) = light_traits_for_occupant(catalog, o);
        rows.push((oi, h, a, canopy));
    }
    rows.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let woody: Vec<usize> = (0..rows.len()).filter(|&k| rows[k].3).collect();
    let woody_h: Vec<f64> = woody.iter().map(|&k| rows[k].1).collect();
    let layer_of = canopy_layers(&woody_h);
    let n_layers = layer_of.iter().map(|&x| x + 1).max().unwrap_or(0);
    let mut layer_load = vec![0.0_f64; n_layers];
    for (w, &k) in woody.iter().enumerate() {
        layer_load[layer_of[w]] += rows[k].2;
    }
    let mut out: Vec<(usize, f64, f64, LayerKind, usize, f64)> = Vec::new();
    for (w, &k) in woody.iter().enumerate() {
        let r = rows[k];
        out.push((r.0, r.1, r.2, LayerKind::Woody, layer_of[w], layer_load[layer_of[w]]));
    }
    let mut band_id = 0usize;
    let mut idx = 0;
    while idx < rows.len() {
        let top = rows[idx].1;
        let mut end = idx;
        while end + 1 < rows.len() && top - rows[end + 1].1 <= H_BAND {
            end += 1;
        }
        let herbs: Vec<usize> = (idx..=end).filter(|&k| !rows[k].3).collect();
        if !herbs.is_empty() {
            let load: f64 = herbs.iter().map(|&k| rows[k].2).sum();
            for &k in &herbs {
                let r = rows[k];
                out.push((r.0, r.1, r.2, LayerKind::Herb, band_id, load));
            }
            band_id += 1;
        }
        idx = end + 1;
    }
    out.sort_by_key(|r| r.0);
    out
}

/// Historical S09 busy signal. S09.1: [`World::ignore_chunk`] always succeeds (never Err).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkBusy;

#[derive(Clone, Debug, PartialEq)]
struct ChunkState {
    observed: bool,
    t_away: u64,
}

/// One soil layer: thickness L, volumetric moisture theta, texture (φ from table).
#[derive(Clone, Debug, PartialEq)]
pub struct SoilLayer {
    pub thickness_m: f64,
    pub theta: f64,
    pub porosity: f64,
    pub texture: Texture,
}

impl SoilLayer {
    /// Build a layer from texture; porosity is the texture's φ.
    pub fn new(thickness_m: f64, theta: f64, texture: Texture) -> Self {
        Self {
            thickness_m,
            theta,
            porosity: texture.porosity(),
            texture,
        }
    }

    /// Alias for [`SoilLayer::new`].
    pub fn with_texture(thickness_m: f64, theta: f64, texture: Texture) -> Self {
        Self::new(thickness_m, theta, texture)
    }

    pub fn theta_fc(&self) -> f64 {
        self.texture.theta_fc()
    }

    /// Remaining pore water volume (depth equivalent) in this layer: (phi - theta) * L.
    pub fn remaining_pore_m(&self) -> f64 {
        (self.porosity - self.theta).max(0.0) * self.thickness_m
    }

    /// Water mass stored in this layer: theta * L (A = 1).
    pub fn water_mass(&self) -> f64 {
        self.theta * self.thickness_m
    }

    /// Mobile water depth above field capacity: max(0, θ - θ_fc) * L.
    pub fn mobile_water_m(&self) -> f64 {
        (self.theta - self.theta_fc()).max(0.0) * self.thickness_m
    }
}

/// Single soil column with surface pond and ordered layers (top → bottom).
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub elevation_m: f64,
    pub surface_water_m: f64,
    /// Soil stack; inline for N_LAYERS to keep 1024² worlds allocatable. S10.
    pub layers: SmallVec<[SoilLayer; N_LAYERS]>,
    /// Per-cell occupants, capped at [`MAX_OCCUPANTS`]. S06. Inline one plant.
    pub occupants: SmallVec<[Occupant; 1]>,
    /// S19 soil-bound nutrient pools keyed by id (nitrogen = SOIL_N0 initially).
    pub soil_pools: BTreeMap<String, f64>,
    /// Dissolved pools keyed by id (carbon = DISSOLVED_CARBON_0); fixation draws it when submerged. S19.1.
    pub dissolved: BTreeMap<String, f64>,
}

impl Column {
    pub fn new(
        elevation_m: f64,
        surface_water_m: f64,
        layers: impl Into<SmallVec<[SoilLayer; N_LAYERS]>>,
    ) -> Self {
        Self {
            elevation_m,
            surface_water_m,
            layers: layers.into(),
            occupants: SmallVec::new(),
            soil_pools: BTreeMap::from([(NUT_NITROGEN.to_string(), SOIL_N0)]),
            dissolved: BTreeMap::from([(POOL_CARBON.to_string(), DISSOLVED_CARBON_0)]),
        }
    }

    /// Column texture: top layer, or Sand if empty (World::new default).
    pub fn texture(&self) -> Texture {
        self.layers
            .first()
            .map(|l| l.texture)
            .unwrap_or(Texture::Sand)
    }

    pub fn i_max(&self) -> f64 {
        self.texture().i_max()
    }

    pub fn d_max(&self) -> f64 {
        self.texture().d_max()
    }

    /// Hydraulic head H = elevation_m + surface_water_m.
    pub fn head(&self) -> f64 {
        self.elevation_m + self.surface_water_m
    }

    /// Column water mass M = h_surf + sum(theta_i * L_i).
    pub fn water_mass(&self) -> f64 {
        self.surface_water_m
            + self.layers.iter().map(SoilLayer::water_mass).sum::<f64>()
    }

    /// Soil-only water mass (no surface).
    pub fn soil_water_mass(&self) -> f64 {
        self.layers.iter().map(SoilLayer::water_mass).sum()
    }

    /// Total remaining pore capacity across all layers (depth equivalent).
    pub fn remaining_pore_capacity_m(&self) -> f64 {
        self.layers.iter().map(SoilLayer::remaining_pore_m).sum()
    }

    /// Total mobile soil water depth: sum max(0, θ - θ_fc) * L.
    pub fn mobile_water_m(&self) -> f64 {
        self.layers.iter().map(SoilLayer::mobile_water_m).sum()
    }

    /// True when surface is dry (within ε) or no pore space remains.
    pub fn is_quiescent(&self) -> bool {
        self.surface_water_m <= MASS_EPSILON || self.remaining_pore_capacity_m() <= MASS_EPSILON
    }

    /// Rate-limited capacity-step infiltration (no clock).
    /// budget = min(h_surf, I_max); fill top-down into remaining pores.
    /// Skips if take ≤ V_REST. Returns depth moved (0 if skipped).
    fn infiltrate_step(&mut self, dt: f64, vr: f64) -> f64 {
        let mut budget = self.surface_water_m.min(self.i_max() * dt);
        if budget <= vr {
            return 0.0;
        }
        let mut remaining_surface = self.surface_water_m;
        let mut moved = 0.0;
        for layer in &mut self.layers {
            if budget <= 0.0 {
                break;
            }
            let capacity = layer.remaining_pore_m();
            if capacity <= 0.0 {
                continue;
            }
            let fill = budget.min(capacity);
            if fill <= vr {
                // Tiny residual fill — stop rather than drip below floor.
                break;
            }
            layer.theta += fill / layer.thickness_m;
            budget -= fill;
            remaining_surface -= fill;
            moved += fill;
        }
        self.surface_water_m = remaining_surface.max(0.0);
        if moved <= vr {
            // Should not happen if we filled, but treat sub-floor as idle.
            return 0.0;
        }
        moved
    }

    /// Remove up to `amount` metres of mobile water (θ → θ_fc), top-down.
    fn remove_mobile_water(&mut self, mut amount: f64) {
        for layer in &mut self.layers {
            if amount <= 0.0 {
                break;
            }
            let mobile = layer.mobile_water_m();
            if mobile <= 0.0 {
                continue;
            }
            let take = amount.min(mobile);
            layer.theta -= take / layer.thickness_m;
            // Numerical guard: never go below θ_fc from fp noise.
            let fc = layer.theta_fc();
            if layer.theta < fc {
                layer.theta = fc;
            }
            amount -= take;
        }
    }

    /// Add water into soil top-down toward φ; any leftover goes to surface.
    /// Returns the amount that landed in soil (for debugging); surface absorbs the rest.
    #[allow(dead_code)]
    fn add_soil_water(&mut self, mut amount: f64) {
        if amount <= 0.0 {
            return;
        }
        for layer in &mut self.layers {
            if amount <= 0.0 {
                break;
            }
            let capacity = layer.remaining_pore_m();
            if capacity <= 0.0 {
                continue;
            }
            let fill = amount.min(capacity);
            layer.theta += fill / layer.thickness_m;
            // Numerical guard: never exceed φ from fp noise.
            if layer.theta > layer.porosity {
                layer.theta = layer.porosity;
            }
            amount -= fill;
        }
        if amount > 0.0 {
            self.surface_water_m += amount;
        }
    }

    /// S04.1: fill soil top-down toward φ only; do not convert leftover into pond.
    /// Returns depth actually placed in soil.
    fn fill_soil_only(&mut self, mut amount: f64) -> f64 {
        if amount <= 0.0 {
            return 0.0;
        }
        let mut placed = 0.0;
        for layer in &mut self.layers {
            if amount <= 0.0 {
                break;
            }
            let capacity = layer.remaining_pore_m();
            if capacity <= 0.0 {
                continue;
            }
            let fill = amount.min(capacity);
            layer.theta += fill / layer.thickness_m;
            if layer.theta > layer.porosity {
                layer.theta = layer.porosity;
            }
            amount -= fill;
            placed += fill;
        }
        placed
    }

    /// Intra-column percolation (S03.2): mobile water in layer k fills remaining pore
    /// in layers k+1…. Snapshot θ, then apply. Do not pull below θ_fc.
    /// Shared texture → one D_max budget for the column; else each source layer's D_max.
    /// Returns total depth moved (counts against the column's lateral D_max budget this tick).
    fn percolate_step(&mut self, dt: f64, vr: f64) -> f64 {
        let n = self.layers.len();
        if n < 2 {
            return 0.0;
        }

        let thetas: Vec<f64> = self.layers.iter().map(|l| l.theta).collect();
        let same_texture = self
            .layers
            .windows(2)
            .all(|w| w[0].texture == w[1].texture);

        // Remaining pore from snapshot; shrink as we plan fills.
        let mut pore_left: Vec<f64> = self
            .layers
            .iter()
            .zip(thetas.iter())
            .map(|(layer, &th)| (layer.porosity - th).max(0.0) * layer.thickness_m)
            .collect();
        let mut delta = vec![0.0f64; n];

        if same_texture {
            let mut budget = self.d_max() * dt;
            for k in 0..n {
                if budget <= 0.0 {
                    break;
                }
                let fc = self.layers[k].theta_fc();
                let l_k = self.layers[k].thickness_m;
                let mut available = (thetas[k] - fc).max(0.0) * l_k;
                if available <= 0.0 {
                    continue;
                }
                for dest in (k + 1)..n {
                    if budget <= 0.0 || available <= 0.0 {
                        break;
                    }
                    let can = pore_left[dest];
                    if can <= 0.0 {
                        continue;
                    }
                    let take = available.min(can).min(budget);
                    if take <= vr {
                        continue;
                    }
                    delta[k] -= take;
                    delta[dest] += take;
                    available -= take;
                    budget -= take;
                    pore_left[dest] -= take;
                }
            }
        } else {
            for k in 0..n {
                let mut budget = self.layers[k].texture.d_max() * dt;
                if budget <= 0.0 {
                    continue;
                }
                let fc = self.layers[k].theta_fc();
                let l_k = self.layers[k].thickness_m;
                let mut available = (thetas[k] - fc).max(0.0) * l_k;
                if available <= 0.0 {
                    continue;
                }
                for dest in (k + 1)..n {
                    if budget <= 0.0 || available <= 0.0 {
                        break;
                    }
                    let can = pore_left[dest];
                    if can <= 0.0 {
                        continue;
                    }
                    let take = available.min(can).min(budget);
                    if take <= vr {
                        continue;
                    }
                    delta[k] -= take;
                    delta[dest] += take;
                    available -= take;
                    budget -= take;
                    pore_left[dest] -= take;
                }
            }
        }

        let mut moved = 0.0f64;
        for (i, layer) in self.layers.iter_mut().enumerate() {
            if delta[i] == 0.0 {
                continue;
            }
            if delta[i] > 0.0 {
                moved += delta[i];
            }
            layer.theta += delta[i] / layer.thickness_m;
            let fc = layer.theta_fc();
            // fp guard for sources only. S18: a receiver below θ_fc keeps its θ (snapping it
            // up to θ_fc created mass once uptake/ET at large dt dried a lower layer).
            if delta[i] < 0.0 && layer.theta < fc {
                layer.theta = fc;
            }
            if layer.theta > layer.porosity {
                layer.theta = layer.porosity;
            }
        }
        moved
    }
}

/// Simulation clock (tick count).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clock {
    pub tick: u64,
}

impl Clock {
    pub fn new() -> Self {
        Self { tick: 0 }
    }

    pub fn advance(&mut self) {
        self.tick = self.tick.saturating_add(1);
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

/// Neighbor offsets: N, E, S, W (y increases north). NESW tie-break order.
const NEIGHBOR_OFFSETS: [(i32, i32); 4] = [
    (0, 1),  // N
    (1, 0),  // E
    (0, -1), // S
    (-1, 0), // W
];

/// World / Sim: seed + clock + regular 4-neighbor grid of columns.
/// S01 1-column world = grid 1×1; single-cell queries operate on (0,0).
/// Default texture for unspecified layers: Sand.
/// S04: `at_rest` tracks cells with no supra-floor hydro flux last tick.
/// S08: `awake` is the explicit hydro visit set (rain/occupant/flux/catch_up wake).
#[derive(Clone, Debug, PartialEq)]
pub struct World {
    seed: u64,
    clock: Clock,
    width: usize,
    height: usize,
    /// Row-major: index = y * width + x, y in [0, height), x in [0, width).
    columns: Vec<Column>,
    /// Per-cell rest flag (updated end of each tick).
    at_rest: Vec<bool>,
    /// Explicit awake set. S08.
    awake: Vec<bool>,
    /// Cached count of `awake[i]==true`. S10.
    n_awake: usize,
    /// Sparse awake indices (no duplicates). S10.
    awake_list: Vec<usize>,
    /// Chunk grid (CHUNK×CHUNK cells); visit = observed ∪ awake. S09.
    n_chunk_x: usize,
    n_chunk_y: usize,
    chunks: Vec<ChunkState>,
    /// Cached count of observed chunks. S10.
    n_observed: usize,
    /// Cells in the visit set of the last [`Self::hydro_step`]. S09.
    last_hydro_visits: usize,
    /// Cumulative water depth evaporated (A = 1); closed-basin sink. S05.
    et_lost: f64,
    /// Cumulative water depth extracted by occupants (A = 1). S06.
    extract_lost: f64,
    /// World-wide air temperature (°C). S12.
    t_air_c: f64,
    /// Annual / period rain depth (mm) — not column irrigation. S12.
    rain_year_mm: f64,
    /// Embedded kernel catalog for envelope lookups. S12.
    catalog: Catalog,
    /// Last climate reject reason per cell. S12.
    climate_reject: Vec<ClimateReject>,
    /// Last hydro reject reason per cell. S12.1.
    hydro_reject: Vec<HydroReject>,
    /// Last light reject reason per cell. S13.
    light_reject: Vec<LightReject>,
    /// Tick length in base units (DT_BASE_S). Default 1 = prior tick. S18.
    tick_dt: f64,
    /// Flux rest floor V_REST·min(dt,1). S18.
    v_rest: f64,
    /// Elapsed simulated time in base units (Σ dt). S18.
    elapsed_dt: f64,
    /// Continuous rain (m/day, A = 1); a step adds r·dt. S19.
    rain_per_day_m: f64,
    /// Fractional elapsed days not yet spent on seed attempts. S19.
    seed_day_acc: f64,
    /// Evaporation multiplier (default 1; 0 = hydro-only world). S19.
    et_scale: f64,
    /// World air pools by nutrient id (empty since S19.1: carbon is fixed into energy). S19.
    air: BTreeMap<String, f64>,
    /// Cumulative continuous-rain mass added (m·cells, A = 1). S18.
    rain_added_m: f64,
}

impl World {
    /// S01 constructor: 1×1 grid with the given column.
    pub fn new(seed: u64, column: Column) -> Self {
        let (n_chunk_x, n_chunk_y, chunks) = Self::make_chunks(1, 1);
        let n_observed = chunks.len();
        Self {
            seed,
            clock: Clock::new(),
            width: 1,
            height: 1,
            columns: vec![column],
            at_rest: vec![false],
            awake: vec![true],
            n_awake: 1,
            awake_list: vec![0],
            n_chunk_x,
            n_chunk_y,
            chunks,
            n_observed,
            last_hydro_visits: 0,
            et_lost: 0.0,
            extract_lost: 0.0,
            t_air_c: 20.0,
            rain_year_mm: 1000.0,
            catalog: Catalog::load_embedded().expect("embedded kernel catalog"),
            climate_reject: vec![ClimateReject::None],
            hydro_reject: vec![HydroReject::None],
            light_reject: vec![LightReject::None],
            tick_dt: 1.0,
            v_rest: V_REST,
            elapsed_dt: 0.0,
            rain_per_day_m: 0.0,
            seed_day_acc: 0.0,
            et_scale: 1.0,
            air: BTreeMap::from([(AIR_N2.to_string(), AIR_N2_0)]),
            rain_added_m: 0.0,
        }
    }

    /// Build a width×height grid from columns in row-major order (y outer, x inner).
    pub fn grid(seed: u64, width: usize, height: usize, columns: Vec<Column>) -> Self {
        assert!(width > 0 && height > 0, "grid dimensions must be positive");
        assert_eq!(
            columns.len(),
            width * height,
            "columns.len() must equal width * height"
        );
        let n = columns.len();
        let (n_chunk_x, n_chunk_y, chunks) = Self::make_chunks(width, height);
        let n_observed = chunks.len();
        Self {
            seed,
            clock: Clock::new(),
            width,
            height,
            columns,
            at_rest: vec![false; n],
            awake: vec![true; n],
            n_awake: n,
            awake_list: (0..n).collect(),
            n_chunk_x,
            n_chunk_y,
            chunks,
            n_observed,
            last_hydro_visits: 0,
            et_lost: 0.0,
            extract_lost: 0.0,
            t_air_c: 20.0,
            rain_year_mm: 1000.0,
            catalog: Catalog::load_embedded().expect("embedded kernel catalog"),
            climate_reject: vec![ClimateReject::None; n],
            hydro_reject: vec![HydroReject::None; n],
            light_reject: vec![LightReject::None; n],
            tick_dt: 1.0,
            v_rest: V_REST,
            elapsed_dt: 0.0,
            rain_per_day_m: 0.0,
            seed_day_acc: 0.0,
            et_scale: 1.0,
            air: BTreeMap::from([(AIR_N2.to_string(), AIR_N2_0)]),
            rain_added_m: 0.0,
        }
    }

    /// Alias for [`World::grid`].
    pub fn from_columns(seed: u64, width: usize, height: usize, columns: Vec<Column>) -> Self {
        Self::grid(seed, width, height, columns)
    }

    pub fn set_column(&mut self, x: usize, y: usize, column: Column) {
        let i = self.idx(x, y);
        self.columns[i] = column;
        self.wake_idx(i);
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn tick_count(&self) -> u64 {
        self.clock.tick
    }

    fn idx(&self, x: usize, y: usize) -> usize {
        assert!(x < self.width && y < self.height, "column ({x},{y}) out of bounds");
        y * self.width + x
    }

    pub fn column_at(&self, x: usize, y: usize) -> &Column {
        &self.columns[self.idx(x, y)]
    }

    pub fn column_at_mut(&mut self, x: usize, y: usize) -> &mut Column {
        let i = self.idx(x, y);
        &mut self.columns[i]
    }

    // --- S01 single-cell queries (operate on (0,0)) ---

    pub fn surface_water_m(&self) -> f64 {
        self.surface_water_m_at(0, 0)
    }

    pub fn elevation_m(&self) -> f64 {
        self.elevation_at(0, 0)
    }

    pub fn layer_count(&self) -> usize {
        self.column_at(0, 0).layers.len()
    }

    pub fn layer_theta(&self, i: usize) -> f64 {
        self.column_at(0, 0).layers[i].theta
    }

    pub fn layer_porosity(&self, i: usize) -> f64 {
        self.column_at(0, 0).layers[i].porosity
    }

    pub fn layer_thickness_m(&self, i: usize) -> f64 {
        self.column_at(0, 0).layers[i].thickness_m
    }

    /// Kernel query: cell (0,0) water mass (I6).
    pub fn water_mass(&self) -> f64 {
        self.water_mass_at(0, 0)
    }

    pub fn remaining_pore_capacity_m(&self) -> f64 {
        self.column_at(0, 0).remaining_pore_capacity_m()
    }

    /// Snapshot of layer thetas at (0,0) for equality / I5 checks.
    pub fn layer_thetas(&self) -> Vec<f64> {
        self.column_at(0, 0)
            .layers
            .iter()
            .map(|l| l.theta)
            .collect()
    }

    /// Add rain depth R to cell (0,0) surface (A = 1 ⇒ mass R).
    pub fn add_rain(&mut self, r: f64) {
        self.add_rain_at(0, 0, r);
    }

    // --- Grid cell queries ---

    pub fn surface_water_m_at(&self, x: usize, y: usize) -> f64 {
        self.column_at(x, y).surface_water_m
    }

    pub fn water_mass_at(&self, x: usize, y: usize) -> f64 {
        self.column_at(x, y).water_mass()
    }

    pub fn elevation_at(&self, x: usize, y: usize) -> f64 {
        self.column_at(x, y).elevation_m
    }

    pub fn add_rain_at(&mut self, x: usize, y: usize, r: f64) {
        debug_assert!(r >= 0.0, "rain depth must be non-negative");
        let i = self.idx(x, y);
        self.columns[i].surface_water_m += r;
        self.wake_idx(i);
    }

    /// Explicit surface-water add (wakes the cell). Alias semantics of rain for mass.
    pub fn add_water(&mut self, amount: f64) {
        self.add_water_at(0, 0, amount);
    }

    /// Explicit surface-water add at (x,y); wakes cell + 4-neighbors. S08.
    pub fn add_water_at(&mut self, x: usize, y: usize, amount: f64) {
        debug_assert!(amount >= 0.0, "water depth must be non-negative");
        let i = self.idx(x, y);
        self.columns[i].surface_water_m += amount;
        self.wake_idx(i);
    }

    /// S04: true if cell had no supra-floor hydro flux last tick.
    pub fn cell_at_rest(&self, x: usize, y: usize) -> bool {
        self.at_rest[self.idx(x, y)]
    }

    /// S04: true when every cell is at_rest.
    pub fn grid_at_rest(&self) -> bool {
        self.at_rest.iter().all(|&r| r)
    }

    /// S08: number of cells currently in the awake set.
    pub fn awake_count(&self) -> usize {
        self.n_awake
    }

    /// S09: number of chunks currently marked observed.
    pub fn observed_chunk_count(&self) -> usize {
        self.n_observed
    }

    /// S09: cells visited by the most recent hydro step (observed ∪ awake).
    pub fn last_hydro_visits(&self) -> usize {
        self.last_hydro_visits
    }

    /// S09: mark chunk (cx, cy) observed and reset t_away.
    pub fn observe_chunk(&mut self, cx: usize, cy: usize) {
        let i = self.chunk_index(cx, cy);
        if !self.chunks[i].observed {
            self.chunks[i].observed = true;
            self.n_observed += 1;
        }
        self.chunks[i].t_away = 0;
    }

    /// S09.1: mark chunk ignored even if cells are still moving.
    /// Come-back [`Self::catch_up_chunk`] owns any unfinished cascade.
    pub fn ignore_chunk(&mut self, cx: usize, cy: usize) -> Result<(), ChunkBusy> {
        let i = self.chunk_index(cx, cy);
        if self.chunks[i].observed {
            self.chunks[i].observed = false;
            self.n_observed = self.n_observed.saturating_sub(1);
        }
        self.chunks[i].t_away = 0;
        Ok(())
    }

    /// S10: mark every cell at_rest and clear the awake set (large-map init).
    /// Does not change column water; caller must ensure hydro-rest state.
    pub fn force_sleep_all(&mut self) {
        self.at_rest.fill(true);
        self.awake.fill(false);
        self.n_awake = 0;
        self.awake_list.clear();
    }

    /// S10: catch_up each listed chunk with the same (K, rain) calendar.
    pub fn catch_up_chunks(&mut self, chunks: &[(usize, usize)], k: u32, rain_per_step: f64) {
        for &(cx, cy) in chunks {
            self.catch_up_chunk(cx, cy, k, rain_per_step);
        }
    }

    /// S09.1/S19: catch-up on chunk (cx,cy) plus a 1-cell (4-neighbor) halo: optional source
    /// dump, then K of the same step scoped to the region. Other chunks are untouched.
    pub fn catch_up_chunk(&mut self, cx: usize, cy: usize, k: u32, rain_per_step: f64) {
        debug_assert!(rain_per_step >= 0.0, "rain_per_step must be non-negative");
        let _ = self.chunk_index(cx, cy); // bounds check
        let region_ids = self.chunk_halo_ids(cx, cy);
        let region_set: HashSet<usize> = region_ids.iter().copied().collect();

        if k > 0 && rain_per_step > 0.0 {
            let add = (k as f64) * rain_per_step;
            for &i in &region_ids {
                self.columns[i].surface_water_m += add;
                self.wake_idx(i);
            }
        }
        // R=0 come-back: still drain any pond/mobile left in the region. S10.
        for &i in &region_ids {
            let col = &self.columns[i];
            if col.surface_water_m > self.v_rest || col.mobile_water_m() > self.v_rest {
                self.wake_one(i);
            }
        }

        for _ in 0..k {
            let r = self.rain_per_day_m * self.tick_dt;
            if r > 0.0 {
                for &i in &region_ids {
                    self.columns[i].surface_water_m += r;
                    self.rain_added_m += r;
                    self.wake_idx(i);
                }
            }
            let step_ids: Vec<usize> =
                region_ids.iter().copied().filter(|&i| self.awake[i]).collect();
            if !step_ids.is_empty() {
                self.hydro_step_active_ids(&step_ids, Some(&region_set));
            }
            self.sink_and_life_ids(&region_ids, true);
        }

        // Catch-up clears away-time for this chunk (still ignored unless observed).
        let ci = self.chunk_index(cx, cy);
        self.chunks[ci].t_away = 0;

        self.clock.tick = self.clock.tick.saturating_add(k as u64);
    }

    fn make_chunks(width: usize, height: usize) -> (usize, usize, Vec<ChunkState>) {
        let n_chunk_x = (width + CHUNK - 1) / CHUNK;
        let n_chunk_y = (height + CHUNK - 1) / CHUNK;
        // Default observed=true so W*H<=12 (and larger) stay live; tests ignore explicitly.
        let chunks = vec![
            ChunkState {
                observed: true,
                t_away: 0,
            };
            n_chunk_x * n_chunk_y
        ];
        (n_chunk_x, n_chunk_y, chunks)
    }

    fn chunk_index(&self, cx: usize, cy: usize) -> usize {
        assert!(
            cx < self.n_chunk_x && cy < self.n_chunk_y,
            "chunk ({cx},{cy}) out of bounds {}x{}",
            self.n_chunk_x,
            self.n_chunk_y
        );
        cy * self.n_chunk_x + cx
    }

    fn chunk_id_of_cell(&self, x: usize, y: usize) -> (usize, usize) {
        (x / CHUNK, y / CHUNK)
    }

    fn chunk_observed_at_cell(&self, x: usize, y: usize) -> bool {
        let (cx, cy) = self.chunk_id_of_cell(x, y);
        self.chunks[self.chunk_index(cx, cy)].observed
    }

    /// Cells in chunk (cx,cy) plus any cell that is a 4-neighbor of a chunk cell.
    fn chunk_halo_mask(&self, cx: usize, cy: usize) -> Vec<bool> {
        let n = self.columns.len();
        let mut region = vec![false; n];
        for i in self.chunk_halo_ids(cx, cy) {
            region[i] = true;
        }
        region
    }

    /// Sparse chunk+halo cell indices. S10.
    fn chunk_halo_ids(&self, cx: usize, cy: usize) -> Vec<usize> {
        let x0 = cx * CHUNK;
        let y0 = cy * CHUNK;
        let x1 = ((cx + 1) * CHUNK).min(self.width);
        let y1 = ((cy + 1) * CHUNK).min(self.height);
        let mut ids = Vec::with_capacity(CHUNK * CHUNK + 4 * CHUNK);
        let mut seen = HashSet::new();
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * self.width + x;
                if seen.insert(i) {
                    ids.push(i);
                }
                for &(dx, dy) in &NEIGHBOR_OFFSETS {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                        continue;
                    }
                    let j = ny as usize * self.width + nx as usize;
                    if seen.insert(j) {
                        ids.push(j);
                    }
                }
            }
        }
        ids
    }

    /// Visit mask for live ticks: observed-chunk cells ∪ awake set.
    fn visit_mask(&self) -> Vec<bool> {
        let n = self.columns.len();
        let mut v = vec![false; n];
        if self.n_observed == 0 && self.n_awake == 0 {
            return v;
        }
        // Mark observed chunk cells without scanning the whole desert. S10.
        if self.n_observed > 0 {
            for cy in 0..self.n_chunk_y {
                for cx in 0..self.n_chunk_x {
                    let ci = cy * self.n_chunk_x + cx;
                    if !self.chunks[ci].observed {
                        continue;
                    }
                    let x0 = cx * CHUNK;
                    let y0 = cy * CHUNK;
                    let x1 = ((cx + 1) * CHUNK).min(self.width);
                    let y1 = ((cy + 1) * CHUNK).min(self.height);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            v[y * self.width + x] = true;
                        }
                    }
                }
            }
        }
        if self.n_awake > 0 {
            for &i in &self.awake_list {
                if self.awake[i] {
                    v[i] = true;
                }
            }
        }
        v
    }

    /// Sparse visit indices (observed ∪ awake) without building a full bool mask when empty.
    fn visit_indices(&self) -> Vec<usize> {
        if self.n_observed == 0 && self.n_awake == 0 {
            return Vec::new();
        }
        let mut seen: HashSet<usize> = HashSet::new();
        let mut ids = Vec::new();
        if self.n_observed > 0 {
            for cy in 0..self.n_chunk_y {
                for cx in 0..self.n_chunk_x {
                    let ci = cy * self.n_chunk_x + cx;
                    if !self.chunks[ci].observed {
                        continue;
                    }
                    let x0 = cx * CHUNK;
                    let y0 = cy * CHUNK;
                    let x1 = ((cx + 1) * CHUNK).min(self.width);
                    let y1 = ((cy + 1) * CHUNK).min(self.height);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let i = y * self.width + x;
                            if seen.insert(i) {
                                ids.push(i);
                            }
                        }
                    }
                }
            }
        }
        if self.n_awake > 0 {
            for &i in &self.awake_list {
                if self.awake[i] && seen.insert(i) {
                    ids.push(i);
                }
            }
        }
        ids
    }

    /// Grid water mass = sum of column M (I3).
    pub fn grid_water_mass(&self) -> f64 {
        self.columns.iter().map(Column::water_mass).sum()
    }

    /// Cumulative ET sink (metres water, A = 1). I3: grid_water_mass() + et_lost()
    /// + extract_lost() equals mass ever added (initial + rain/additions).
    pub fn et_lost(&self) -> f64 {
        self.et_lost
    }

    /// Cumulative occupant extract sink (metres water, A = 1). S06.
    pub fn extract_lost(&self) -> f64 {
        self.extract_lost
    }

    /// True if any alive [`OccupantKind::PlantStub`] is present at (x,y). S06.
    pub fn plant_at(&self, x: usize, y: usize) -> bool {
        self.column_at(x, y).occupants.iter().any(|o| {
            o.alive && matches!(o.kind, OccupantKind::PlantStub)
        })
    }

    /// Number of occupants at (x,y) (alive or wilted). S06.
    pub fn occupant_count(&self, x: usize, y: usize) -> usize {
        self.column_at(x, y).occupants.len()
    }

    /// Layer theta at (x,y), layer index i. S06 kernel query.
    pub fn layer_theta_at(&self, x: usize, y: usize, i: usize) -> f64 {
        self.column_at(x, y).layers[i].theta
    }

    /// Add an occupant at (x,y). Err if the cell already has [`MAX_OCCUPANTS`].
    /// Wakes the cell and its 4-neighbors. S08.
    /// S12: if `occ.taxon_id` has a catalog envelope that rejects current climate,
    /// the occupant is not inserted and [`Self::climate_reject`] records the reason.
    pub fn add_occupant(&mut self, x: usize, y: usize, occ: Occupant) -> Result<(), OccupantsFull> {
        let i = self.idx(x, y);
        if let Some(reason) = self.climate_veto_for(&occ) {
            self.climate_reject[i] = reason;
            return Ok(());
        }
        let col = &mut self.columns[i];
        if col.occupants.len() >= MAX_OCCUPANTS {
            return Err(OccupantsFull);
        }
        col.occupants.push(occ);
        self.climate_reject[i] = ClimateReject::None;
        self.hydro_reject[i] = HydroReject::None;
        self.light_reject[i] = LightReject::None;
        self.wake_idx(i);
        Ok(())
    }

    /// Clear all occupants at (x,y).
    pub fn clear_occupants(&mut self, x: usize, y: usize) {
        self.column_at_mut(x, y).occupants.clear();
    }

    /// Clear occupants on every cell.
    pub fn clear_all_occupants(&mut self) {
        for col in &mut self.columns {
            col.occupants.clear();
        }
    }

    /// Set world-wide climate coordinates. Does not change column water. S12.
    pub fn set_climate(&mut self, t_air_c: f64, rain_year_mm: f64) {
        self.t_air_c = t_air_c;
        self.rain_year_mm = rain_year_mm;
    }

    pub fn set_t_air_c(&mut self, t_air_c: f64) {
        self.t_air_c = t_air_c;
    }

    pub fn set_rain_year_mm(&mut self, rain_year_mm: f64) {
        self.rain_year_mm = rain_year_mm;
    }

    pub fn t_air_c(&self) -> f64 {
        self.t_air_c
    }

    pub fn rain_year_mm(&self) -> f64 {
        self.rain_year_mm
    }

    /// Set tick length in base units (1 = one day = prior tick). Must be > 0. S18.
    pub fn set_tick_dt(&mut self, dt: f64) {
        assert!(dt > 0.0 && dt.is_finite(), "tick_dt must be positive");
        self.tick_dt = dt;
        self.v_rest = V_REST * dt.min(1.0);
    }

    pub fn tick_dt(&self) -> f64 {
        self.tick_dt
    }

    /// Elapsed simulated time in seconds (Σ tick_dt · DT_BASE_S). S18.
    pub fn sim_time_s(&self) -> f64 {
        self.elapsed_dt * DT_BASE_S
    }

    /// Continuous rain (m/day); each step adds r·tick_dt. Zero is a drought. S19.
    pub fn set_rain_per_day_m(&mut self, r: f64) {
        assert!(r >= 0.0 && r.is_finite(), "rain_per_day_m must be non-negative");
        self.rain_per_day_m = r;
    }

    pub fn rain_per_day_m(&self) -> f64 {
        self.rain_per_day_m
    }

    /// S18 name kept: sets the per-day rain (S19: rain is per day, not per step).
    pub fn set_rain_per_tick_m(&mut self, r: f64) {
        self.set_rain_per_day_m(r);
    }

    pub fn rain_per_tick_m(&self) -> f64 {
        self.rain_per_day_m
    }

    /// Evaporation multiplier (default 1). 0 gives a hydro-only world (no ET sink). S19.
    pub fn set_et_scale(&mut self, k: f64) {
        assert!(k >= 0.0 && k.is_finite(), "et_scale must be non-negative");
        self.et_scale = k;
    }

    /// Elapsed simulated days (Σ tick_dt). S19.
    pub fn elapsed_days(&self) -> f64 {
        self.elapsed_dt
    }

    /// Tile soil pool for nutrient `id` (0 if absent). S19.
    pub fn soil_pool(&self, x: usize, y: usize, id: &str) -> f64 {
        self.columns[self.idx(x, y)].soil_pools.get(id).copied().unwrap_or(0.0)
    }

    pub fn set_soil_pool(&mut self, x: usize, y: usize, id: &str, v: f64) {
        let i = self.idx(x, y);
        self.columns[i].soil_pools.insert(id.to_string(), v.max(0.0));
    }

    /// Tile dissolved pool for nutrient `id` (0 if absent). S19.
    pub fn dissolved_pool(&self, x: usize, y: usize, id: &str) -> f64 {
        self.columns[self.idx(x, y)].dissolved.get(id).copied().unwrap_or(0.0)
    }

    pub fn set_dissolved_pool(&mut self, x: usize, y: usize, id: &str, v: f64) {
        let i = self.idx(x, y);
        self.columns[i].dissolved.insert(id.to_string(), v.max(0.0));
    }

    /// World air pool for nutrient `id`. S19.
    pub fn air_pool(&self, id: &str) -> f64 {
        self.air.get(id).copied().unwrap_or(0.0)
    }

    /// S19.1 conditions for occupant `slot` on (x,y), computed from current state.
    pub fn conditions(&self, x: usize, y: usize, slot: usize) -> Conditions {
        self.conditions_at(self.idx(x, y), slot)
    }

    /// Add a required nutrient to occupant `slot` on (x,y). Test hook for data-only ids. S19.
    pub fn add_need(&mut self, x: usize, y: usize, slot: usize, need: Need) {
        let i = self.idx(x, y);
        self.columns[i].occupants[slot].needs.push(need);
    }

    /// Mutable store of nutrient `id` on occupant `slot` (x,y). S19.
    pub fn set_store(&mut self, x: usize, y: usize, slot: usize, id: &str, v: f64) {
        let i = self.idx(x, y);
        for n in self.columns[i].occupants[slot].needs.iter_mut() {
            if n.id == id {
                n.store = v;
            }
        }
    }

    /// Store of nutrient `id` on occupant `slot` (x,y). S19.
    pub fn store_of(&self, x: usize, y: usize, slot: usize, id: &str) -> Option<f64> {
        let i = self.idx(x, y);
        self.columns[i].occupants.get(slot)?.needs.iter().find(|n| n.id == id).map(|n| n.store)
    }

    /// Cumulative continuous-rain mass added so far (m, summed over cells, A = 1). S18.
    pub fn rain_added_m(&self) -> f64 {
        self.rain_added_m
    }

    /// Live continuous rain on observed-chunk cells; wakes them. S18.
    fn apply_continuous_rain_live(&mut self) {
        let r = self.rain_per_day_m * self.tick_dt;
        if r <= 0.0 || self.n_observed == 0 {
            return;
        }
        let mut ids: Vec<usize> = Vec::new();
        for cy in 0..self.n_chunk_y {
            for cx in 0..self.n_chunk_x {
                if !self.chunks[cy * self.n_chunk_x + cx].observed {
                    continue;
                }
                for y in cy * CHUNK..((cy + 1) * CHUNK).min(self.height) {
                    for x in cx * CHUNK..((cx + 1) * CHUNK).min(self.width) {
                        ids.push(y * self.width + x);
                    }
                }
            }
        }
        for i in ids {
            self.columns[i].surface_water_m += r;
            self.rain_added_m += r;
            self.wake_idx(i);
        }
    }

    /// Last climate reject reason for cell (x,y). S12.
    pub fn climate_reject(&self, x: usize, y: usize) -> ClimateReject {
        self.climate_reject[self.idx(x, y)]
    }

    /// Last hydro reject reason for cell (x,y). S12.1.
    pub fn hydro_reject(&self, x: usize, y: usize) -> HydroReject {
        self.hydro_reject[self.idx(x, y)]
    }

    /// Last light reject reason for cell (x,y). S13.
    pub fn light_reject(&self, x: usize, y: usize) -> LightReject {
        self.light_reject[self.idx(x, y)]
    }

    /// Replace the world's catalog (tests / custom packs). S12.
    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = catalog;
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Plant a catalog taxon at (x,y) after climate check. Mature: height_frac=1. S12/S14.
    pub fn plant_taxon(
        &mut self,
        x: usize,
        y: usize,
        taxon_id: &str,
    ) -> Result<(), PlantTaxonError> {
        let params = match self.catalog.get(taxon_id) {
            Ok(p) => p.clone(),
            Err(_) => return Err(PlantTaxonError::UnknownTaxon),
        };
        self.plant_params(x, y, &params, 1.0)
    }

    /// Plant a catalog seedling at (x,y): height_frac=H0. S14.
    pub fn plant_seedling(
        &mut self,
        x: usize,
        y: usize,
        taxon_id: &str,
    ) -> Result<(), PlantTaxonError> {
        let params = match self.catalog.get(taxon_id) {
            Ok(p) => p.clone(),
            Err(_) => return Err(PlantTaxonError::UnknownTaxon),
        };
        self.plant_params(x, y, &params, H0)
    }

    /// Plant with explicit OccupantParams and height_frac (test overrides for shade/drain). S14/S14.2.
    /// Production plant_taxon / plant_seedling load shade and drain_ok from the catalog row.
    pub fn plant_params(
        &mut self,
        x: usize,
        y: usize,
        params: &OccupantParams,
        height_frac: f64,
    ) -> Result<(), PlantTaxonError> {
        let mut occ = params.to_plant_stub();
        occ.height_frac = height_frac.clamp(0.0, 1.0);
        occ.shade_class = params.shade;
        occ.drain_ok = params.drain_ok.clone();
        if let Some(reason) = self.climate_veto_for(&occ) {
            let i = self.idx(x, y);
            self.climate_reject[i] = reason;
            return Err(PlantTaxonError::Climate(reason));
        }
        self.add_occupant(x, y, occ)
            .map_err(|_| PlantTaxonError::OccupantsFull)
    }

    /// Read-only crowd/light view of tile (x,y): living count, cap and per living occupant
    /// its layer, bucket load A, crowd counter and last light. Same grouping as the kernel. S17.
    pub fn query_tile(&self, x: usize, y: usize) -> TileView {
        let col = &self.columns[self.idx(x, y)];
        let occs = &col.occupants;
        let occupants: Vec<TileOccupantView> = crowd_layout(&self.catalog, occs)
            .into_iter()
            .map(|(oi, h, _a_eff, kind, lid, load)| {
                let o = &occs[oi];
                TileOccupantView {
                    slot: oi,
                    taxon: o.taxon_id.clone(),
                    height_m: h,
                    height_frac: o.height_frac,
                    layer_id: lid,
                    layer_kind: kind,
                    a: load,
                    over: o.crowd_steps,
                    light: o.last_light,
                    alive: o.alive,
                    dry_steps: o.dry_steps,
                    dark_steps: o.dark_steps,
                    waterlog_steps: o.waterlog_steps,
                    submerge_steps: o.submerge_steps,
                    crowd_steps: o.crowd_steps,
                    root_depth_m: root_depth_now_m(o),
                    max_layer: max_root_layer(col, o),
                    stores: o
                        .needs
                        .iter()
                        .map(|n| {
                            let cap = n.capacity(o.height_frac);
                            let f = if cap > 0.0 { (n.store / cap).clamp(0.0, 1.0) } else { 0.0 };
                            (n.id.clone(), f, n.last_delta)
                        })
                        .collect(),
                    conditions: self.conditions_at(self.idx(x, y), oi),
                }
            })
            .collect();
        TileView {
            living: occupants.len(),
            cap: MAX_OCCUPANTS,
            occupants,
            tick: self.tick_count(),
            pond_m: col.surface_water_m,
            layers: col.layers.iter().map(|l| (l.theta, l.theta_fc())).collect(),
            tick_dt: self.tick_dt,
            sim_time_s: self.sim_time_s(),
            rain_per_day_m: self.rain_per_day_m,
            soil_pools: col.soil_pools.iter().map(|(k, v)| (k.clone(), *v)).collect(),
        }
    }

    /// Live plant path: T_air vs t_min/t_max only (rain_year is not a live kill). S12.1.
    fn climate_veto_for(&self, occ: &Occupant) -> Option<ClimateReject> {
        let Some(ref tid) = occ.taxon_id else {
            return None;
        };
        let Ok(params) = self.catalog.get(tid) else {
            return None;
        };
        let reason = climate_temp_reject(params, self.t_air_c);
        if reason == ClimateReject::None {
            None
        } else {
            Some(reason)
        }
    }

    /// Apply climate filter to occupants in `ids`. S12/S12.1.
    /// `include_rain`: false on live tick (T only); true on catch_up (T + rain_year).
    fn apply_climate_filter_ids(&mut self, ids: &[usize], include_rain: bool) {
        for &i in ids {
            self.apply_climate_filter_at(i, include_rain);
        }
    }

    fn apply_climate_filter_at(&mut self, i: usize, include_rain: bool) {
        let t_air = self.t_air_c;
        let rain_year = self.rain_year_mm;
        // Collect reject decisions without holding &mut columns + catalog together.
        let decisions: Vec<(usize, ClimateReject)> = {
            let col = &self.columns[i];
            let mut out = Vec::new();
            for (oi, occ) in col.occupants.iter().enumerate() {
                if !occ.alive {
                    continue;
                }
                let Some(ref tid) = occ.taxon_id else {
                    continue;
                };
                let Ok(params) = self.catalog.get(tid) else {
                    continue;
                };
                let reason = if include_rain {
                    climate_envelope_reject(params, t_air, rain_year)
                } else {
                    climate_temp_reject(params, t_air)
                };
                if reason != ClimateReject::None {
                    out.push((oi, reason));
                }
            }
            out
        };
        if decisions.is_empty() {
            // If any taxon occupant was evaluated and all passed, clear reject.
            let had_taxon = self.columns[i]
                .occupants
                .iter()
                .any(|o| o.alive && o.taxon_id.is_some());
            if had_taxon {
                self.climate_reject[i] = ClimateReject::None;
            }
            return;
        }
        // First hit wins for cell reason; remove all rejecting indices (high→low).
        self.climate_reject[i] = decisions[0].1;
        let mut remove: Vec<usize> = decisions.into_iter().map(|(oi, _)| oi).collect();
        remove.sort_unstable();
        remove.dedup();
        for oi in remove.into_iter().rev() {
            self.columns[i].occupants.remove(oi);
        }
    }

    /// Waterlog / submerge counters on live visit set. S12.1.
    fn apply_hydro_filter_ids(&mut self, ids: &[usize]) {
        for &i in ids {
            self.apply_hydro_filter_at(i);
        }
    }

    fn apply_hydro_filter_at(&mut self, i: usize) {
        let h_surf = self.columns[i].surface_water_m;
        let waterlogged = cell_waterlogged(&self.columns[i]);

        // Snapshot catalog-derived decisions (avoid borrow clash).
        #[derive(Clone, Copy)]
        enum Kill {
            Waterlog,
            #[allow(dead_code)]
            Submerged, // S19.1: submergence kills via the energy store (CO2 access 0)
        }
        let mut kills: Vec<(usize, Kill)> = Vec::new();
        let occ_len = self.columns[i].occupants.len();
        for oi in 0..occ_len {
            if !self.columns[i].occupants[oi].alive {
                continue;
            }
            let Some(ref tid) = self.columns[i].occupants[oi].taxon_id.clone() else {
                continue;
            };
            let Ok(params) = self.catalog.get(&tid) else {
                continue;
            };
            let hf = self.columns[i].occupants[oi].height_frac.clamp(0.0, 1.0);
            let height = effective_height_m(params) * hf;
            let drain = self.columns[i].occupants[oi].drain_ok.as_deref();
            let immune_wl = drain_ok_has_w(drain);
            let wl_limit = waterlog_limit(drain);

            // Submerge counter (even W taxa).
            if h_surf >= height {
                self.columns[i].occupants[oi].submerge_steps =
                    self.columns[i].occupants[oi].submerge_steps.saturating_add(1);
            } else {
                self.columns[i].occupants[oi].submerge_steps = 0;
            }

            // Waterlog counter (skip if drain_ok contains W).
            // S19.1: full submergence closes CO2 access (energy store), not a waterlog count.
            if immune_wl || h_surf >= height {
                self.columns[i].occupants[oi].waterlog_steps = 0;
            } else if waterlogged {
                self.columns[i].occupants[oi].waterlog_steps =
                    self.columns[i].occupants[oi].waterlog_steps.saturating_add(1);
            } else {
                self.columns[i].occupants[oi].waterlog_steps = 0;
            }

            let sub_steps = self.columns[i].occupants[oi].submerge_steps;
            let wl_steps = self.columns[i].occupants[oi].waterlog_steps;
            // S19.1: submergence kills through the energy store, not a step count.
            let _ = sub_steps;
            if !immune_wl && wl_steps >= wl_limit {
                kills.push((oi, Kill::Waterlog));
            }
        }

        if kills.is_empty() {
            let had_taxon = self.columns[i]
                .occupants
                .iter()
                .any(|o| o.alive && o.taxon_id.is_some());
            if had_taxon {
                self.hydro_reject[i] = HydroReject::None;
            }
            return;
        }

        // First kill wins for cell reason; remove all (high→low).
        self.hydro_reject[i] = match kills[0].1 {
            Kill::Waterlog => HydroReject::Waterlog,
            Kill::Submerged => HydroReject::Submerged,
        };
        let mut remove: Vec<usize> = kills.into_iter().map(|(oi, _)| oi).collect();
        remove.sort_unstable();
        remove.dedup();
        for oi in remove.into_iter().rev() {
            self.columns[i].occupants.remove(oi);
        }
    }

    /// Height-band light filter on live visit set. S13.1.
    fn apply_light_filter_ids(&mut self, ids: &[usize]) {
        for &i in ids {
            self.apply_light_filter_at(i);
        }
    }

    fn apply_light_filter_at(&mut self, i: usize) {
        let occ_len = self.columns[i].occupants.len();
        if occ_len == 0 {
            return;
        }

        // Traits snapshot: (oi, height, alpha_eff, l_min, canopy) for alive occupants.
        let mut rows: Vec<(usize, f64, f64, f64, bool)> = Vec::new();
        for oi in 0..occ_len {
            if !self.columns[i].occupants[oi].alive {
                continue;
            }
            let (h, a, lmin, canopy) =
                light_traits_for_occupant(&self.catalog, &self.columns[i].occupants[oi]);
            rows.push((oi, h, a, lmin, canopy));
        }
        // Tallest first; stable on equal height (insert order).
        rows.sort_by(|a, b| {
            b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)
        });

        // S16.3 canopy layers: woody rows grouped by height layer; each layer has its own
        // A_L = Σ α_eff and s_L = 1/A_L when A_L > 1. Herbs are not in any layer.
        let woody: Vec<usize> = (0..rows.len()).filter(|&k| rows[k].4).collect();
        let woody_h: Vec<f64> = woody.iter().map(|&k| rows[k].1).collect();
        let layer_of = canopy_layers(&woody_h);
        let n_layers = layer_of.iter().map(|&x| x + 1).max().unwrap_or(0);
        let mut layer_scale = vec![1.0_f64; n_layers];
        for (lid, sc) in layer_scale.iter_mut().enumerate() {
            let (_a_layer, s_layer) = canopy_compress_scale(
                woody.iter().zip(&layer_of).filter(|(_, &l)| l == lid).map(|(&k, _)| rows[k].2),
            );
            *sc = s_layer;
        }
        // Per-row layer id (usize::MAX for herbs) and s_canopy for woody rows.
        let mut row_layer = vec![usize::MAX; rows.len()];
        for (w, &k) in woody.iter().enumerate() {
            row_layer[k] = layer_of[w];
        }
        let s_canopy_of = |k: usize| -> f64 {
            if row_layer[k] == usize::MAX { 1.0 } else { layer_scale[row_layer[k]] }
        };

        let mut l = L0;
        let dark_kills: Vec<usize> = Vec::new();
        let mut crowd_kills: Vec<usize> = Vec::new();
        // Received L per canopy member (oi, L) for the canopy thin after the light walk.
        let mut canopy_received: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n_layers];
        let mut idx = 0;
        while idx < rows.len() {
            // Light band: consecutive (sorted) occupants within H_BAND of the tallest member.
            let band_top_h = rows[idx].1;
            let mut end = idx;
            while end + 1 < rows.len() && band_top_h - rows[end + 1].1 <= H_BAND {
                end += 1;
            }

            // Herb crowd band load A_b = Σ α_eff over herb members only (S15; tree/shrub are
            // in the canopy bucket instead). Compress before S13.2.
            let (_a_b, s_b) =
                band_compress_scale(rows[idx..=end].iter().filter(|r| !r.4).map(|r| r.2));
            // Each member's compressed α uses its own crowd bucket scale.
            let compressed: Vec<f64> = (idx..=end)
                .map(|k| rows[k].2 * if rows[k].4 { s_canopy_of(k) } else { s_b })
                .collect();

            // All members of the light band receive the same incoming L (S13.1 H_BAND).
            let received = l;
            for k in idx..=end {
                let (oi, _h, _alpha, l_min, canopy) = rows[k];
                self.columns[i].occupants[oi].last_light = Some(received);
                self.columns[i].occupants[oi].band_scale =
                    if canopy { s_canopy_of(k) } else { s_b };
                if canopy {
                    canopy_received[row_layer[k]].push((oi, received));
                }
                if received < l_min {
                    self.columns[i].occupants[oi].dark_steps =
                        self.columns[i].occupants[oi].dark_steps.saturating_add(1);
                } else {
                    self.columns[i].occupants[oi].dark_steps = 0;
                }
                // S19: darkness kills through the energy store, not a step count.
            }

            // Herb crowd counter / thin (A_b>1 ⇔ s_b < 1). S15.
            let herb_members: Vec<(usize, f64)> = rows[idx..=end]
                .iter()
                .filter(|r| !r.4)
                .map(|r| (r.0, received))
                .collect();
            if let Some(oi) = self.crowd_bucket_step(i, &herb_members, s_b, &dark_kills) {
                crowd_kills.push(oi);
            }

            // Overlap cover transmission AFTER compress: C=min(C_MAX,1-Π(1-α')); T=max(T_MIN,1-C).
            let c = overlap_cover_from_alphas(compressed);
            let t = cover_transmission(c);
            l *= t;
            idx = end + 1;
        }

        // Tree/shrub canopy-layer crowd counter / thin (A_L>1 ⇔ s_L < 1). S16.2/S16.3.
        for (lid, members) in canopy_received.iter().enumerate() {
            if let Some(oi) = self.crowd_bucket_step(i, members, layer_scale[lid], &dark_kills) {
                crowd_kills.push(oi);
            }
        }

        let mut kills = dark_kills;
        let had_dark = !kills.is_empty();
        kills.extend(crowd_kills);
        if kills.is_empty() {
            let had_alive = self.columns[i].occupants.iter().any(|o| o.alive);
            if had_alive {
                self.light_reject[i] = LightReject::None;
            }
            return;
        }

        if had_dark {
            self.light_reject[i] = LightReject::Dark;
        } else {
            // Crowd thin only — not a dark reject.
            let had_alive = self.columns[i].occupants.iter().any(|o| o.alive);
            if had_alive {
                self.light_reject[i] = LightReject::None;
            }
        }
        kills.sort_unstable();
        kills.dedup();
        for oi in kills.into_iter().rev() {
            if oi < self.columns[i].occupants.len() {
                self.columns[i].occupants.remove(oi);
            }
        }
    }

    /// One crowd step for a bucket (herb band or tree/shrub canopy). `members` = (oi, received L).
    /// s < 1 (load>1): bump counters; at T_CROWD return the weakest (lowest f_L·f_w·f_T·height_frac;
    /// tie lower frac, then lower index) and reset the bucket. s = 1: reset counters. S15/S16.2.
    fn crowd_bucket_step(
        &mut self,
        i: usize,
        members: &[(usize, f64)],
        s: f64,
        dark_kills: &[usize],
    ) -> Option<usize> {
        if members.is_empty() {
            return None;
        }
        if s >= 1.0 {
            for &(oi, _) in members {
                self.columns[i].occupants[oi].crowd_steps = 0;
            }
            return None;
        }
        for &(oi, _) in members {
            self.columns[i].occupants[oi].crowd_steps =
                self.columns[i].occupants[oi].crowd_steps.saturating_add(1);
        }
        let overcrowded = members
            .iter()
            .any(|&(oi, _)| self.columns[i].occupants[oi].crowd_steps >= T_CROWD);
        if !overcrowded {
            return None;
        }
        let t_air = self.t_air_c;
        let mut best: Option<(f64, f64, usize)> = None;
        for &(oi, received) in members {
            if dark_kills.contains(&oi) {
                continue;
            }
            let fit = self.crowd_fitness_at(i, oi, received, t_air);
            let hf = self.columns[i].occupants[oi].height_frac;
            let key = (fit, hf, oi);
            match best {
                None => best = Some(key),
                Some(cur) => {
                    let worse = key.0 < cur.0
                        || (key.0 == cur.0 && key.1 < cur.1)
                        || (key.0 == cur.0 && key.1 == cur.1 && key.2 < cur.2);
                    if worse {
                        best = Some(key);
                    }
                }
            }
        }
        // Reset bucket counters after a thin so the next streak starts fresh.
        for &(oi, _) in members {
            self.columns[i].occupants[oi].crowd_steps = 0;
        }
        best.map(|(_, _, oi)| oi)
    }

    /// Fitness score for crowd thin: f_L · f_w · f_T · height_frac. S15.
    fn crowd_fitness_at(&self, i: usize, oi: usize, received: f64, t_air: f64) -> f64 {
        let occ = &self.columns[i].occupants[oi];
        if !occ.alive {
            return f64::INFINITY; // skip dead
        }
        let (form, t_min, t_max) = match occ.taxon_id.as_deref() {
            Some(tid) => match self.catalog.get(tid) {
                Ok(p) => (p.form, p.t_min_c, p.t_max_c),
                Err(_) => (Form::Herb, None, None),
            },
            None => (Form::Herb, None, None),
        };
        let l_min = l_min_for_form(form);
        let l_opt = l_opt_for_shade(occ.shade_class);
        let f_l = f_l_growth(received, l_min, l_opt);
        let f_w = f_w_growth(&self.columns[i], occ);
        let f_t = f_t_growth(t_air, t_min, t_max);
        f_l * f_w * f_t * occ.height_frac
    }

    /// S19 nutrient stores: for every living occupant iterate its need list; recharge from the
    /// need's source, spend use·dt, clamp to capacity(height_frac). Any empty store kills; the
    /// remainder returns to its source pool (water → top soil, soil pools → pool, air → air).
    fn apply_stores_ids(&mut self, ids: &[usize]) {
        for &i in ids {
            self.apply_stores_at(i);
        }
    }

    /// S19.1 conditions for occupant `oi` on tile index `i`, computed from current state.
    pub(crate) fn conditions_at(&self, i: usize, oi: usize) -> Conditions {
        let col = &self.columns[i];
        let o = &col.occupants[oi];
        let params = o.taxon_id.as_deref().and_then(|t| self.catalog.get(t).ok());
        let (height_m, l_min) = match params {
            Some(p) => (
                effective_height_m(p) * o.height_frac.clamp(0.0, 1.0),
                l_min_for_form(p.form),
            ),
            None => (f64::INFINITY, l_min_for_form(Form::Herb)),
        };
        let submerged = col.surface_water_m >= height_m;
        let light = o.last_light.map_or(true, |l| l >= l_min);
        let co2 = if !submerged {
            true
        } else {
            o.takes_dissolved && col.dissolved.get(POOL_CARBON).copied().unwrap_or(0.0) > 0.0
        };
        let root_o2 = root_o2_open(col, o);
        let temp = params.map_or(true, |p| climate_temp_reject(p, self.t_air_c) == ClimateReject::None);
        Conditions { light, co2, root_o2, temp, submerged }
    }

    fn apply_stores_at(&mut self, i: usize) {
        let dt = self.tick_dt;
        let mut deaths: Vec<(usize, Option<Conditions>)> = Vec::new();
        for oi in 0..self.columns[i].occupants.len() {
            if !self.columns[i].occupants[oi].alive {
                continue;
            }
            let cond = self.conditions_at(i, oi);
            let hf = self.columns[i].occupants[oi].height_frac;
            let band = self.columns[i].occupants[oi].band_scale;
            let water_taken = self.columns[i].occupants[oi].water_taken;
            self.columns[i].occupants[oi].water_taken = 0.0;
            let n_needs = self.columns[i].occupants[oi].needs.len();
            // A store already empty at step start (e.g. emptied externally) kills now,
            // before any recharge or spend this step.
            if self.columns[i].occupants[oi]
                .needs
                .iter()
                .any(|n| n.use_per_day > 0.0 && n.store <= 0.0)
            {
                deaths.push((oi, Some(cond)));
                continue;
            }
            // Fixation also needs a non-empty water store (checked at step start).
            let water_ok = self.columns[i].occupants[oi]
                .needs
                .iter()
                .filter(|n| n.source == NutrientSource::SoilWater)
                .all(|n| n.store > 0.0);
            let fix_open = cond.light && cond.co2 && cond.temp && water_ok;
            let mut empty = false;
            let mut n_spend = 0.0;
            for ni in 0..n_needs {
                let (id, source, use_d, cap, store) = {
                    let n = &self.columns[i].occupants[oi].needs[ni];
                    (n.id.clone(), n.source, n.use_per_day, n.capacity(hf), n.store.min(n.capacity(hf)))
                };
                if use_d <= 0.0 {
                    continue; // a zero-use need is not required
                }
                let spend = match source {
                    NutrientSource::SoilWater => use_d * band * dt,
                    _ => use_d * dt,
                };
                let want = spend + (cap - store).max(0.0);
                let recharge = match source {
                    // Root O2 gates soil uptake (water extraction is gated in the hydro sink).
                    NutrientSource::SoilWater => water_taken,
                    NutrientSource::Light => {
                        if !fix_open {
                            0.0
                        } else if cond.submerged {
                            // Submerged with dissolved access: fixation draws the carbon pool.
                            let pool =
                                self.columns[i].dissolved.entry(POOL_CARBON.to_string()).or_insert(0.0);
                            let t = want.min(*pool).max(0.0);
                            *pool -= t;
                            t
                        } else {
                            want
                        }
                    }
                    NutrientSource::Air => {
                        let pool = self.air.entry(id.clone()).or_insert(0.0);
                        let t = want.min(*pool).max(0.0);
                        *pool -= t;
                        t
                    }
                    NutrientSource::SoilPool => {
                        if cond.root_o2 {
                            let pool = self.columns[i].soil_pools.entry(id.clone()).or_insert(0.0);
                            let t = want.min(*pool).max(0.0);
                            *pool -= t;
                            t
                        } else {
                            0.0
                        }
                    }
                };
                let next = (store + recharge - spend).min(cap);
                let n = &mut self.columns[i].occupants[oi].needs[ni];
                n.last_delta = next - store;
                n.store = next.max(0.0);
                // S20: nitrogen spend = use·dt this step (spent even when uptake refills the store).
                if source == NutrientSource::SoilPool && id == NUT_NITROGEN {
                    n_spend += spend;
                }
                if next <= 1e-12 * use_d.max(1e-12) {
                    empty = true;
                }
            }
            if empty {
                deaths.push((oi, Some(cond)));
            }
            // S20: litter return of this step's nitrogen spend (catalog plants only).
            if n_spend > 0.0 {
                if let Some(form) = self.columns[i].occupants[oi]
                    .taxon_id
                    .as_deref()
                    .and_then(|t| self.catalog.get(t).ok())
                    .map(|p| p.form)
                {
                    *self.columns[i]
                        .soil_pools
                        .entry(NUT_NITROGEN.to_string())
                        .or_insert(0.0) += litter_n_fraction(form) * n_spend;
                }
            }
        }
        if deaths.is_empty() {
            return;
        }
        for (oi, cond) in deaths.iter().rev() {
            if let Some(c) = cond {
                if c.submerged && !c.co2 {
                    self.hydro_reject[i] = HydroReject::Submerged;
                } else if !c.light {
                    self.light_reject[i] = LightReject::Dark;
                }
            }
            let occ = self.columns[i].occupants.remove(*oi);
            self.return_stores(i, &occ);
        }
        self.wake_idx(i);
    }

    /// S20 deposition: N_DEPOSITION_PER_DAY·dt to each visited tile's soil nitrogen pool.
    fn apply_deposition_ids(&mut self, ids: &[usize]) {
        let add = N_DEPOSITION_PER_DAY * self.tick_dt;
        for &i in ids {
            *self.columns[i].soil_pools.entry(NUT_NITROGEN.to_string()).or_insert(0.0) += add;
        }
    }

    /// S20 fixation flux: a living plant draws n_fix_rate·height_frac·dt from the world air N2
    /// pool and deposits it into its tile soil nitrogen pool. Zero if its water or energy store
    /// is empty (plants that died this step are already removed).
    fn apply_nitrogen_flux_ids(&mut self, ids: &[usize]) {
        let dt = self.tick_dt;
        for &i in ids {
            for oi in 0..self.columns[i].occupants.len() {
                let o = &self.columns[i].occupants[oi];
                if !o.alive {
                    continue;
                }
                let rate = o
                    .taxon_id
                    .as_deref()
                    .and_then(|t| self.catalog.get(t).ok())
                    .map_or(0.0, |p| p.n_fix_rate);
                if rate <= 0.0 {
                    continue;
                }
                let stores_ok = o
                    .needs
                    .iter()
                    .filter(|n| n.id == NUT_WATER || n.id == NUT_ENERGY)
                    .all(|n| n.store > 0.0);
                if !stores_ok {
                    continue;
                }
                let want = rate * o.height_frac.clamp(0.0, 1.0) * dt;
                let air = self.air.entry(AIR_N2.to_string()).or_insert(0.0);
                let got = want.min(*air).max(0.0);
                *air -= got;
                *self.columns[i].soil_pools.entry(NUT_NITROGEN.to_string()).or_insert(0.0) += got;
            }
        }
    }

    /// Death return: water → top soil layer (un-extract), soil pools → pool, air → air. S19.
    fn return_stores(&mut self, i: usize, occ: &Occupant) {
        for n in &occ.needs {
            let r = n.store.max(0.0);
            if r <= 0.0 {
                continue;
            }
            match n.source {
                NutrientSource::SoilWater => {
                    if let Some(top) = self.columns[i].layers.first_mut() {
                        if top.thickness_m > 0.0 {
                            top.theta += r / top.thickness_m;
                            self.extract_lost -= r;
                        }
                    }
                }
                NutrientSource::SoilPool => {
                    *self.columns[i].soil_pools.entry(n.id.clone()).or_insert(0.0) += r;
                }
                NutrientSource::Air => {
                    *self.air.entry(n.id.clone()).or_insert(0.0) += r;
                }
                NutrientSource::Light => {}
            }
        }
    }

    /// Growth clock on live visit set (once per live tick, after light). S14.
    fn apply_growth_ids(&mut self, ids: &[usize]) {
        for &i in ids {
            self.apply_growth_at(i);
        }
    }

    fn apply_growth_at(&mut self, i: usize) {
        let t_air = self.t_air_c;
        let occ_len = self.columns[i].occupants.len();
        for oi in 0..occ_len {
            if !self.columns[i].occupants[oi].alive {
                continue;
            }
            let Some(ref tid) = self.columns[i].occupants[oi].taxon_id.clone() else {
                continue;
            };
            let Ok(params) = self.catalog.get(&tid) else {
                continue;
            };
            let form = params.form;
            let l_min = l_min_for_form(form);
            let l_opt = l_opt_for_shade(self.columns[i].occupants[oi].shade_class);
            let l = self.columns[i].occupants[oi].last_light.unwrap_or(0.0);
            let f_l = f_l_growth(l, l_min, l_opt);
            let f_w = f_w_growth(&self.columns[i], &self.columns[i].occupants[oi]);
            let f_t = f_t_growth(t_air, params.t_min_c, params.t_max_c);
            let d0 = delta0_for_form(form);
            let hf = self.columns[i].occupants[oi].height_frac;
            let next = (hf + d0 * f_l * f_w * f_t * self.tick_dt).clamp(H0, 1.0);
            self.columns[i].occupants[oi].height_frac = next;
        }
    }

    /// True if any living occupant on `ids` still lacks last_light. S14.1.
    fn work_set_needs_light(&self, ids: &[usize]) -> bool {
        for &i in ids {
            for occ in &self.columns[i].occupants {
                if occ.alive && occ.last_light.is_none() {
                    return true;
                }
            }
        }
        false
    }

    /// True when an occupant can attempt seed rain this tick. S16.
    fn occupant_is_fertile(occ: &Occupant) -> bool {
        occ.alive && occ.height_frac >= F_FERTILE
    }

    /// Whether dispersal allows placing a seed from `src` onto `dst` (may be same cell). S16.
    fn dispersal_allows_target(
        &self,
        dispersal: Option<&str>,
        src: usize,
        dst: usize,
    ) -> bool {
        let same = src == dst;
        let kind = dispersal.map(str::trim).unwrap_or("");
        match kind {
            "wind" | "animal" => true,
            "water" => {
                if same {
                    true
                } else {
                    let dst_col = &self.columns[dst];
                    dst_col.surface_water_m > 0.0
                        || dst_col.elevation_m < self.columns[src].elevation_m
                }
            }
            // short / empty / other: same cell only
            _ => same,
        }
    }

    /// First legal seed target in order N,E,S,W,same with a free slot. S16.
    fn find_seed_target(&self, src: usize, dispersal: Option<&str>) -> Option<usize> {
        let x = (src % self.width) as i32;
        let y = (src / self.width) as i32;
        let mut candidates: Vec<usize> = Vec::with_capacity(5);
        for &(dx, dy) in &NEIGHBOR_OFFSETS {
            let nx = x + dx;
            let ny = y + dy;
            if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                continue;
            }
            candidates.push(ny as usize * self.width + nx as usize);
        }
        candidates.push(src);
        for dst in candidates {
            if !self.dispersal_allows_target(dispersal, src, dst) {
                continue;
            }
            if self.columns[dst].occupants.len() < MAX_OCCUPANTS {
                return Some(dst);
            }
        }
        None
    }

    /// One seed attempt per fertile occupant on `ids` after growth. No RNG. S16.
    fn apply_seed_rain_ids(&mut self, ids: &[usize]) {
        if ids.is_empty() {
            return;
        }
        // Snapshot fertile parents after growth (new seedlings are not fertile).
        let mut attempts: Vec<(usize, String)> = Vec::new();
        for &i in ids {
            for occ in &self.columns[i].occupants {
                if Self::occupant_is_fertile(occ) {
                    if let Some(ref tid) = occ.taxon_id {
                        attempts.push((i, tid.clone()));
                    }
                }
            }
        }
        for (src, tid) in attempts {
            let params = match self.catalog.get(&tid) {
                Ok(p) => p.clone(),
                Err(_) => continue,
            };
            let Some(dst) = self.find_seed_target(src, params.dispersal.as_deref()) else {
                continue;
            };
            // Re-check slot (prior attempts this pass may have filled the cell).
            if self.columns[dst].occupants.len() >= MAX_OCCUPANTS {
                continue;
            }
            let occ = params.to_seedling();
            // Live plant path climate veto (T only); rejected seeds are skipped.
            if self.climate_veto_for(&occ).is_some() {
                continue;
            }
            let x = dst % self.width;
            let y = dst / self.width;
            // Use add_occupant for wake + reject clear; slot already checked.
            let _ = self.add_occupant(x, y, occ);
        }
    }

        /// One light walk (compress + crowd) then one growth step on the work set. S14.1/S15.
    /// When any living occupant is present, light runs every calendar block so the crowd
    /// counter matches live per-block cadence; empty work sets skip the O(n) light walk.
    /// L held for the block via last_light; θ/T from current catch_up aggregates.
    #[allow(dead_code)]
    fn apply_catchup_light_and_growth(&mut self, ids: &[usize]) {
        if ids.is_empty() {
            return;
        }
        let any_alive = ids.iter().any(|&i| {
            self.columns[i].occupants.iter().any(|o| o.alive)
        });
        if any_alive {
            self.apply_light_filter_ids(ids);
        }
        self.apply_growth_ids(ids);
        // S16: seed rain once per calendar block after growth (same cadence as live).
        self.apply_seed_rain_ids(ids);
    }

    /// Infiltrate every column (rate-limited); no runoff/drain; advances clock.
    pub fn tick_infiltration(&mut self) {
        self.infiltrate_all();
        self.clock.advance();
    }

    /// Full step (S19): elapsed += dt; rain r·dt; hydro; clock += 1; then on the visit set
    /// ET → uptake → lake_snap → climate(T) → waterlog → light → growth → stores → seed.
    /// No rule reads the step count.
    pub fn tick(&mut self) {
        self.elapsed_dt += self.tick_dt;
        self.apply_continuous_rain_live();
        // S10: fully ignored + asleep worlds must stay wall-clock cheap (no O(n) scans).
        if self.n_observed == 0 && self.n_awake == 0 {
            self.last_hydro_visits = 0;
            self.clock.advance();
            for ch in &mut self.chunks {
                ch.t_away = ch.t_away.saturating_add(1);
            }
            self.seed_day_acc += self.tick_dt;
            return;
        }

        self.hydro_step();
        self.clock.advance();

        // S09: ignored chunks accumulate away-time each live tick.
        for ch in &mut self.chunks {
            if !ch.observed {
                ch.t_away = ch.t_away.saturating_add(1);
            }
        }
        let ids = self.visit_indices();
        self.sink_and_life_ids(&ids, false);
    }

    /// S19 shared step tail (live and catch_up): sinks every step, then filters, growth,
    /// nutrient stores and seed attempts (one per elapsed day).
    fn sink_and_life_ids(&mut self, ids: &[usize], catchup: bool) {
        self.seed_day_acc += self.tick_dt;
        let n_seed = (self.seed_day_acc + 1e-9).floor().max(0.0);
        self.seed_day_acc = (self.seed_day_acc - n_seed).max(0.0);
        if ids.is_empty() {
            return;
        }
        let mut sink_busy: HashSet<usize> = HashSet::new();
        self.et_pass_ids(&mut sink_busy, ids);
        self.occupant_pass_ids(&mut sink_busy, ids);
        self.lake_snap_ids(ids);
        // S19: sinks run every step and do not touch the rest flag (hydro owns rest/awake;
        // observed cells are visited every step regardless, ignored chunks use catch_up).
        let _ = sink_busy;
        self.apply_climate_filter_ids(ids, catchup);
        self.apply_hydro_filter_ids(ids);
        // S20: deposition runs on every visited tile each step, plants or not.
        self.apply_deposition_ids(ids);
        let any_alive = ids.iter().any(|&i| self.columns[i].occupants.iter().any(|o| o.alive));
        if any_alive {
            self.apply_light_filter_ids(ids);
            self.apply_growth_ids(ids);
            self.apply_stores_ids(ids);
            self.apply_nitrogen_flux_ids(ids);
            let n = (n_seed as usize).min(MAX_OCCUPANTS);
            for _ in 0..n {
                self.apply_seed_rain_ids(ids);
            }
        }
    }

    /// S19 catch-up: optional source dump (K·rain_per_step), then K of the same step as a
    /// live step over every cell (climate adds rain_year). Clock += K; elapsed += K·dt.
    pub fn catch_up(&mut self, k: u32, rain_per_step: f64) {
        debug_assert!(rain_per_step >= 0.0, "rain_per_step must be non-negative");
        let n = self.columns.len();
        if k > 0 && rain_per_step > 0.0 {
            let add = (k as f64) * rain_per_step;
            for i in 0..n {
                self.columns[i].surface_water_m += add;
                self.wake_idx(i);
            }
        }
        let all_ids: Vec<usize> = (0..n).collect();
        for _ in 0..k {
            self.elapsed_dt += self.tick_dt;
            let r = self.rain_per_day_m * self.tick_dt;
            if r > 0.0 {
                for i in 0..n {
                    self.columns[i].surface_water_m += r;
                    self.rain_added_m += r;
                    self.wake_idx(i);
                }
            }
            self.hydro_step();
            self.clock.advance();
            self.sink_and_life_ids(&all_ids, true);
        }
    }

    /// Hydro-only step (no clock, no ET): visit = observed ∪ awake. S09.
    fn hydro_step(&mut self) {
        if self.n_observed == 0 && self.n_awake == 0 {
            self.last_hydro_visits = 0;
            return;
        }
        let ids = self.visit_indices();
        self.hydro_step_active_ids(&ids, None);
    }

    /// Hydro-only step over an explicit active mask.
    /// If `receiver_bound` is set, pond/soil edges may only deliver inside that mask
    /// (used by [`Self::catch_up_chunk`] to keep flux inside chunk+halo).
    fn hydro_step_active(&mut self, active: &[bool], receiver_bound: Option<&HashSet<usize>>) {
        let active_ids: Vec<usize> = active
            .iter()
            .enumerate()
            .filter_map(|(i, &a)| if a { Some(i) } else { None })
            .collect();
        self.hydro_step_active_ids(&active_ids, receiver_bound);
    }

    fn hydro_step_active_ids(
        &mut self,
        active_ids: &[usize],
        receiver_bound: Option<&HashSet<usize>>,
    ) {
        self.last_hydro_visits = active_ids.len();
        if active_ids.is_empty() {
            return;
        }
        let mut busy: HashSet<usize> = HashSet::new();
        let mut flux_ids: Vec<usize> = Vec::new();
        let mut flux_seen: HashSet<usize> = HashSet::new();

        self.infiltrate_active_ids(active_ids, &mut busy);
        self.pond_pass_ids(active_ids, &mut busy, &mut flux_seen, &mut flux_ids, receiver_bound);
        let percolated = self.percolate_active_ids(active_ids, &mut busy);
        self.lateral_drain_pass_ids(
            &percolated,
            active_ids,
            &mut busy,
            &mut flux_seen,
            &mut flux_ids,
            receiver_bound,
        );
        self.lake_snap_ids(active_ids);

        for &i in &flux_ids {
            self.wake_idx(i);
        }
        for &i in active_ids {
            // Only update rest flags for cells we visited; ignored sleepers stay put.
            let is_busy = busy.contains(&i);
            self.at_rest[i] = !is_busy;
            if is_busy {
                self.wake_one(i);
            }
        }
        self.prune_awake();
    }

    /// Wake cell i and its 4-neighbors (clear at_rest, enter awake set). S08.
    fn wake_idx(&mut self, i: usize) {
        self.wake_one(i);
        let x = i % self.width;
        let y = i / self.width;
        for &(dx, dy) in &NEIGHBOR_OFFSETS {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                continue;
            }
            let j = ny as usize * self.width + nx as usize;
            self.wake_one(j);
        }
    }

    #[inline]
    fn wake_one(&mut self, i: usize) {
        if !self.awake[i] {
            self.awake[i] = true;
            self.n_awake += 1;
            self.awake_list.push(i);
        }
        self.at_rest[i] = false;
    }

    /// Drop awake cells that are at_rest with all 4-neighbors at_rest. S08.
    fn prune_awake(&mut self) {
        if self.n_awake == 0 {
            return;
        }
        let awake_ids = self.awake_list.clone();
        let mut leave: Vec<usize> = Vec::new();
        for &i in &awake_ids {
            if !self.awake[i] {
                continue;
            }
            if !self.at_rest[i] {
                continue;
            }
            let x = i % self.width;
            let y = i / self.width;
            let mut all_nbrs_rest = true;
            for &(dx, dy) in &NEIGHBOR_OFFSETS {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                    continue;
                }
                let j = ny as usize * self.width + nx as usize;
                if !self.at_rest[j] {
                    all_nbrs_rest = false;
                    break;
                }
            }
            if all_nbrs_rest {
                leave.push(i);
            }
        }
        for i in leave {
            if self.awake[i] {
                self.awake[i] = false;
                self.n_awake = self.n_awake.saturating_sub(1);
            }
        }
        // Compact sparse list.
        self.awake_list.retain(|&i| self.awake[i]);
        debug_assert_eq!(self.awake_list.len(), self.n_awake);
    }

    /// Tick until every column is quiescent (surface dry or saturated).
    /// Bound accounts for Sand I_max rate limiting plus pond redistribute.
    pub fn tick_until_surface_dry_or_saturated(&mut self) {
        let max_layers = self
            .columns
            .iter()
            .map(|c| c.layers.len())
            .max()
            .unwrap_or(0);
        let max_h = self
            .columns
            .iter()
            .map(|c| c.surface_water_m)
            .fold(0.0_f64, f64::max);
        let min_i_max = self
            .columns
            .iter()
            .map(|c| c.i_max())
            .fold(f64::INFINITY, f64::min);
        let min_i_max = if min_i_max.is_finite() && min_i_max > 0.0 {
            min_i_max
        } else {
            Texture::Sand.i_max()
        };
        // ceil(h / I_max) infiltrate steps + layers + pond slack, × grid size.
        let infil_ticks = ((max_h / min_i_max).ceil() as usize).saturating_add(1);
        let cells = self.width.saturating_mul(self.height).max(1);
        let max_steps = infil_ticks
            .saturating_add(max_layers)
            .saturating_add(8)
            .saturating_mul(cells)
            .max(64);

        for _ in 0..max_steps {
            if self.columns.iter().all(Column::is_quiescent) {
                break;
            }
            self.tick();
        }
    }


    fn infiltrate_active_ids(&mut self, active_ids: &[usize], busy: &mut HashSet<usize>) {
        for &i in active_ids {
            let moved = self.columns[i].infiltrate_step(self.tick_dt, self.v_rest);
            if moved > self.v_rest {
                busy.insert(i);
            }
        }
    }

    fn percolate_active_ids(
        &mut self,
        active_ids: &[usize],
        busy: &mut HashSet<usize>,
    ) -> HashMap<usize, f64> {
        let mut out = HashMap::new();
        for &i in active_ids {
            let moved = self.columns[i].percolate_step(self.tick_dt, self.v_rest);
            if moved != 0.0 {
                out.insert(i, moved);
            }
            if moved > self.v_rest {
                busy.insert(i);
            }
        }
        out
    }

    fn et_pass_ids(&mut self, busy: &mut HashSet<usize>, ids: &[usize]) {
        for &i in ids {
            let (take, from_pond) = {
                let col = &self.columns[i];
                let c = overlap_cover_from_alphas(
                    col.occupants
                        .iter()
                        .map(|o| alpha_for_occupant(&self.catalog, o)),
                );
                let shade_factor = 1.0 - c;
                if col.surface_water_m > 0.0 {
                    let e_eff = E_OPEN * SINK_PER_DAY * self.et_scale * shade_factor * self.tick_dt;
                    (col.surface_water_m.min(e_eff), true)
                } else if let Some(top) = col.layers.first() {
                    let e_eff = E_SOIL * SINK_PER_DAY * self.et_scale * shade_factor * self.tick_dt;
                    ((top.theta * top.thickness_m).min(e_eff), false)
                } else {
                    (0.0, false)
                }
            };
            if take <= self.v_rest {
                continue;
            }
            busy.insert(i);
            let col = &mut self.columns[i];
            if from_pond {
                col.surface_water_m = (col.surface_water_m - take).max(0.0);
            } else if let Some(top) = col.layers.first_mut() {
                let mass = (top.theta * top.thickness_m - take).max(0.0);
                top.theta = if top.thickness_m > 0.0 {
                    mass / top.thickness_m
                } else {
                    0.0
                };
            }
            self.et_lost += take;
        }
    }

    fn occupant_pass_ids(&mut self, busy: &mut HashSet<usize>, ids: &[usize]) {
        for &i in ids {
            let occ_len = self.columns[i].occupants.len();
            if occ_len == 0 {
                continue;
            }
            let mut cell_taken = 0.0f64;
            for oi in 0..occ_len {
                if !self.columns[i].occupants[oi].alive {
                    continue;
                }
                let u = {
                    let o = &self.columns[i].occupants[oi];
                    // S19: per-day uptake plus refill of the water store deficit.
                    let base = o.uptake_max * SINK_PER_DAY * o.band_scale * self.tick_dt;
                    let deficit = o
                        .needs
                        .iter()
                        .find(|n| n.source == NutrientSource::SoilWater)
                        .map(|n| (n.capacity(o.height_frac) - n.store).max(0.0))
                        .unwrap_or(0.0);
                    // S19.1: root O2 closed (waterlogged, no dissolved access) → no soil uptake.
                    if !root_o2_open(&self.columns[i], o) {
                        0.0
                    } else {
                        base + deficit
                    }
                };
                let root = root_access(&self.columns[i], &self.columns[i].occupants[oi]);
                let mut taken = 0.0f64;
                for k in 0..N_LAYERS {
                    if k >= self.columns[i].layers.len() {
                        break;
                    }
                    let demand = u * root[k];
                    if demand <= 0.0 {
                        continue;
                    }
                    let layer = &mut self.columns[i].layers[k];
                    let avail = (layer.theta * layer.thickness_m).max(0.0);
                    let take = demand.min(avail);
                    if take <= 0.0 {
                        continue;
                    }
                    let mass = (avail - take).max(0.0);
                    layer.theta = if layer.thickness_m > 0.0 {
                        mass / layer.thickness_m
                    } else {
                        0.0
                    };
                    taken += take;
                }
                if taken == 0.0 {
                    self.columns[i].occupants[oi].dry_steps =
                        self.columns[i].occupants[oi].dry_steps.saturating_add(1);
                } else {
                    self.columns[i].occupants[oi].dry_steps = 0;
                }
                // S19: death is the water store emptying (store pass), not a dry count.
                self.columns[i].occupants[oi].water_taken = taken;
                cell_taken += taken;
            }
            if cell_taken > self.v_rest {
                busy.insert(i);
            }
            self.extract_lost += cell_taken;
        }
    }

    /// Sparse lake snap over candidate seed ids (plus any wet cells among them).
    fn lake_snap_ids(&mut self, seed_ids: &[usize]) {
        if seed_ids.is_empty() {
            return;
        }
        // Candidates: seed cells with pond above the rest floor.
        let mut cand_ids: Vec<usize> = Vec::new();
        let mut is_cand = vec![false; self.columns.len()];
        for &i in seed_ids {
            if self.columns[i].surface_water_m > self.v_rest && !is_cand[i] {
                is_cand[i] = true;
                cand_ids.push(i);
            }
        }
        if cand_ids.is_empty() {
            return;
        }
        // Grow to full connected wet components that touch the seeds (global physics).
        // For scoped catch-up the seed set is the region; components stay inside if
        // exterior cells are dry. Scan neighbors of candidates iteratively.
        let mut stack = cand_ids.clone();
        while let Some(i) = stack.pop() {
            let x = i % self.width;
            let y = i / self.width;
            let h_i = self.columns[i].head();
            for &(dx, dy) in &NEIGHBOR_OFFSETS {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                    continue;
                }
                let j = ny as usize * self.width + nx as usize;
                if is_cand[j] {
                    continue;
                }
                if self.columns[j].surface_water_m <= self.v_rest {
                    continue;
                }
                if (h_i - self.columns[j].head()).abs() <= H_REST {
                    is_cand[j] = true;
                    cand_ids.push(j);
                    stack.push(j);
                }
            }
        }

        let m = cand_ids.len();
        let mut parent: Vec<usize> = (0..m).collect();
        let mut rank: Vec<u8> = vec![0; m];
        let mut index_of = vec![usize::MAX; self.columns.len()];
        for (k, &i) in cand_ids.iter().enumerate() {
            index_of[i] = k;
        }
        fn find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        fn unite(parent: &mut [usize], rank: &mut [u8], a: usize, b: usize) {
            let mut ra = find(parent, a);
            let mut rb = find(parent, b);
            if ra == rb {
                return;
            }
            if rank[ra] < rank[rb] {
                std::mem::swap(&mut ra, &mut rb);
            }
            parent[rb] = ra;
            if rank[ra] == rank[rb] {
                rank[ra] = rank[ra].saturating_add(1);
            }
        }

        for &i in &cand_ids {
            let x = i % self.width;
            let y = i / self.width;
            let ki = index_of[i];
            let h_i = self.columns[i].head();
            for &(dx, dy) in &[(1i32, 0i32), (0i32, 1i32)] {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                    continue;
                }
                let j = ny as usize * self.width + nx as usize;
                let kj = index_of[j];
                if kj == usize::MAX {
                    continue;
                }
                if (h_i - self.columns[j].head()).abs() <= H_REST {
                    unite(&mut parent, &mut rank, ki, kj);
                }
            }
        }

        let mut comps: Vec<Vec<usize>> = vec![Vec::new(); m];
        for (k, &i) in cand_ids.iter().enumerate() {
            let r = find(&mut parent, k);
            comps[r].push(i);
        }

        for members in comps.into_iter() {
            let n_c = members.len();
            if n_c == 0 {
                continue;
            }
            if !members.iter().all(|&i| self.column_soil_full(i)) {
                continue;
            }
            let elevations_tmp: Vec<f64> =
                members.iter().map(|&i| self.columns[i].elevation_m).collect();
            // singleton check needs neighbor elevations — use full column elev
            let eligible = if n_c >= 2 {
                true
            } else {
                self.singleton_snap_eligible_live(members[0])
            };
            if !eligible {
                continue;
            }
            let _ = elevations_tmp;
            let sum_h: f64 = members.iter().map(|&i| self.columns[i].surface_water_m).sum();
            let sum_z: f64 = members.iter().map(|&i| self.columns[i].elevation_m).sum();
            let h_star = (sum_h + sum_z) / n_c as f64;

            let mut assigned: Vec<(usize, f64)> = Vec::with_capacity(n_c);
            let mut sum_new = 0.0;
            for &i in &members {
                let h_i = (h_star - self.columns[i].elevation_m).max(0.0);
                assigned.push((i, h_i));
                sum_new += h_i;
            }
            if sum_new > 0.0 && (sum_new - sum_h).abs() > 0.0 {
                let scale = sum_h / sum_new;
                for (_, h) in assigned.iter_mut() {
                    *h *= scale;
                }
                let s2: f64 = assigned.iter().map(|(_, h)| *h).sum();
                let residual = sum_h - s2;
                if residual.abs() > 0.0 {
                    if let Some((_, h)) = assigned.first_mut() {
                        *h = (*h + residual).max(0.0);
                    }
                }
            } else if sum_new == 0.0 && sum_h > 0.0 {
                continue;
            }
            for (i, h) in assigned {
                self.columns[i].surface_water_m = h;
            }
        }
    }

    fn singleton_snap_eligible_live(&self, i: usize) -> bool {
        let mobile = self.columns[i].mobile_water_m();
        if mobile <= self.v_rest {
            return true;
        }
        let z_i = self.columns[i].elevation_m;
        let x = i % self.width;
        let y = i / self.width;
        for &(dx, dy) in &NEIGHBOR_OFFSETS {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                continue;
            }
            let j = ny as usize * self.width + nx as usize;
            if self.columns[j].elevation_m < z_i {
                return false;
            }
        }
        true
    }

    fn infiltrate_all(&mut self) {
        let (dt, vr) = (self.tick_dt, self.v_rest);
        for col in &mut self.columns {
            let _ = col.infiltrate_step(dt, vr);
        }
    }

    fn infiltrate_active(&mut self, active: &[bool], busy: &mut [bool]) {
        let (dt, vr) = (self.tick_dt, self.v_rest);
        for (i, col) in self.columns.iter_mut().enumerate() {
            if !active[i] {
                continue;
            }
            let moved = col.infiltrate_step(dt, vr);
            if moved > self.v_rest {
                busy[i] = true;
            }
        }
    }

    /// Sparse pond pass over active donor ids. S10.
    fn pond_pass_ids(
        &mut self,
        active_ids: &[usize],
        busy: &mut HashSet<usize>,
        flux_seen: &mut HashSet<usize>,
        flux_ids: &mut Vec<usize>,
        receiver_bound: Option<&HashSet<usize>>,
    ) {
        if active_ids.is_empty() {
            return;
        }

        // Edges after donor scale: (from, to, volume).
        let mut edges: Vec<(usize, usize, f64)> = Vec::new();

        for &i in active_ids {
            let x = i % self.width;
            let y = i / self.width;
            let h_i = self.columns[i].surface_water_m;
            if h_i <= 0.0 {
                continue;
            }
            let h_head = self.columns[i].head();

            let mut lower: Vec<(usize, f64)> = Vec::new();
            for &(dx, dy) in &NEIGHBOR_OFFSETS {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                    continue;
                }
                let j = ny as usize * self.width + nx as usize;
                if let Some(bound) = receiver_bound {
                    if !bound.contains(&j) {
                        continue;
                    }
                }
                let h_nbr = self.columns[j].head();
                if h_nbr < h_head {
                    let d_h = h_head - h_nbr;
                    if d_h > H_REST {
                        lower.push((j, d_h));
                    }
                }
            }
            if lower.is_empty() {
                continue;
            }

            let sum_delta: f64 = lower.iter().map(|&(_, d)| d).sum();
            if sum_delta <= 0.0 {
                continue;
            }

            let mut sends: Vec<(usize, f64)> = Vec::with_capacity(lower.len());
            let mut sum_v = 0.0;
            for &(j, d_h) in &lower {
                let w = d_h / sum_delta;
                let v_j = (h_i * w).min(0.5 * d_h).min(R_MAX * self.tick_dt);
                if v_j > 0.0 {
                    sends.push((j, v_j));
                    sum_v += v_j;
                }
            }
            if sum_v <= 0.0 {
                continue;
            }

            let scale = if sum_v > h_i { h_i / sum_v } else { 1.0 };
            for &(j, v_j) in &sends {
                let v = v_j * scale;
                if v > 0.0 {
                    edges.push((i, j, v));
                }
            }
        }

        // Snapshot heads for receiver-cap (pre-apply).
        // Receiver cap: sparse HashMap instead of Vec<Vec> sized to n. S10.
        let mut incoming: HashMap<usize, Vec<usize>> = HashMap::new();
        for (eidx, &(_i, j, _v)) in edges.iter().enumerate() {
            incoming.entry(j).or_default().push(eidx);
        }
        for (&j, idxs) in incoming.iter() {
            if idxs.is_empty() {
                continue;
            }
            let in_sum: f64 = idxs.iter().map(|&e| edges[e].2).sum();
            if in_sum <= 0.0 {
                continue;
            }
            let min_donor_h = idxs
                .iter()
                .map(|&e| self.columns[edges[e].0].head())
                .fold(f64::INFINITY, f64::min);
            let room = (min_donor_h - self.columns[j].head()).max(0.0);
            if in_sum > room {
                let scale = room / in_sum;
                for &e in idxs {
                    edges[e].2 *= scale;
                }
            }
        }

        let mut delta: HashMap<usize, f64> = HashMap::new();
        for (i, j, v) in edges {
            if v <= self.v_rest {
                continue;
            }
            *delta.entry(i).or_insert(0.0) -= v;
            *delta.entry(j).or_insert(0.0) += v;
            busy.insert(i);
            busy.insert(j);
            if flux_seen.insert(j) {
                flux_ids.push(j);
            }
        }

        for (i, d) in delta {
            if d == 0.0 {
                continue;
            }
            let col = &mut self.columns[i];
            col.surface_water_m += d;
            if col.surface_water_m < 0.0 && col.surface_water_m.abs() <= MASS_EPSILON {
                col.surface_water_m = 0.0;
            }
        }
    }

    /// Sparse lateral drain over active donor ids. S10.
    fn lateral_drain_pass_ids(
        &mut self,
        percolated: &HashMap<usize, f64>,
        active_ids: &[usize],
        busy: &mut HashSet<usize>,
        flux_seen: &mut HashSet<usize>,
        flux_ids: &mut Vec<usize>,
        receiver_bound: Option<&HashSet<usize>>,
    ) {
        if active_ids.is_empty() {
            return;
        }

        let mut transfers: Vec<(usize, usize, f64)> = Vec::new();

        for &i in active_ids {
            let x = i % self.width;
            let y = i / self.width;
            let m_i = self.columns[i].mobile_water_m();
            if m_i <= self.v_rest {
                continue;
            }
            let d_i = self.columns[i].d_max() * self.tick_dt;
            let d_rem = (d_i - percolated.get(&i).copied().unwrap_or(0.0)).max(0.0);
            if d_i <= 0.0 || d_rem <= 0.0 {
                continue;
            }
            let z_i = self.columns[i].elevation_m;

            let mut lower: Vec<(usize, f64)> = Vec::new();
            let mut equal_poorer: Vec<(usize, f64)> = Vec::new();

            for &(dx, dy) in &NEIGHBOR_OFFSETS {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                    continue;
                }
                let j = ny as usize * self.width + nx as usize;
                if let Some(bound) = receiver_bound {
                    if !bound.contains(&j) {
                        continue;
                    }
                }
                let z_nbr = self.columns[j].elevation_m;
                if z_nbr < z_i {
                    lower.push((j, z_nbr));
                } else if z_nbr == z_i {
                    let m_nbr = self.columns[j].mobile_water_m();
                    if m_nbr < m_i {
                        equal_poorer.push((j, m_nbr));
                    }
                }
            }

            if !lower.is_empty() {
                let z_star = lower.iter().map(|&(_, z)| z).fold(f64::INFINITY, f64::min);
                let targets: Vec<usize> = lower
                    .into_iter()
                    .filter(|&(_, z)| z == z_star)
                    .map(|(j, _)| j)
                    .collect();
                let n_t = targets.len();
                if n_t == 0 {
                    continue;
                }
                let mut planned: Vec<(usize, f64)> = Vec::new();
                let mut total = 0.0;
                let equal_share = m_i / n_t as f64;
                for j in targets {
                    let contact = d_rem.min(self.columns[j].d_max() * self.tick_dt);
                    let v_j = equal_share.min(contact);
                    if v_j > self.v_rest {
                        planned.push((j, v_j));
                        total += v_j;
                    }
                }
                if total <= 0.0 {
                    continue;
                }
                let cap = m_i.min(d_rem);
                let scale = if total > cap { cap / total } else { 1.0 };
                for (j, v_j) in planned {
                    let v = v_j * scale;
                    if v > self.v_rest {
                        transfers.push((i, j, v));
                    }
                }
            } else if !equal_poorer.is_empty() {
                let mut planned: Vec<(usize, f64)> = Vec::new();
                let mut total = 0.0;
                for (j, m_nbr) in equal_poorer {
                    let contact = d_rem.min(self.columns[j].d_max() * self.tick_dt);
                    let v_j = contact.min(0.5 * (m_i - m_nbr));
                    if v_j > self.v_rest {
                        planned.push((j, v_j));
                        total += v_j;
                    }
                }
                if total <= 0.0 {
                    continue;
                }
                let cap = m_i.min(d_rem);
                let scale = if total > cap { cap / total } else { 1.0 };
                for (j, v_j) in planned {
                    let v = v_j * scale;
                    if v > self.v_rest {
                        transfers.push((i, j, v));
                    }
                }
            }
        }

        // Cap by unused pore room (snapshot at receivers).
        let mut incoming: HashMap<usize, f64> = HashMap::new();
        for &(_from, to, amount) in &transfers {
            if amount > self.v_rest {
                *incoming.entry(to).or_insert(0.0) += amount;
            }
        }
        let mut recv_scale: HashMap<usize, f64> = HashMap::new();
        for (&j, &inc) in incoming.iter() {
            if inc <= 0.0 {
                continue;
            }
            let room = self.columns[j].remaining_pore_capacity_m().max(0.0);
            if room <= 0.0 {
                recv_scale.insert(j, 0.0);
            } else if inc > room {
                recv_scale.insert(j, room / inc);
            }
        }

        let mut remove_amt: HashMap<usize, f64> = HashMap::new();
        let mut soil_add: HashMap<usize, f64> = HashMap::new();

        for (from, to, amount) in transfers {
            let scale = recv_scale.get(&to).copied().unwrap_or(1.0);
            let v = amount * scale;
            if v <= self.v_rest {
                continue;
            }
            *remove_amt.entry(from).or_insert(0.0) += v;
            *soil_add.entry(to).or_insert(0.0) += v;
            busy.insert(from);
            busy.insert(to);
            if flux_seen.insert(to) {
                flux_ids.push(to);
            }
        }

        for (i, amt) in remove_amt {
            if amt > self.v_rest {
                self.columns[i].remove_mobile_water(amt);
            }
        }
        for (i, amt) in soil_add {
            if amt > self.v_rest {
                let _ = self.columns[i].fill_soil_only(amt);
            }
        }
    }

    /// Simultaneous pond pass (S03.3 + S03.3.1 receiver cap + S04 floors):
    /// Snapshot H and h. Drop edges with ΔH ≤ H_REST before weights.
    /// Candidate V_ij = min(h_i w_ij, 0.5 ΔH_ij, R_MAX); donor-scale if ΣV > h_i.
    /// Then receiver cap: for each j, room = max(0, min(donor H) − H_j); if In > room scale by room/In.
    /// After all scales, drop V ≤ V_REST. Only active cells donate; receivers may be sleeping.
    /// Apply after both caps. Equal H ⇒ no flux. Closed boundary.
    fn pond_pass(
        &mut self,
        active: &[bool],
        busy: &mut [bool],
        flux_recv: &mut [bool],
        receiver_bound: Option<&[bool]>,
    ) {
        let n = self.columns.len();
        if n == 0 {
            return;
        }

        let heads: Vec<f64> = self.columns.iter().map(Column::head).collect();
        let depths: Vec<f64> = self
            .columns
            .iter()
            .map(|c| c.surface_water_m)
            .collect();

        // Edges after donor scale: (from, to, volume).
        let mut edges: Vec<(usize, usize, f64)> = Vec::new();

        for y in 0..self.height {
            for x in 0..self.width {
                let i = y * self.width + x;
                if !active[i] {
                    continue;
                }
                let h_i = depths[i];
                if h_i <= 0.0 {
                    continue;
                }
                let h_head = heads[i];

                // Every 4-neighbor with ΔH > H_REST (strictly lower H by more than floor).
                let mut lower: Vec<(usize, f64)> = Vec::new();
                for &(dx, dy) in &NEIGHBOR_OFFSETS {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                        continue;
                    }
                    let j = ny as usize * self.width + nx as usize;
                    if let Some(bound) = receiver_bound {
                        if !bound[j] {
                            continue;
                        }
                    }
                    let h_nbr = heads[j];
                    if h_nbr < h_head {
                        let d_h = h_head - h_nbr;
                        if d_h > H_REST {
                            lower.push((j, d_h));
                        }
                    }
                }
                if lower.is_empty() {
                    continue;
                }

                let sum_delta: f64 = lower.iter().map(|&(_, d)| d).sum();
                if sum_delta <= 0.0 {
                    continue;
                }

                // Desired send: V_j = min(h_i * w_j, 0.5 * Δ_j, R_MAX)
                let mut sends: Vec<(usize, f64)> = Vec::with_capacity(lower.len());
                let mut sum_v = 0.0;
                for &(j, d_h) in &lower {
                    let w = d_h / sum_delta;
                    let v_j = (h_i * w).min(0.5 * d_h).min(R_MAX * self.tick_dt);
                    if v_j > 0.0 {
                        sends.push((j, v_j));
                        sum_v += v_j;
                    }
                }
                if sum_v <= 0.0 {
                    continue;
                }

                // Donor scale: if Σ V_j > h_i, scale all V_j by h_i / Σ V_j.
                let scale = if sum_v > h_i { h_i / sum_v } else { 1.0 };
                for &(j, v_j) in &sends {
                    let v = v_j * scale;
                    if v > 0.0 {
                        edges.push((i, j, v));
                    }
                }
            }
        }

        // S03.3.1 receiver cap: H_j after ≤ every donor snapshot H that sent to j.
        let mut incoming: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (eidx, &(_i, j, _v)) in edges.iter().enumerate() {
            incoming[j].push(eidx);
        }
        for j in 0..n {
            let idxs = &incoming[j];
            if idxs.is_empty() {
                continue;
            }
            let in_sum: f64 = idxs.iter().map(|&e| edges[e].2).sum();
            if in_sum <= 0.0 {
                continue;
            }
            let min_donor_h = idxs
                .iter()
                .map(|&e| heads[edges[e].0])
                .fold(f64::INFINITY, f64::min);
            let room = (min_donor_h - heads[j]).max(0.0);
            if in_sum > room {
                let scale = room / in_sum;
                for &e in idxs {
                    edges[e].2 *= scale;
                }
            }
        }

        // S04: after all scales, drop V ≤ V_REST (treat as 0).
        let mut delta = vec![0.0f64; n];
        for (i, j, v) in edges {
            if v <= self.v_rest {
                continue;
            }
            delta[i] -= v;
            delta[j] += v;
            busy[i] = true;
            busy[j] = true;
            flux_recv[j] = true;
        }

        for (col, d) in self.columns.iter_mut().zip(delta.iter()) {
            if *d == 0.0 {
                continue;
            }
            col.surface_water_m += *d;
            // Numerical guard: never go negative from fp noise.
            if col.surface_water_m < 0.0 && col.surface_water_m.abs() <= MASS_EPSILON {
                col.surface_water_m = 0.0;
            }
        }
    }

    /// S04: percolate only active columns; mark busy if moved > V_REST.
    fn percolate_active(&mut self, active: &[bool], busy: &mut [bool]) -> Vec<f64> {
        let n = self.columns.len();
        let mut out = vec![0.0f64; n];
        for i in 0..n {
            if !active[i] {
                continue;
            }
            let moved = self.columns[i].percolate_step(self.tick_dt, self.v_rest);
            out[i] = moved;
            if moved > self.v_rest {
                busy[i] = true;
            }
        }
        out
    }

    /// Lateral / downhill drain on leftover mobile m after percolate (S03.2 + S04.1).
    /// Snapshot z, leftover m, D_max, unused pore room; then apply.
    /// Candidates: lower-z OR (equal-z && m_nbr < m_i); never z_nbr > z_i.
    /// Contact flux ≤ min(D_i, D_j); column outflow also ≤ remaining D_max after percolate.
    /// S04.1: V ≤ unused pore room on receiver; unused=0 ⇒ V=0; no soil→pond convert.
    /// If any lower-z: targets at min_z; equal split of leftover m, each ≤ contact.
    /// Else flat: half-diff of leftover m, ≤ contact; total ≤ leftover m and remaining D.
    /// Receiver: soil top-down only. Capillary does not move.
    fn lateral_drain_pass(
        &mut self,
        percolated: &[f64],
        active: &[bool],
        busy: &mut [bool],
        flux_recv: &mut [bool],
        receiver_bound: Option<&[bool]>,
    ) {
        let n = self.columns.len();
        if n == 0 {
            return;
        }

        let elevations: Vec<f64> = self.columns.iter().map(|c| c.elevation_m).collect();
        let mobiles: Vec<f64> = self.columns.iter().map(Column::mobile_water_m).collect();
        let dt = self.tick_dt;
        let d_maxes: Vec<f64> = self.columns.iter().map(|c| c.d_max() * dt).collect();
        // Remaining drain budget after profile percolation (shared column D_max).
        let rem_d: Vec<f64> = (0..n)
            .map(|i| (d_maxes[i] - percolated.get(i).copied().unwrap_or(0.0)).max(0.0))
            .collect();

        // Planned: (from, to, amount) — always delivered to soil first.
        let mut transfers: Vec<(usize, usize, f64)> = Vec::new();

        for y in 0..self.height {
            for x in 0..self.width {
                let i = y * self.width + x;
                if !active[i] {
                    continue;
                }
                let m_i = mobiles[i];
                if m_i <= self.v_rest {
                    continue;
                }
                let d_i = d_maxes[i];
                let d_rem = rem_d[i];
                if d_i <= 0.0 || d_rem <= 0.0 {
                    continue;
                }
                let z_i = elevations[i];

                let mut lower: Vec<(usize, f64)> = Vec::new();
                let mut equal_poorer: Vec<(usize, f64)> = Vec::new();

                for &(dx, dy) in &NEIGHBOR_OFFSETS {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                        continue;
                    }
                    let j = ny as usize * self.width + nx as usize;
                    if let Some(bound) = receiver_bound {
                        if !bound[j] {
                            continue;
                        }
                    }
                    let z_nbr = elevations[j];
                    if z_nbr < z_i {
                        lower.push((j, z_nbr));
                    } else if z_nbr == z_i && mobiles[j] < m_i {
                        equal_poorer.push((j, mobiles[j]));
                    }
                    // z_nbr > z_i: never send
                }

                if !lower.is_empty() {
                    let z_star = lower.iter().map(|&(_, z)| z).fold(f64::INFINITY, f64::min);
                    let targets: Vec<usize> = lower
                        .into_iter()
                        .filter(|&(_, z)| z == z_star)
                        .map(|(j, _)| j)
                        .collect();
                    let n_t = targets.len();
                    if n_t == 0 {
                        continue;
                    }
                    let mut planned: Vec<(usize, f64)> = Vec::new();
                    let mut total = 0.0;
                    let equal_share = m_i / n_t as f64;
                    for j in targets {
                        // Contact: min(donor remaining D, neighbor D_max).
                        let contact = d_rem.min(d_maxes[j]);
                        let v_j = equal_share.min(contact);
                        if v_j > self.v_rest {
                            planned.push((j, v_j));
                            total += v_j;
                        }
                    }
                    if total <= 0.0 {
                        continue;
                    }
                    let cap = m_i.min(d_rem);
                    let scale = if total > cap { cap / total } else { 1.0 };
                    for (j, v_j) in planned {
                        let v = v_j * scale;
                        if v > self.v_rest {
                            transfers.push((i, j, v));
                        }
                    }
                } else if !equal_poorer.is_empty() {
                    let mut planned: Vec<(usize, f64)> = Vec::new();
                    let mut total = 0.0;
                    for (j, m_nbr) in equal_poorer {
                        let contact = d_rem.min(d_maxes[j]);
                        let v_j = contact.min(0.5 * (m_i - m_nbr));
                        if v_j > self.v_rest {
                            planned.push((j, v_j));
                            total += v_j;
                        }
                    }
                    if total <= 0.0 {
                        continue;
                    }
                    let cap = m_i.min(d_rem);
                    let scale = if total > cap { cap / total } else { 1.0 };
                    for (j, v_j) in planned {
                        let v = v_j * scale;
                        if v > self.v_rest {
                            transfers.push((i, j, v));
                        }
                    }
                }
            }
        }

        // S04.1: cap by unused pore room on receiving columns (snapshot).
        // If unused = 0, V = 0. Do NOT convert blocked volume into pond here.
        let pore_room: Vec<f64> = self
            .columns
            .iter()
            .map(Column::remaining_pore_capacity_m)
            .collect();
        let mut incoming: Vec<f64> = vec![0.0; n];
        for &(_from, to, amount) in &transfers {
            if amount > self.v_rest {
                incoming[to] += amount;
            }
        }
        let mut recv_scale: Vec<f64> = vec![1.0; n];
        for j in 0..n {
            if incoming[j] <= 0.0 {
                continue;
            }
            let room = pore_room[j].max(0.0);
            if room <= 0.0 {
                recv_scale[j] = 0.0;
            } else if incoming[j] > room {
                recv_scale[j] = room / incoming[j];
            }
        }

        let mut remove_amt = vec![0.0f64; n];
        let mut soil_add = vec![0.0f64; n];

        for (from, to, amount) in transfers {
            let v = amount * recv_scale[to];
            if v <= self.v_rest {
                continue;
            }
            remove_amt[from] += v;
            soil_add[to] += v;
            busy[from] = true;
            busy[to] = true;
            flux_recv[to] = true;
        }

        for i in 0..n {
            if remove_amt[i] > self.v_rest {
                self.columns[i].remove_mobile_water(remove_amt[i]);
            }
        }
        for i in 0..n {
            if soil_add[i] > self.v_rest {
                // Fill soil only; leftover must not become pond in the soil pass.
                let placed = self.columns[i].fill_soil_only(soil_add[i]);
                // If fp left a speck unplaced, it stays unapplied (donor already
                // matched the scaled V); mass error is sub-ε after clamp.
                let _ = placed;
            }
        }
    }

    /// S05/S07/S13.2 batched evaporation: one ET-step (E*1). Pond first if h>0, else top soil.
    /// C = min(C_MAX, 1-Π(1-α)) over living alphas; E_eff = E * (1 - C). Dead/wilted alpha = 0.
    /// Skip take ≤ V_REST. Wakes cells that lose > V_REST via `busy`.
    fn et_pass(&mut self, busy: &mut [bool], active: Option<&[bool]>) {
        let n = self.columns.len();
        for i in 0..n {
            if let Some(mask) = active {
                if !mask[i] {
                    continue;
                }
            }
            let (take, from_pond) = {
                let col = &self.columns[i];
                let c = overlap_cover_from_alphas(
                    col.occupants
                        .iter()
                        .map(|o| alpha_for_occupant(&self.catalog, o)),
                );
                let shade_factor = 1.0 - c;
                if col.surface_water_m > 0.0 {
                    let e_eff = E_OPEN * SINK_PER_DAY * self.et_scale * shade_factor * self.tick_dt;
                    (col.surface_water_m.min(e_eff), true)
                } else if let Some(top) = col.layers.first() {
                    let e_eff = E_SOIL * SINK_PER_DAY * self.et_scale * shade_factor * self.tick_dt;
                    ((top.theta * top.thickness_m).min(e_eff), false)
                } else {
                    (0.0, false)
                }
            };
            if take <= self.v_rest {
                continue;
            }
            busy[i] = true;
            let col = &mut self.columns[i];
            if from_pond {
                col.surface_water_m = (col.surface_water_m - take).max(0.0);
            } else if let Some(top) = col.layers.first_mut() {
                let mass = (top.theta * top.thickness_m - take).max(0.0);
                top.theta = if top.thickness_m > 0.0 {
                    mass / top.thickness_m
                } else {
                    0.0
                };
            }
            self.et_lost += take;
        }
    }

    /// S06 occupant extract after ET on the same sink cadence. Alive occupants in
    /// insert order: demand u = uptake_max; take min(u*root[k], θ_k*L) per layer
    /// (below θ_fc OK). No pond drink. Wilt after T_WILT consecutive dry steps.
    fn occupant_pass(&mut self, busy: &mut [bool], active: Option<&[bool]>) {
        let n = self.columns.len();
        for i in 0..n {
            if let Some(mask) = active {
                if !mask[i] {
                    continue;
                }
            }
            // Collect per-occupant totals then mutate layers / dry_steps.
            let occ_len = self.columns[i].occupants.len();
            if occ_len == 0 {
                continue;
            }
            let mut cell_taken = 0.0f64;
            for oi in 0..occ_len {
                if !self.columns[i].occupants[oi].alive {
                    continue;
                }
                let u = {
                    let o = &self.columns[i].occupants[oi];
                    // S19: per-day uptake plus refill of the water store deficit.
                    let base = o.uptake_max * SINK_PER_DAY * o.band_scale * self.tick_dt;
                    let deficit = o
                        .needs
                        .iter()
                        .find(|n| n.source == NutrientSource::SoilWater)
                        .map(|n| (n.capacity(o.height_frac) - n.store).max(0.0))
                        .unwrap_or(0.0);
                    // S19.1: root O2 closed (waterlogged, no dissolved access) → no soil uptake.
                    if !root_o2_open(&self.columns[i], o) {
                        0.0
                    } else {
                        base + deficit
                    }
                };
                let root = root_access(&self.columns[i], &self.columns[i].occupants[oi]);
                let mut taken = 0.0f64;
                for k in 0..N_LAYERS {
                    if k >= self.columns[i].layers.len() {
                        break;
                    }
                    let demand = u * root[k];
                    if demand <= 0.0 {
                        continue;
                    }
                    let layer = &mut self.columns[i].layers[k];
                    let avail = (layer.theta * layer.thickness_m).max(0.0);
                    let take = demand.min(avail);
                    if take <= 0.0 {
                        continue;
                    }
                    let mass = (avail - take).max(0.0);
                    layer.theta = if layer.thickness_m > 0.0 {
                        mass / layer.thickness_m
                    } else {
                        0.0
                    };
                    taken += take;
                }
                if taken == 0.0 {
                    self.columns[i].occupants[oi].dry_steps =
                        self.columns[i].occupants[oi].dry_steps.saturating_add(1);
                } else {
                    self.columns[i].occupants[oi].dry_steps = 0;
                }
                // S19: death is the water store emptying (store pass), not a dry count.
                self.columns[i].occupants[oi].water_taken = taken;
                cell_taken += taken;
            }
            if cell_taken > self.v_rest {
                busy[i] = true;
            }
            self.extract_lost += cell_taken;
        }
    }

    /// S04.1 lake snap: after infiltrate + pond + soil, find 4-connected pond
    /// components where every member has h > V_REST and every intra-edge has
    /// |ΔH| ≤ H_REST. Snap each eligible component to mean H* with Σh conserved;
    /// mark those cells at_rest. Does not create or destroy mass.
    fn lake_snap(&mut self) {
        let n = self.columns.len();
        if n == 0 {
            return;
        }
        // S10: sparse path — only touch wet cells (avoids O(n) UF on deserts).
        let wet: Vec<usize> = self
            .columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| if c.surface_water_m > self.v_rest { Some(i) } else { None })
            .collect();
        if wet.is_empty() {
            return;
        }
        // For modest wet sets use the sparse snap; fall through only if huge.
        if wet.len() * 8 < n || n <= 4096 {
            self.lake_snap_ids(&wet);
            return;
        }

        let heads: Vec<f64> = self.columns.iter().map(Column::head).collect();
        let depths: Vec<f64> = self
            .columns
            .iter()
            .map(|c| c.surface_water_m)
            .collect();
        let elevations: Vec<f64> = self.columns.iter().map(|c| c.elevation_m).collect();

        // Candidates: cells with pond above the rest floor.
        let mut cand = vec![false; n];
        for i in 0..n {
            if depths[i] > self.v_rest {
                cand[i] = true;
            }
        }

        // Union-Find over candidate 4-neighbors with |ΔH| ≤ H_REST.
        let mut parent: Vec<usize> = (0..n).collect();
        let mut rank: Vec<u8> = vec![0; n];
        fn find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        fn unite(parent: &mut [usize], rank: &mut [u8], a: usize, b: usize) {
            let mut ra = find(parent, a);
            let mut rb = find(parent, b);
            if ra == rb {
                return;
            }
            if rank[ra] < rank[rb] {
                std::mem::swap(&mut ra, &mut rb);
            }
            parent[rb] = ra;
            if rank[ra] == rank[rb] {
                rank[ra] = rank[ra].saturating_add(1);
            }
        }

        for y in 0..self.height {
            for x in 0..self.width {
                let i = y * self.width + x;
                if !cand[i] {
                    continue;
                }
                // Only unite along +E and +N to visit each undirected edge once.
                for &(dx, dy) in &[(1i32, 0i32), (0i32, 1i32)] {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0
                        || ny < 0
                        || nx as usize >= self.width
                        || ny as usize >= self.height
                    {
                        continue;
                    }
                    let j = ny as usize * self.width + nx as usize;
                    if !cand[j] {
                        continue;
                    }
                    if (heads[i] - heads[j]).abs() <= H_REST {
                        unite(&mut parent, &mut rank, i, j);
                    }
                }
            }
        }

        // Gather components.
        let mut comps: Vec<Vec<usize>> = vec![Vec::new(); n];
        for i in 0..n {
            if !cand[i] {
                continue;
            }
            let r = find(&mut parent, i);
            comps[r].push(i);
        }

        for members in comps.into_iter() {
            let n_c = members.len();
            if n_c == 0 {
                continue;
            }
            // Lake snap applies to free surface on full soil (sprint: when soil full).
            // Every member must have soil layers and no unused pore room.
            // Empty-soil pond-only grids keep S04 H_REST sleep without snap.
            if !members
                .iter()
                .all(|&i| self.column_soil_full(i))
            {
                continue;
            }
            let eligible = if n_c >= 2 {
                true
            } else {
                // N=1: also require no mobile that can leave to a lower-z cell.
                self.singleton_snap_eligible(members[0], &elevations)
            };
            if !eligible {
                continue;
            }

            let sum_h: f64 = members.iter().map(|&i| depths[i]).sum();
            let sum_z: f64 = members.iter().map(|&i| elevations[i]).sum();
            let h_star = (sum_h + sum_z) / n_c as f64;

            let mut assigned: Vec<(usize, f64)> = Vec::with_capacity(n_c);
            let mut sum_new = 0.0;
            for &i in &members {
                let h_i = (h_star - elevations[i]).max(0.0);
                assigned.push((i, h_i));
                sum_new += h_i;
            }

            // Tiny renormalize if fp noise broke Σh.
            if sum_new > 0.0 && (sum_new - sum_h).abs() > 0.0 {
                let scale = sum_h / sum_new;
                for (_, h) in assigned.iter_mut() {
                    *h *= scale;
                }
                let s2: f64 = assigned.iter().map(|(_, h)| *h).sum();
                let residual = sum_h - s2;
                if residual.abs() > 0.0 {
                    if let Some((_, h)) = assigned.first_mut() {
                        *h = (*h + residual).max(0.0);
                    }
                }
            } else if sum_new == 0.0 && sum_h > 0.0 {
                // Degenerate: all H* < z_i — should not happen for pond candidates;
                // leave depths unchanged rather than destroy mass.
                continue;
            }

            for (i, h) in assigned {
                self.columns[i].surface_water_m = h;
            }
        }
    }

    /// True when the column has soil layers and no unused pore room (at φ).
    fn column_soil_full(&self, i: usize) -> bool {
        let col = &self.columns[i];
        !col.layers.is_empty() && col.remaining_pore_capacity_m() <= MASS_EPSILON
    }

    /// N=1 lake-snap eligibility (soil-full already checked): no mobile that can
    /// leave to a lower-z 4-neighbor.
    fn singleton_snap_eligible(&self, i: usize, elevations: &[f64]) -> bool {
        let mobile = self.columns[i].mobile_water_m();
        if mobile <= self.v_rest {
            return true;
        }
        let z_i = elevations[i];
        let x = i % self.width;
        let y = i / self.width;
        for &(dx, dy) in &NEIGHBOR_OFFSETS {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < 0 || nx as usize >= self.width || ny as usize >= self.height {
                continue;
            }
            let j = ny as usize * self.width + nx as usize;
            if elevations[j] < z_i {
                return false;
            }
        }
        true
    }

}

#[cfg(test)]
mod unit_smoke {
    use super::*;

    #[test]
    fn mass_formula_matches_definition() {
        let col = Column::new(
            0.0,
            0.1,
            vec![
                SoilLayer::new(0.5, 0.2, Texture::Sand),
                SoilLayer::new(0.3, 0.1, Texture::Loam),
            ],
        );
        let expected = 0.1 + 0.2 * 0.5 + 0.1 * 0.3;
        assert!((col.water_mass() - expected).abs() < MASS_EPSILON);
    }

    #[test]
    fn head_is_elevation_plus_surface() {
        let col = Column::new(10.0, 0.25, vec![]);
        assert!((col.head() - 10.25).abs() < MASS_EPSILON);
    }

    #[test]
    fn texture_table_sand_defaults() {
        assert!((Texture::Sand.porosity() - 0.40).abs() < MASS_EPSILON);
        assert!((Texture::Sand.theta_fc() - 0.20).abs() < MASS_EPSILON);
        assert!((Texture::Sand.i_max() - 0.20).abs() < MASS_EPSILON);
        assert!((Texture::Sand.d_max() - 0.04).abs() < MASS_EPSILON);
    }
}
