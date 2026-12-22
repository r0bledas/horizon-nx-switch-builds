#![deny(unsafe_code)]
//! Crystal Visuals (`crystal_visuals`) — a clean-room PvP & visual enhancement mod for Horizon 26.3.
//!
//! Includes MIT-licensed ports of:
//! - View Model by I-No-oNe (`https://github.com/I-No-oNe/View-Model`)
//! - ShulkerBoxTooltip by MisterPeModder (`https://github.com/MisterPeModder/ShulkerBoxTooltip`)
//! - uku's Armor HUD by uku3lig (`https://github.com/uku3lig/armor-hud`)
//!
//! Visual concepts inspired by Soup Visual (formerly Soup API) by Padej_, implemented as
//! 100% original clean-room Rust code with zero copied source/assets and zero telemetry.

pub mod config;
pub mod hud;
pub mod visuals;

pub use visuals::HandVert;

use std::time::{Duration, Instant};

use config::{
    ArmorMode, FireColorMode, HandShaderMode, HitSpark, HudItemSnap, JumpCircle, CrystalConfig,
    TargetSnap, argb, resolve_rgb, runtime,
};
use mod_api::{
    BlockHighlightEvent, BlockPos, BlockRim, BlockScreenEffect, BlockScreenEffectDrawEvent,
    ClientHost, ClientTickPostEvent, ColoredLight, CrosshairTarget, EquipmentSlot,
    ExtractBlockScreenEffectEvent, Flow, Hand, Hooks, ItemStack, RegistrationContext, Registrar,
    RenderGuiPostEvent, RenderHandEvent, RenderLevelStage, RenderLevelStageEvent,
    RenderTooltipPreEvent, SettingChangedEvent, SettingSpec, VisualsEvent, WorldDepth, WorldLine,
};

const ARMOR_GLINT_OVERLAY: u32 = 36;

/// Native mixin entry point called from `src/mixins/hand_and_inv.rs`.
pub fn on_hand_geometry(verts: &mut [HandVert]) {
    let Ok(rt) = runtime().lock() else {
        return;
    };
    if !rt.config.enabled {
        return;
    }
    let time_s = rt.elapsed_secs();
    visuals::apply_hand_shader(
        verts,
        rt.config.hand_shader,
        rt.config.hand_glass_alpha,
        rt.config.hand_tint_rgb,
        rt.config.hand_chroma,
        time_s,
    );
}

/// Native mixin entry point called from `src/mixins/player_armor.rs` and `src/mixins/worn_armor.rs`.
/// Returns `false` if armor layers should be hidden.
pub fn on_armor_layers(layers: &mut Vec<([f32; 4], u32, u32, bool)>) -> bool {
    let Ok(rt) = runtime().lock() else {
        return true;
    };
    if !rt.config.enabled {
        return true;
    }
    if rt.config.armor_mode == ArmorMode::Hidden {
        return false;
    }
    let time_s = rt.elapsed_secs();
    visuals::apply_armor_layers(
        layers,
        rt.config.armor_mode,
        rt.config.armor_glass_alpha,
        rt.config.armor_tint_rgb,
        time_s,
        ARMOR_GLINT_OVERLAY,
    );
    true
}

/// Native mixin entry point called from `src/mixins/fullbright_tick.rs` (`bossbars::Game::publish_boss_bars`).
pub fn on_inventory_snapshot(slots: &[Option<(String, u32, u32)>; 36]) {
    let Ok(mut rt) = runtime().lock() else {
        return;
    };
    if !rt.config.enabled {
        return;
    }
    let mut main_slots = vec![None; 27];
    let mut totems = 0u32;
    let mut gapples = 0u32;
    let mut arrows = 0u32;
    let mut pearls = 0u32;

    for (idx, entry) in slots.iter().enumerate() {
        let Some((item_id, count, damage)) = entry else {
            continue;
        };
        match item_id.as_str() {
            "minecraft:totem_of_undying" => totems += *count,
            "minecraft:golden_apple" | "minecraft:enchanted_golden_apple" => {
                gapples += *count;
            }
            "minecraft:arrow" | "minecraft:spectral_arrow" | "minecraft:tipped_arrow" => {
                arrows += *count;
            }
            "minecraft:ender_pearl" => pearls += *count,
            _ => {}
        }
        if (9..36).contains(&idx) {
            main_slots[idx - 9] = Some(HudItemSnap {
                item_id: item_id.clone(),
                count: *count,
                damage: *damage,
                max_damage: 0,
            });
        }
    }

    if let Some(off) = &rt.inv.off_hand {
        match off.item_id.as_str() {
            "minecraft:totem_of_undying" => totems += off.count,
            "minecraft:golden_apple" | "minecraft:enchanted_golden_apple" => {
                gapples += off.count;
            }
            "minecraft:arrow" | "minecraft:spectral_arrow" | "minecraft:tipped_arrow" => {
                arrows += off.count;
            }
            "minecraft:ender_pearl" => pearls += off.count,
            _ => {}
        }
    }

    rt.inv.main_slots = main_slots;
    rt.inv.totems = totems;
    rt.inv.gapples = gapples;
    rt.inv.arrows = arrows;
    rt.inv.pearls = pearls;
}

/// Returns `Some(enabled)` when Crystal Visuals' fullbright state changes so the mixin can
/// sync Horizon's own `settings.extras.fullbright` toggle instead of overwriting `renderer.fullbright` every tick.
pub fn take_fullbright_extra_sync() -> Option<bool> {
    let Ok(mut rt) = runtime().lock() else {
        return None;
    };
    let want = rt.config.enabled && rt.config.fullbright_enabled;
    match rt.last_fullbright_extra {
        Some(prev) if prev == want => None,
        None if !want => {
            rt.last_fullbright_extra = Some(false);
            None
        }
        _ => {
            rt.last_fullbright_extra = Some(want);
            Some(want)
        }
    }
}

/// Returns the currently targeted entity's network id if Target HUD or Hit Particles are active.
pub fn active_target_entity_id() -> Option<u32> {
    let Ok(rt) = runtime().lock() else {
        return None;
    };
    if !rt.config.enabled || (!rt.config.target_hud_enabled && !rt.config.hit_particles_enabled) {
        return None;
    }
    rt.target_entity_id
}

/// Called from `src/mixins/fullbright_tick.rs` (`bossbars::Game::publish_boss_bars`) with the client mob's real health & hurt_time.
pub fn on_target_mob_state(entity_id: u32, health: f32, max_health: f32, hurt_time: i32) {
    let Ok(mut rt) = runtime().lock() else {
        return;
    };
    if !rt.config.enabled || rt.target_entity_id != Some(entity_id) {
        return;
    }
    let took_hit = hurt_time > rt.target_last_hurt_time
        || rt
            .target
            .as_ref()
            .is_some_and(|t| health < t.health - 0.05);
    rt.target_last_hurt_time = hurt_time;

    let hit_pos = rt.target.as_ref().map(|t| [t.pos[0], t.pos[1] + 0.9, t.pos[2]]);
    if health <= 0.0 {
        rt.target = None;
        rt.target_entity_id = None;
        rt.target_last_hurt_time = 0;
    } else if let Some(t) = &mut rt.target {
        t.health = health;
        t.max_health = max_health.max(1.0);
    }

    if took_hit && rt.config.hit_particles_enabled
        && let Some(pos) = hit_pos
    {
        let now = Instant::now();
        let spark_rgb = resolve_rgb(
            rt.config.visuals_rgb,
            rt.config.visuals_chroma,
            rt.elapsed_secs(),
            0.35,
        );
        for i in 0..10 {
            let ang = (i as f64) * std::f64::consts::TAU / 10.0;
            let spd = 0.11 + rt.next_rand_f64() * 0.09;
            let vy = 0.09 + rt.next_rand_f64() * 0.07;
            rt.hit_sparks.push(HitSpark {
                pos,
                vel: [ang.cos() * spd, vy, ang.sin() * spd],
                spawned: now,
                rgb: spark_rgb,
            });
        }
    }
}

fn snap_item(host: &dyn ClientHost, stack: &ItemStack) -> HudItemSnap {
    let item_id = stack.item().id(host);
    let max_damage = host.max_damage(stack.item()).unwrap_or(0);
    HudItemSnap {
        item_id,
        count: stack.count(),
        damage: stack.damage(),
        max_damage,
    }
}

fn sync_config_from_host(host: &dyn ClientHost, cfg: &mut CrystalConfig) {
    if let Some(v) = host.setting_bool("enabled") {
        cfg.enabled = v;
    }
    if let Some(v) = host.setting_bool("fullbright_enabled") {
        cfg.fullbright_enabled = v;
    }
    if let Some(v) = host.setting_choice("hand_shader") {
        cfg.hand_shader = HandShaderMode::from_choice(v);
    }
    if let Some(v) = host.setting_f64("hand_glass_alpha") {
        cfg.hand_glass_alpha = (v as i32).clamp(24, 245) as u8;
    }
    if let Some(v) = host.setting_bool("hand_chroma") {
        cfg.hand_chroma = v;
    }
    if let Some(v) = host.setting_choice("armor_mode") {
        cfg.armor_mode = ArmorMode::from_choice(v);
    }
    if let Some(v) = host.setting_f64("armor_glass_alpha") {
        cfg.armor_glass_alpha = (v as i32).clamp(24, 240) as u8;
    }
    if let Some(v) = host.setting_bool("viewmodel_enabled") {
        cfg.viewmodel_enabled = v;
    }
    if let Some(v) = host.setting_f64("main_x") {
        cfg.main_x = v as f32;
    }
    if let Some(v) = host.setting_f64("main_y") {
        cfg.main_y = v as f32;
    }
    if let Some(v) = host.setting_f64("main_z") {
        cfg.main_z = v as f32;
    }
    if let Some(v) = host.setting_f64("main_scale") {
        cfg.main_scale = v as f32;
    }
    if let Some(v) = host.setting_f64("main_pitch") {
        cfg.main_pitch = v as f32;
    }
    if let Some(v) = host.setting_f64("main_yaw") {
        cfg.main_yaw = v as f32;
    }
    if let Some(v) = host.setting_f64("main_roll") {
        cfg.main_roll = v as f32;
    }
    if let Some(v) = host.setting_f64("off_x") {
        cfg.off_x = v as f32;
    }
    if let Some(v) = host.setting_f64("off_y") {
        cfg.off_y = v as f32;
    }
    if let Some(v) = host.setting_f64("off_z") {
        cfg.off_z = v as f32;
    }
    if let Some(v) = host.setting_f64("off_scale") {
        cfg.off_scale = v as f32;
    }
    if let Some(v) = host.setting_f64("off_pitch") {
        cfg.off_pitch = v as f32;
    }
    if let Some(v) = host.setting_f64("off_yaw") {
        cfg.off_yaw = v as f32;
    }
    if let Some(v) = host.setting_f64("off_roll") {
        cfg.off_roll = v as f32;
    }
    if let Some(v) = host.setting_bool("low_shield_enabled") {
        cfg.low_shield_enabled = v;
    }
    if let Some(v) = host.setting_f64("low_shield_y") {
        cfg.low_shield_y = v as f32;
    }
    if let Some(v) = host.setting_bool("low_fire_enabled") {
        cfg.low_fire_enabled = v;
    }
    if let Some(v) = host.setting_f64("low_fire_y") {
        cfg.low_fire_y = v as f32;
    }
    if let Some(v) = host.setting_f64("low_fire_alpha") {
        cfg.low_fire_alpha = v as f32;
    }
    if let Some(v) = host.setting_choice("fire_color") {
        cfg.fire_color = FireColorMode::from_choice(v);
    }
    if let Some(v) = host.setting_bool("custom_outline_enabled") {
        cfg.custom_outline_enabled = v;
    }
    if let Some(v) = host.setting_f64("outline_width") {
        cfg.outline_width = v as f32;
    }
    if let Some(v) = host.setting_bool("outline_chroma") {
        cfg.outline_chroma = v;
    }
    if let Some(v) = host.setting_f64("outline_fill_alpha") {
        cfg.outline_fill_alpha = (v as i32).clamp(0, 180) as u8;
    }
    if let Some(v) = host.setting_bool("jump_circles_enabled") {
        cfg.jump_circles_enabled = v;
    }
    if let Some(v) = host.setting_bool("hit_particles_enabled") {
        cfg.hit_particles_enabled = v;
    }
    if let Some(v) = host.setting_bool("visuals_chroma") {
        cfg.visuals_chroma = v;
    }
    if let Some(v) = host.setting_bool("shulker_peek_enabled") {
        cfg.shulker_peek_enabled = v;
    }
    if let Some(v) = host.setting_bool("inv_hud_enabled") {
        cfg.inv_hud_enabled = v;
    }
    if let Some(v) = host.setting_f64("inv_hud_x") {
        cfg.inv_hud_x = v as f32;
    }
    if let Some(v) = host.setting_f64("inv_hud_y") {
        cfg.inv_hud_y = v as f32;
    }
    if let Some(v) = host.setting_f64("inv_hud_scale") {
        cfg.inv_hud_scale = v as f32;
    }
    if let Some(v) = host.setting_bool("armor_hud_enabled") {
        cfg.armor_hud_enabled = v;
    }
    if let Some(v) = host.setting_bool("combat_counter_enabled") {
        cfg.combat_counter_enabled = v;
    }
    if let Some(v) = host.setting_f64("combat_counter_scale") {
        cfg.combat_counter_scale = v as f32;
    }
    if let Some(v) = host.setting_f64("combat_counter_x") {
        cfg.combat_counter_x = v as f32;
    }
    if let Some(v) = host.setting_f64("combat_counter_y") {
        cfg.combat_counter_y = v as f32;
    }
    if let Some(v) = host.setting_bool("target_hud_enabled") {
        cfg.target_hud_enabled = v;
    }
    if let Some(v) = host.setting_f64("target_hud_scale") {
        cfg.target_hud_scale = v as f32;
    }
}

/// Main mod entry point.
#[derive(Default)]
pub struct CrystalVisualsMod;

#[mod_api::horizon_mod]
impl Hooks for CrystalVisualsMod {
    fn register(&self, registrar: &mut dyn Registrar, _cx: &RegistrationContext) {
        // Master & Fullbright (MUST default to false per MOD-POLICY.md)
        let _ = registrar.register_setting(
            SettingSpec::toggle("enabled", "crystal_visuals.setting.enabled", false)
                .tooltip("crystal_visuals.setting.enabled.tooltip"),
        );
        let _ = registrar.register_setting(
            SettingSpec::toggle(
                "fullbright_enabled",
                "crystal_visuals.setting.fullbright_enabled",
                false,
            )
            .tooltip("crystal_visuals.setting.fullbright_enabled.tooltip"),
        );

        // Hand Shaders
        let _ = registrar.register_setting(
            SettingSpec::choice(
                "hand_shader",
                "crystal_visuals.setting.hand_shader",
                [
                    "crystal_visuals.hand_shader.off",
                    "crystal_visuals.hand_shader.glass",
                    "crystal_visuals.hand_shader.chams",
                    "crystal_visuals.hand_shader.invert",
                    "crystal_visuals.hand_shader.glint",
                ],
                0,
            )
            .tooltip("crystal_visuals.setting.hand_shader.tooltip"),
        );
        let _ = registrar.register_setting(SettingSpec::range(
            "hand_glass_alpha",
            "crystal_visuals.setting.hand_glass_alpha",
            24.0,
            245.0,
            1.0,
            135.0,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "hand_chroma",
            "crystal_visuals.setting.hand_chroma",
            false,
        ));

        // Armor Style
        let _ = registrar.register_setting(
            SettingSpec::choice(
                "armor_mode",
                "crystal_visuals.setting.armor_mode",
                [
                    "crystal_visuals.armor_mode.off",
                    "crystal_visuals.armor_mode.glass",
                    "crystal_visuals.armor_mode.tinted",
                    "crystal_visuals.armor_mode.chroma",
                    "crystal_visuals.armor_mode.force_glint",
                    "crystal_visuals.armor_mode.hidden",
                ],
                1,
            )
            .tooltip("crystal_visuals.setting.armor_mode.tooltip"),
        );
        let _ = registrar.register_setting(SettingSpec::range(
            "armor_glass_alpha",
            "crystal_visuals.setting.armor_glass_alpha",
            24.0,
            240.0,
            1.0,
            125.0,
        ));

        // ViewModel & Low Shield
        let _ = registrar.register_setting(SettingSpec::toggle(
            "viewmodel_enabled",
            "crystal_visuals.setting.viewmodel_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "main_x",
            "crystal_visuals.setting.main_x",
            -1.0,
            1.0,
            0.02,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "main_y",
            "crystal_visuals.setting.main_y",
            -1.0,
            1.0,
            0.02,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "main_z",
            "crystal_visuals.setting.main_z",
            -1.0,
            1.0,
            0.02,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "main_scale",
            "crystal_visuals.setting.main_scale",
            0.3,
            2.0,
            0.02,
            1.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "main_pitch",
            "crystal_visuals.setting.main_pitch",
            -90.0,
            90.0,
            1.0,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "main_yaw",
            "crystal_visuals.setting.main_yaw",
            -90.0,
            90.0,
            1.0,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "main_roll",
            "crystal_visuals.setting.main_roll",
            -90.0,
            90.0,
            1.0,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "off_x",
            "crystal_visuals.setting.off_x",
            -1.0,
            1.0,
            0.02,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "off_y",
            "crystal_visuals.setting.off_y",
            -1.0,
            1.0,
            0.02,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "off_z",
            "crystal_visuals.setting.off_z",
            -1.0,
            1.0,
            0.02,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "off_scale",
            "crystal_visuals.setting.off_scale",
            0.3,
            2.0,
            0.02,
            1.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "off_pitch",
            "crystal_visuals.setting.off_pitch",
            -90.0,
            90.0,
            1.0,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "off_yaw",
            "crystal_visuals.setting.off_yaw",
            -90.0,
            90.0,
            1.0,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "off_roll",
            "crystal_visuals.setting.off_roll",
            -90.0,
            90.0,
            1.0,
            0.0,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "low_shield_enabled",
            "crystal_visuals.setting.low_shield_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "low_shield_y",
            "crystal_visuals.setting.low_shield_y",
            -0.8,
            0.0,
            0.02,
            -0.35,
        ));

        // Low Fire
        let _ = registrar.register_setting(SettingSpec::toggle(
            "low_fire_enabled",
            "crystal_visuals.setting.low_fire_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "low_fire_y",
            "crystal_visuals.setting.low_fire_y",
            -0.8,
            0.0,
            0.02,
            -0.38,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "low_fire_alpha",
            "crystal_visuals.setting.low_fire_alpha",
            0.1,
            1.0,
            0.05,
            0.70,
        ));
        let _ = registrar.register_setting(SettingSpec::choice(
            "fire_color",
            "crystal_visuals.setting.fire_color",
            [
                "crystal_visuals.fire_color.vanilla",
                "crystal_visuals.fire_color.soul_blue",
                "crystal_visuals.fire_color.crimson",
                "crystal_visuals.fire_color.emerald",
                "crystal_visuals.fire_color.chroma",
                "crystal_visuals.fire_color.hidden",
            ],
            1,
        ));

        // Block Outline
        let _ = registrar.register_setting(SettingSpec::toggle(
            "custom_outline_enabled",
            "crystal_visuals.setting.custom_outline_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "outline_width",
            "crystal_visuals.setting.outline_width",
            1.0,
            6.0,
            0.25,
            2.5,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "outline_chroma",
            "crystal_visuals.setting.outline_chroma",
            false,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "outline_fill_alpha",
            "crystal_visuals.setting.outline_fill_alpha",
            0.0,
            140.0,
            2.0,
            42.0,
        ));

        // 3D World Visuals
        let _ = registrar.register_setting(SettingSpec::toggle(
            "jump_circles_enabled",
            "crystal_visuals.setting.jump_circles_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "hit_particles_enabled",
            "crystal_visuals.setting.hit_particles_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "visuals_chroma",
            "crystal_visuals.setting.visuals_chroma",
            true,
        ));

        // Shulker Peek & HUDs
        let _ = registrar.register_setting(SettingSpec::toggle(
            "shulker_peek_enabled",
            "crystal_visuals.setting.shulker_peek_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "inv_hud_enabled",
            "crystal_visuals.setting.inv_hud_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "inv_hud_x",
            "crystal_visuals.setting.inv_hud_x",
            2.0,
            600.0,
            2.0,
            10.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "inv_hud_y",
            "crystal_visuals.setting.inv_hud_y",
            2.0,
            400.0,
            2.0,
            10.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "inv_hud_scale",
            "crystal_visuals.setting.inv_hud_scale",
            0.5,
            2.0,
            0.05,
            1.0,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "armor_hud_enabled",
            "crystal_visuals.setting.armor_hud_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "combat_counter_enabled",
            "crystal_visuals.setting.combat_counter_enabled",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "combat_counter_scale",
            "crystal_visuals.setting.combat_counter_scale",
            0.5,
            2.0,
            0.05,
            1.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "combat_counter_x",
            "crystal_visuals.setting.combat_counter_x",
            0.0,
            100.0,
            1.0,
            50.0,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "combat_counter_y",
            "crystal_visuals.setting.combat_counter_y",
            0.0,
            100.0,
            1.0,
            83.0,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            "target_hud_enabled",
            "crystal_visuals.setting.target_hud_enabled",
            false,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            "target_hud_scale",
            "crystal_visuals.setting.target_hud_scale",
            0.6,
            1.5,
            0.05,
            0.85,
        ));
    }

    fn setting_changed(&self, host: &mut dyn ClientHost, _event: &mut SettingChangedEvent<'_>) {
        if let Ok(mut rt) = runtime().lock() {
            sync_config_from_host(host, &mut rt.config);
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        let now = Instant::now();
        let Ok(mut rt) = runtime().lock() else {
            return;
        };
        sync_config_from_host(host, &mut rt.config);

        if !rt.config.enabled {
            return;
        }

        // Prune expired jump circles & hit sparks
        rt.jump_circles
            .retain(|c| now.duration_since(c.spawned) < Duration::from_millis(1200));
        rt.hit_sparks
            .retain(|s| now.duration_since(s.spawned) < Duration::from_millis(750));

        // Update local player state, jump circle spawn, inventory & armor snapshot
        if let Some(player) = host.local_player() {
            let entity = player.entity();

            if let Some(pos) = entity.position(host) {
                let on_ground = entity.on_ground(host).unwrap_or(true);
                let vel_y = entity.velocity(host).map_or(0.0, |v| v[1]);
                let jumped = rt.was_on_ground
                    && !on_ground
                    && (rt.last_pos.is_some_and(|p| pos[1] > p[1]) || vel_y > 0.08);
                if jumped && rt.config.jump_circles_enabled {
                    rt.jump_circles.push(JumpCircle {
                        center: [pos[0], pos[1] + 0.03, pos[2]],
                        spawned: now,
                    });
                }
                rt.was_on_ground = on_ground;
                rt.last_pos = Some(pos);
            }

            // Snapshot armor & held equipment (main inventory & counters come from inv_snapshot_hook)
            if let Some(living) = host.living(entity) {
                rt.inv.armor = [
                    living
                        .equipment(host, EquipmentSlot::Head)
                        .map(|s| snap_item(host, &s)),
                    living
                        .equipment(host, EquipmentSlot::Chest)
                        .map(|s| snap_item(host, &s)),
                    living
                        .equipment(host, EquipmentSlot::Legs)
                        .map(|s| snap_item(host, &s)),
                    living
                        .equipment(host, EquipmentSlot::Feet)
                        .map(|s| snap_item(host, &s)),
                ];
                rt.inv.main_hand = living
                    .equipment(host, EquipmentSlot::MainHand)
                    .map(|s| snap_item(host, &s));
                rt.inv.off_hand = living
                    .equipment(host, EquipmentSlot::OffHand)
                    .map(|s| snap_item(host, &s));
            }
        }

        // Track crosshair entity for Target HUD & Hit Particles
        if let Some(CrosshairTarget::Entity { entity, point }) = host.crosshair_target() {
            let eid = entity.id();
            let same_entity = rt.target_entity_id == Some(eid);
            rt.target_entity_id = Some(eid);
            if !same_entity {
                rt.target_last_hurt_time = 0;
            }
            let (health, max_health) = if let Some(living) = host.living(entity)
                && let Some(h) = living.health(host)
            {
                (h, living.max_health(host).unwrap_or(20.0).max(1.0))
            } else if same_entity && let Some(prev) = &rt.target {
                (prev.health, prev.max_health)
            } else {
                (20.0, 20.0)
            };
            let name = entity
                .name(host)
                .or_else(|| entity.kind(host).map(|k| k.id(host)))
                .unwrap_or_else(|| "Entity".to_string());
            let pos = entity.position(host).unwrap_or(point);
            let dist = rt.last_pos.map_or(0.0, |p| {
                let dx = pos[0] - p[0];
                let dy = pos[1] - p[1];
                let dz = pos[2] - p[2];
                (dx * dx + dy * dy + dz * dz).sqrt() as f32
            });

            rt.target = Some(TargetSnap {
                name,
                pos,
                height: 1.8,
                health,
                max_health,
                absorption: 0.0,
                distance: dist,
                updated: now,
            });
        } else if rt
            .target
            .as_ref()
            .is_some_and(|t| now.duration_since(t.updated) > Duration::from_millis(800))
        {
            rt.target = None;
            rt.target_entity_id = None;
            rt.target_last_hurt_time = 0;
        }
    }

    fn render_hand(&self, host: &dyn ClientHost, event: &mut RenderHandEvent<'_, '_>) -> Flow {
        let Ok(rt) = runtime().lock() else {
            return Flow::Continue;
        };
        if !rt.config.enabled {
            return Flow::Continue;
        }
        let cfg = rt.config;
        drop(rt);

        let is_shield = event
            .render
            .stack
            .is_some_and(|s| s.item().id(host) == "minecraft:shield");

        match event.render.hand {
            Hand::Main => {
                if cfg.viewmodel_enabled {
                    event.render.translation[0] += cfg.main_x;
                    event.render.translation[1] += cfg.main_y;
                    event.render.translation[2] += cfg.main_z;
                    event.render.rotation[0] += cfg.main_pitch;
                    event.render.rotation[1] += cfg.main_yaw;
                    event.render.rotation[2] += cfg.main_roll;
                    event.render.scale *= cfg.main_scale;
                }
            }
            Hand::Off => {
                if cfg.viewmodel_enabled {
                    event.render.translation[0] += cfg.off_x;
                    event.render.translation[1] += cfg.off_y;
                    event.render.translation[2] += cfg.off_z;
                    event.render.rotation[0] += cfg.off_pitch;
                    event.render.rotation[1] += cfg.off_yaw;
                    event.render.rotation[2] += cfg.off_roll;
                    event.render.scale *= cfg.off_scale;
                }
                if cfg.low_shield_enabled && is_shield {
                    event.render.translation[1] += cfg.low_shield_y;
                }
            }
        }
        Flow::Continue
    }

    fn extract_block_screen_effect(
        &self,
        _host: &dyn ClientHost,
        event: &mut ExtractBlockScreenEffectEvent,
    ) -> Flow {
        if event.effect != BlockScreenEffect::Fire {
            return Flow::Continue;
        }
        let Ok(rt) = runtime().lock() else {
            return Flow::Continue;
        };
        if !rt.config.enabled || !rt.config.low_fire_enabled {
            return Flow::Continue;
        }
        if rt.config.fire_color == FireColorMode::Hidden {
            return Flow::Cancel;
        }
        event.custom_draw = true;
        Flow::Continue
    }

    fn block_screen_effect_draw(
        &self,
        _host: &dyn ClientHost,
        event: &mut BlockScreenEffectDrawEvent<'_>,
    ) {
        if event.effect != BlockScreenEffect::Fire || event.hide_gui {
            return;
        }
        let Ok(rt) = runtime().lock() else {
            return;
        };
        if !rt.config.enabled || !rt.config.low_fire_enabled {
            return;
        }
        let cfg = rt.config;
        let time_s = rt.elapsed_secs();
        drop(rt);

        let Some(tint) = visuals::fire_overlay_argb(cfg.fire_color, cfg.low_fire_alpha, time_s)
        else {
            return;
        };
        let y0 = -0.5 + cfg.low_fire_y;
        let y1 = 0.5 + cfg.low_fire_y;
        let corners = [
            [-0.5, y0, -0.5],
            [0.5, y0, -0.5],
            [0.5, y1, -0.5],
            [-0.5, y1, -0.5],
        ];
        let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        event.draw.sprite("block/fire_1", corners, uv, tint);
    }

    fn block_highlight(&self, _host: &dyn ClientHost, event: &mut BlockHighlightEvent) -> Flow {
        let Ok(rt) = runtime().lock() else {
            return Flow::Continue;
        };
        if rt.config.enabled && rt.config.custom_outline_enabled {
            let _ = event;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn visuals(&self, host: &dyn ClientHost, event: &mut VisualsEvent<'_>) {
        let Ok(rt) = runtime().lock() else {
            return;
        };
        if !rt.config.enabled {
            return;
        }
        let cfg = rt.config;
        let time_s = rt.elapsed_secs();
        drop(rt);

        let allow_fullbright = host
            .client_session()
            .client_server()
            .is_some_and(|s| s.integrated_local);
        if cfg.fullbright_enabled
            && allow_fullbright
            && let Some(player) = host.local_player()
            && let Some(eye) = player.entity().eye_position(host)
        {
            event.lights.push(ColoredLight::new(
                eye,
                cfg.fullbright_tint_rgb,
                24.0,
                1.0,
            ));
        }

        if cfg.custom_outline_enabled
            && let Some(CrosshairTarget::Block { pos, .. }) = host.crosshair_target()
        {
            let rgb = resolve_rgb(cfg.outline_rgb, cfg.outline_chroma, time_s, 0.3);
            let col = argb(235, rgb);
            event
                .rims
                .push(BlockRim::new([pos.x, pos.y, pos.z], col, cfg.outline_width));
        }
    }

    fn render_level_stage(&self, host: &dyn ClientHost, event: &mut RenderLevelStageEvent<'_>) {
        if event.stage != RenderLevelStage::AfterTranslucentBlocks {
            return;
        }
        let Ok(rt) = runtime().lock() else {
            return;
        };
        if !rt.config.enabled {
            return;
        }
        let cfg = rt.config;
        let time_s = rt.elapsed_secs();
        let circles = rt.jump_circles.clone();
        let sparks = rt.hit_sparks.clone();
        drop(rt);

        let now = Instant::now();
        let vis_rgb = resolve_rgb(cfg.visuals_rgb, cfg.visuals_chroma, time_s, 0.25);

        let mut lines = Vec::new();
        let mut quads = Vec::new();

        // Jump Circles
        if cfg.jump_circles_enabled {
            for c in &circles {
                let age = now.duration_since(c.spawned).as_secs_f32();
                lines.extend(visuals::build_jump_circle_lines(
                    c.center, age, 1.2, vis_rgb,
                ));
            }
        }

        // Hit Sparks
        if cfg.hit_particles_enabled {
            for s in &sparks {
                let age = now.duration_since(s.spawned).as_secs_f64();
                let px = s.pos[0] + s.vel[0] * age * 14.0;
                let py = s.pos[1] + s.vel[1] * age * 14.0 - 0.5 * 0.45 * age * age;
                let pz = s.pos[2] + s.vel[2] * age * 14.0;
                let alpha = ((1.0 - age / 0.75) * 240.0).clamp(0.0, 240.0) as u8;
                let col = argb(alpha, s.rgb);
                let p0 = [px, py, pz];
                let p1 = [px, py + 0.08, pz];
                lines.push(WorldLine::new(p0, p1, col, 3.0, WorldDepth::Tested));
            }
        }

        // Block Fill translucent overlay
        if cfg.custom_outline_enabled
            && cfg.outline_fill_alpha > 0
            && let Some(CrosshairTarget::Block { pos, .. }) = host.crosshair_target()
        {
            let rgb = resolve_rgb(cfg.outline_rgb, cfg.outline_chroma, time_s, 0.3);
            let fill = argb(cfg.outline_fill_alpha, rgb);
            let bp: BlockPos = pos;
            quads.extend(visuals::build_block_fill_quads(
                [bp.x, bp.y, bp.z],
                &[],
                fill,
            ));
        }

        if !lines.is_empty() {
            let _ = event.draw.lines(&lines);
        }
        if !quads.is_empty() {
            let _ = event.draw.quads(&quads);
        }
    }

    fn render_tooltip_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut RenderTooltipPreEvent<'_>,
    ) -> Flow {
        let Ok(rt) = runtime().lock() else {
            return Flow::Continue;
        };
        if !rt.config.enabled || !rt.config.shulker_peek_enabled {
            return Flow::Continue;
        }
        drop(rt);

        if let Some(stack) = event.stack {
            hud::draw_shulker_peek_tooltip(
                host,
                event.draw,
                stack,
                event.screen_width,
                event.screen_height,
                event.place,
            );
        }
        Flow::Continue
    }

    fn render_gui_post(&self, host: &dyn ClientHost, event: &mut RenderGuiPostEvent<'_>) {
        let Ok(rt) = runtime().lock() else {
            return;
        };
        if !rt.config.enabled {
            return;
        }
        let cfg = rt.config;
        let inv = rt.inv.clone();
        let target = rt.target.clone();
        let time_s = rt.elapsed_secs();
        drop(rt);

        if cfg.inv_hud_enabled {
            hud::draw_inventory_hud(host, event.draw, &inv, &cfg, time_s);
        }
        if cfg.armor_hud_enabled || cfg.combat_counter_enabled {
            hud::draw_armor_and_counters_hud(host, event.draw, &inv, &cfg, time_s);
        }
        if cfg.target_hud_enabled {
            hud::draw_target_hud(event.draw, target.as_ref(), &cfg, time_s);
        }
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("crystal_visuals", Box::new(CrystalVisualsMod::default()))
}

