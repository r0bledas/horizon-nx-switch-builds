//! Configuration, enums, color math, and thread-safe runtime snapshot state for `crystal_visuals`.
//!
//! Defaults keep the master toggle (`enabled`) and `fullbright_enabled` off in accordance with
//! Horizon's multiplayer utility policy (`MOD-POLICY.md`).

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// First-person hand and held-item shader modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandShaderMode {
    Off = 0,
    Glass = 1,
    Chams = 2,
    Invert = 3,
    Glint = 4,
}

impl HandShaderMode {
    pub fn from_choice(idx: u32) -> Self {
        match idx {
            1 => Self::Glass,
            2 => Self::Chams,
            3 => Self::Invert,
            4 => Self::Glint,
            _ => Self::Off,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Glass,
            Self::Glass => Self::Chams,
            Self::Chams => Self::Invert,
            Self::Invert => Self::Glint,
            Self::Glint => Self::Off,
        }
    }

    pub fn as_choice_index(self) -> u32 {
        self as u32
    }
}

/// Armor layer visual style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmorMode {
    Off = 0,
    Glass = 1,
    Tinted = 2,
    Chroma = 3,
    ForceGlint = 4,
    Hidden = 5,
}

impl ArmorMode {
    pub fn from_choice(idx: u32) -> Self {
        match idx {
            1 => Self::Glass,
            2 => Self::Tinted,
            3 => Self::Chroma,
            4 => Self::ForceGlint,
            5 => Self::Hidden,
            _ => Self::Off,
        }
    }
}

/// First-person fire overlay color preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FireColorMode {
    Vanilla = 0,
    SoulBlue = 1,
    Crimson = 2,
    Emerald = 3,
    Chroma = 4,
    Hidden = 5,
}

impl FireColorMode {
    pub fn from_choice(idx: u32) -> Self {
        match idx {
            1 => Self::SoulBlue,
            2 => Self::Crimson,
            3 => Self::Emerald,
            4 => Self::Chroma,
            5 => Self::Hidden,
            _ => Self::Vanilla,
        }
    }
}

/// Complete runtime configuration for Crystal Visuals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrystalConfig {
    // Master & Fullbright (MUST default to false per MOD-POLICY.md)
    pub enabled: bool,
    pub fullbright_enabled: bool,
    pub fullbright_tint_rgb: u32,

    // Hand Shader
    pub hand_shader: HandShaderMode,
    pub hand_glass_alpha: u8,
    pub hand_tint_rgb: u32,
    pub hand_chroma: bool,

    // Glass / Custom Armor
    pub armor_mode: ArmorMode,
    pub armor_glass_alpha: u8,
    pub armor_tint_rgb: u32,

    // ViewModel & Low Shield (I-No-oNe/View-Model MIT)
    pub viewmodel_enabled: bool,
    pub main_x: f32,
    pub main_y: f32,
    pub main_z: f32,
    pub main_scale: f32,
    pub main_pitch: f32,
    pub main_yaw: f32,
    pub main_roll: f32,
    pub off_x: f32,
    pub off_y: f32,
    pub off_z: f32,
    pub off_scale: f32,
    pub off_pitch: f32,
    pub off_yaw: f32,
    pub off_roll: f32,
    pub low_shield_enabled: bool,
    pub low_shield_y: f32,

    // Low Fire
    pub low_fire_enabled: bool,
    pub low_fire_y: f32,
    pub low_fire_alpha: f32,
    pub fire_color: FireColorMode,

    // Block Outline
    pub custom_outline_enabled: bool,
    pub outline_width: f32,
    pub outline_rgb: u32,
    pub outline_chroma: bool,
    pub outline_fill_alpha: u8,

    // 3D World Visuals
    pub jump_circles_enabled: bool,
    pub hit_particles_enabled: bool,
    pub visuals_rgb: u32,
    pub visuals_chroma: bool,

    // Shulker Peek (MisterPeModder/ShulkerBoxTooltip MIT)
    pub shulker_peek_enabled: bool,

    // HUDs (uku3lig/armor-hud MIT + Inv HUD + Combat Counters + Target HUD)
    pub inv_hud_enabled: bool,
    pub inv_hud_x: f32,
    pub inv_hud_y: f32,
    pub inv_hud_scale: f32,
    pub armor_hud_enabled: bool,
    pub combat_counter_enabled: bool,
    pub combat_counter_scale: f32,
    pub combat_counter_x: f32,
    pub combat_counter_y: f32,
    pub target_hud_enabled: bool,
    pub target_hud_scale: f32,
}

impl Default for CrystalConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            fullbright_enabled: false,
            fullbright_tint_rgb: 0xFF_FF_FF,

            hand_shader: HandShaderMode::Off,
            hand_glass_alpha: 135,
            hand_tint_rgb: 0x7A_C8_FF,
            hand_chroma: false,

            armor_mode: ArmorMode::Glass,
            armor_glass_alpha: 125,
            armor_tint_rgb: 0x8A_D4_FF,

            viewmodel_enabled: true,
            main_x: 0.0,
            main_y: 0.0,
            main_z: 0.0,
            main_scale: 1.0,
            main_pitch: 0.0,
            main_yaw: 0.0,
            main_roll: 0.0,
            off_x: 0.0,
            off_y: 0.0,
            off_z: 0.0,
            off_scale: 1.0,
            off_pitch: 0.0,
            off_yaw: 0.0,
            off_roll: 0.0,
            low_shield_enabled: true,
            low_shield_y: -0.35,

            low_fire_enabled: true,
            low_fire_y: -0.38,
            low_fire_alpha: 0.70,
            fire_color: FireColorMode::SoulBlue,

            custom_outline_enabled: true,
            outline_width: 2.5,
            outline_rgb: 0x55_DD_FF,
            outline_chroma: false,
            outline_fill_alpha: 42,

            jump_circles_enabled: true,
            hit_particles_enabled: true,
            visuals_rgb: 0x7A_B8_FF,
            visuals_chroma: true,

            shulker_peek_enabled: true,

            inv_hud_enabled: true,
            inv_hud_x: 10.0,
            inv_hud_y: 10.0,
            inv_hud_scale: 1.0,
            armor_hud_enabled: true,
            combat_counter_enabled: true,
            combat_counter_scale: 1.0,
            combat_counter_x: 50.0,
            combat_counter_y: 83.0,
            target_hud_enabled: false,
            target_hud_scale: 0.85,
        }
    }
}

/// Snapshot of a single inventory or armor item for HUD rendering.
#[derive(Clone, Debug, PartialEq)]
pub struct HudItemSnap {
    pub item_id: String,
    pub count: u32,
    pub damage: u32,
    pub max_damage: u32,
}

/// Snapshot of the local player's inventory, armor, and combat counts captured by the mixin.
#[derive(Clone, Debug, Default)]
pub struct InventorySnapshot {
    /// 27 main inventory slots (indices 9..36).
    pub main_slots: Vec<Option<HudItemSnap>>,
    /// 4 armor slots in display order: head, chest, legs, feet.
    pub armor: [Option<HudItemSnap>; 4],
    pub main_hand: Option<HudItemSnap>,
    pub off_hand: Option<HudItemSnap>,
    pub totems: u32,
    pub gapples: u32,
    pub arrows: u32,
    pub pearls: u32,
}

/// World-space expanding ring spawned on jump.
#[derive(Clone, Debug)]
pub struct JumpCircle {
    pub center: [f64; 3],
    pub spawned: Instant,
}

/// World-space spark particle spawned on entity hit.
#[derive(Clone, Debug)]
pub struct HitSpark {
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub spawned: Instant,
    pub rgb: u32,
}

/// Tracked combat/crosshair target for Target Ring & Target HUD.
#[derive(Clone, Debug)]
pub struct TargetSnap {
    pub name: String,
    pub pos: [f64; 3],
    pub height: f32,
    pub health: f32,
    pub max_health: f32,
    pub absorption: f32,
    pub distance: f32,
    pub updated: Instant,
}

/// Shared runtime state between `mod_api::Hooks` and `[[native.mixin]]` helpers.
pub struct CrystalRuntime {
    pub config: CrystalConfig,
    pub start_time: Instant,
    pub inv: InventorySnapshot,
    pub was_on_ground: bool,
    pub last_pos: Option<[f64; 3]>,
    pub jump_circles: Vec<JumpCircle>,
    pub hit_sparks: Vec<HitSpark>,
    pub target: Option<TargetSnap>,
    pub target_entity_id: Option<u32>,
    pub target_last_hurt_time: i32,
    pub custom_fire_requested: bool,
    pub last_fullbright_extra: Option<bool>,
    pub seed_rng: u64,
}

impl Default for CrystalRuntime {
    fn default() -> Self {
        Self {
            config: CrystalConfig::default(),
            start_time: Instant::now(),
            inv: InventorySnapshot {
                main_slots: vec![None; 27],
                armor: [None, None, None, None],
                main_hand: None,
                off_hand: None,
                totems: 0,
                gapples: 0,
                arrows: 0,
                pearls: 0,
            },
            was_on_ground: true,
            last_pos: None,
            jump_circles: Vec::new(),
            hit_sparks: Vec::new(),
            target: None,
            target_entity_id: None,
            target_last_hurt_time: 0,
            custom_fire_requested: false,
            last_fullbright_extra: None,
            seed_rng: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

impl CrystalRuntime {
    pub fn elapsed_secs(&self) -> f32 {
        self.start_time.elapsed().as_secs_f32()
    }

    pub fn next_rand_f64(&mut self) -> f64 {
        let mut x = self.seed_rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed_rng = x;
        ((x >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

static RUNTIME: OnceLock<Mutex<CrystalRuntime>> = OnceLock::new();

pub fn runtime() -> &'static Mutex<CrystalRuntime> {
    RUNTIME.get_or_init(|| Mutex::new(CrystalRuntime::default()))
}

/// Smooth rainbow RGB (`0xRRGGBB`) from HSV hue `[0..1]`.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = h.rem_euclid(1.0) * 6.0;
    let i = h.floor() as u32;
    let f = h - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    let rb = (r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let gb = (g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let bb = (b.clamp(0.0, 1.0) * 255.0).round() as u32;
    (rb << 16) | (gb << 8) | bb
}

/// Returns either a time-varying chroma RGB or the configured static RGB.
pub fn resolve_rgb(static_rgb: u32, chroma: bool, time_s: f32, speed: f32) -> u32 {
    if chroma {
        hsv_to_rgb(time_s * speed, 0.78, 1.0)
    } else {
        static_rgb & 0x00FF_FFFF
    }
}

/// Converts `0xRRGGBB` + `alpha` (0..=255) to packed ARGB (`0xAARRGGBB`).
#[inline]
pub const fn argb(alpha: u8, rgb: u32) -> u32 {
    ((alpha as u32) << 24) | (rgb & 0x00FF_FFFF)
}

/// Converts `0xRRGGBB` + `alpha` (0..=255) to packed ABGR (`0xAABBGGRR`) used by `Vertex::color`.
#[inline]
pub const fn abgr(alpha: u8, rgb: u32) -> u32 {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    ((alpha as u32) << 24) | (b << 16) | (g << 8) | r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_keep_master_and_fullbright_disabled() {
        let cfg = CrystalConfig::default();
        assert!(!cfg.enabled, "master toggle must default to false");
        assert!(!cfg.fullbright_enabled, "fullbright must default to false");
        assert_eq!(cfg.hand_shader, HandShaderMode::Off, "hand shader must default to off");
        assert!(!cfg.target_hud_enabled, "target HUD must default to false");
    }

    #[test]
    fn color_packing_matches_argb_and_abgr() {
        assert_eq!(argb(0x80, 0x11_22_33), 0x80_11_22_33);
        assert_eq!(abgr(0x80, 0x11_22_33), 0x80_33_22_11);
    }

    #[test]
    fn hand_shader_cycles_cleanly() {
        let mut m = HandShaderMode::Off;
        for expected in [
            HandShaderMode::Glass,
            HandShaderMode::Chams,
            HandShaderMode::Invert,
            HandShaderMode::Glint,
            HandShaderMode::Off,
        ] {
            m = m.next();
            assert_eq!(m, expected);
        }
    }
}
