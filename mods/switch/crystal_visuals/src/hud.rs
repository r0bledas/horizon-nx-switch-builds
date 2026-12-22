//! HUD overlays and Shulker Peek tooltip renderer for `crystal_visuals`.
//!
//! Includes clean-room Rust ports of:
//! - ShulkerBoxTooltip by MisterPeModder (MIT License)
//! - uku's Armor HUD by uku3lig (MIT License)
//! - Soup-style Inventory HUD, Combat Counters, and Target HUD (clean-room implementation).

use crate::config::{HudItemSnap, InventorySnapshot, CrystalConfig, TargetSnap, argb, resolve_rgb};
use crate::visuals::shulker_box_tint_argb;
use mod_api::{ClientHost, DrawContext, Identifier, ItemStack, Tag, TooltipPlace};

/// Returns the durability fraction `[0.0..=1.0]` and color (`0xAARRGGBB`) for an item.
pub fn durability_color(damage: u32, max_damage: u32) -> (f32, u32) {
    if max_damage == 0 {
        return (1.0, 0xFF_55_FF_55);
    }
    let remaining = max_damage.saturating_sub(damage);
    let frac = (remaining as f32 / max_damage as f32).clamp(0.0, 1.0);
    let col = if frac > 0.50 {
        0xFF_55_FF_55 // green
    } else if frac > 0.25 {
        0xFF_FF_DD_55 // yellow
    } else if frac > 0.10 {
        0xFF_FF_88_33 // orange
    } else {
        0xFF_FF_44_44 // critical red
    };
    (frac, col)
}

/// Decodes a `minecraft:container` (shulker box) or `minecraft:bundle_contents` component into
/// up to 27 `(slot_index, ItemStack)` entries.
pub fn decode_container_items(host: &dyn ClientHost, stack: &ItemStack) -> Option<Vec<(usize, ItemStack)>> {
    let nbt = stack.components()?.as_nbt();
    if let Some(Tag::List(entries)) = nbt.get(&"minecraft:container".into()) {
        let mut out = Vec::with_capacity(entries.len().min(27));
        for entry in entries {
            let Tag::Compound(obj) = entry else {
                continue;
            };
            let slot = match obj.get(&"slot".into()) {
                Some(Tag::Byte(s)) => usize::try_from(*s).ok(),
                Some(Tag::Int(s)) => usize::try_from(*s).ok(),
                _ => None,
            };
            let Some(slot) = slot.filter(|&s| s < 27) else {
                continue;
            };
            let Some(Tag::Compound(item_compound)) = obj.get(&"item".into()) else {
                continue;
            };
            if let Some(decoded) = ItemStack::from_nbt(host, item_compound) {
                out.push((slot, decoded));
            }
        }
        return Some(out);
    }

    if let Some(Tag::List(entries)) = nbt.get(&"minecraft:bundle_contents".into()) {
        let mut out = Vec::with_capacity(entries.len().min(27));
        for (idx, entry) in entries.iter().take(27).enumerate() {
            if let Tag::Compound(item_compound) = entry
                && let Some(decoded) = ItemStack::from_nbt(host, item_compound)
            {
                out.push((idx, decoded));
            }
        }
        return Some(out);
    }

    None
}

/// Renders the ShulkerBoxTooltip-style 3x9 container preview grid in `Hooks::render_tooltip_pre`.
pub fn draw_shulker_peek_tooltip(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    stack: &ItemStack,
    screen_w: i32,
    screen_h: i32,
    place: &TooltipPlace,
) {
    let item_id = stack.item().id(host);
    let is_shulker = item_id.ends_with("shulker_box");
    let Some(items) = decode_container_items(host, stack) else {
        if is_shulker {
            // Draw compact empty shulker badge above tooltip
            let bx = (place.x as f32 + 8.0).clamp(4.0, (screen_w - 110).max(4) as f32);
            let by = (place.y as f32 - 22.0).max(4.0);
            let tint = shulker_box_tint_argb(&item_id);
            draw_bordered_panel(draw, bx, by, 102.0, 16.0, 0xE2_12_14_1C, tint);
            draw.text("Empty Shulker Box", [bx + 6.0, by + 4.0], 0xFF_B0_B6_C4, true);
        }
        return;
    };
    if items.is_empty() && !is_shulker {
        return;
    }

    const COLS: usize = 9;
    const ROWS: usize = 3;
    const CELL: f32 = 18.0;
    const PAD: f32 = 5.0;
    let panel_w = COLS as f32 * CELL + PAD * 2.0;
    let panel_h = ROWS as f32 * CELL + PAD * 2.0;

    let max_x = (screen_w as f32 - panel_w - 4.0).max(4.0);
    let px = (place.x as f32 + 12.0).clamp(4.0, max_x);
    let mut py = place.y as f32 - panel_h - 6.0;
    if py < 4.0 {
        py = (place.y as f32 + 24.0).min((screen_h as f32 - panel_h - 4.0).max(4.0));
    }

    let border = if is_shulker {
        shulker_box_tint_argb(&item_id)
    } else {
        0xFF_7A_A8_FF
    };
    draw_bordered_panel(draw, px, py, panel_w, panel_h, 0xE6_12_14_1D, border);

    for row in 0..ROWS {
        for col in 0..COLS {
            let sx = px + PAD + col as f32 * CELL;
            let sy = py + PAD + row as f32 * CELL;
            draw.fill([sx + 0.5, sy + 0.5, CELL - 1.0, CELL - 1.0], 0x55_26_2A_38);
        }
    }

    for (slot, item) in items {
        let col = slot % COLS;
        let row = slot / COLS;
        if row >= ROWS {
            continue;
        }
        let sx = px + PAD + col as f32 * CELL + 1.0;
        let sy = py + PAD + row as f32 * CELL + 1.0;
        draw.gui_draw_item_with(&item, [sx, sy], None);
    }
}

/// Draws the 3x9 Inventory HUD (27 main inventory slots).
pub fn draw_inventory_hud(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    inv: &InventorySnapshot,
    cfg: &CrystalConfig,
    time_s: f32,
) {
    if !cfg.inv_hud_enabled {
        return;
    }
    const COLS: usize = 9;
    const ROWS: usize = 3;
    let scale = cfg.inv_hud_scale.clamp(0.5, 2.0);
    let cell = 17.0 * scale;
    let pad = 4.0 * scale;
    let w = COLS as f32 * cell + pad * 2.0;
    let h = ROWS as f32 * cell + pad * 2.0;
    let [sw, sh] = draw.size();
    let x = cfg.inv_hud_x.clamp(2.0, (sw - w - 2.0).max(2.0));
    let y = cfg.inv_hud_y.clamp(2.0, (sh - h - 2.0).max(2.0));
    let accent = argb(210, resolve_rgb(cfg.visuals_rgb, cfg.visuals_chroma, time_s, 0.25));

    draw_bordered_panel(draw, x, y, w, h, 0xB8_0F_12_1A, accent);
    for (idx, slot) in inv.main_slots.iter().take(27).enumerate() {
        let col = idx % COLS;
        let row = idx / COLS;
        let sx = x + pad + col as f32 * cell;
        let sy = y + pad + row as f32 * cell;
        draw.fill([sx + 0.5, sy + 0.5, cell - 1.0, cell - 1.0], 0x3C_26_2B_3A);
        if let Some(item) = slot {
            draw_snap_item_sized(host, draw, item, sx + 0.5, sy + 0.5, 16.0 * scale);
        }
    }
}

/// Draws uku's Armor HUD-style durability strip + Soup combat item counters.
pub fn draw_armor_and_counters_hud(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    inv: &InventorySnapshot,
    cfg: &CrystalConfig,
    time_s: f32,
) {
    let [sw, sh] = draw.size();
    let accent = argb(210, resolve_rgb(cfg.visuals_rgb, cfg.visuals_chroma, time_s, 0.25));

    if cfg.armor_hud_enabled {
        let entries: Vec<&HudItemSnap> = inv
            .armor
            .iter()
            .flatten()
            .chain(inv.off_hand.iter())
            .collect();
        if !entries.is_empty() {
            let row_h = 18.0;
            let panel_w = 54.0;
            let panel_h = entries.len() as f32 * row_h + 6.0;
            let px = (sw - panel_w - 8.0).max(4.0);
            let py = (sh - panel_h - 46.0).max(4.0);
            draw_bordered_panel(draw, px, py, panel_w, panel_h, 0xB4_0F_12_1A, accent);

            for (i, item) in entries.iter().enumerate() {
                let ry = py + 3.0 + i as f32 * row_h;
                draw_snap_item(host, draw, item, px + 4.0, ry + 1.0);
                if item.max_damage > 0 {
                    let rem = item.max_damage.saturating_sub(item.damage);
                    let (_, col) = durability_color(item.damage, item.max_damage);
                    let label = format!("{rem}");
                    draw.text(&label, [px + 23.0, ry + 5.0], col, true);
                } else if item.count > 1 {
                    let label = format!("{}", item.count);
                    draw.text(&label, [px + 23.0, ry + 5.0], 0xFF_EE_F2_FF, true);
                }
            }
        }
    }

    if cfg.combat_counter_enabled {
        let counters = [
            ("minecraft:totem_of_undying", inv.totems),
            ("minecraft:enchanted_golden_apple", inv.gapples),
            ("minecraft:ender_pearl", inv.pearls),
            ("minecraft:arrow", inv.arrows),
        ];
        let scale = cfg.combat_counter_scale.clamp(0.5, 2.0);
        let step = 33.0 * scale;
        let pad_x = 4.0 * scale;
        let pad_y = 3.0 * scale;
        let icon_sz = 16.0 * scale;
        let panel_w = pad_x * 2.0 + step * 3.0 + icon_sz + 14.0;
        let panel_h = icon_sz + pad_y * 2.0;
        let px = ((sw - panel_w) * (cfg.combat_counter_x.clamp(0.0, 100.0) / 100.0)).max(2.0);
        let py = ((sh - panel_h) * (cfg.combat_counter_y.clamp(0.0, 100.0) / 100.0)).max(2.0);
        draw_bordered_panel(draw, px, py, panel_w, panel_h, 0xAE_0F_12_1A, accent);

        for (idx, (id, count)) in counters.iter().enumerate() {
            let cx = px + pad_x + idx as f32 * step;
            let cy = py + pad_y;
            if let Ok(ident) = Identifier::parse(id)
                && let Some(key) = host.item_key(&ident)
            {
                draw.item(key, [cx, cy], icon_sz);
            }
            let txt = format!("{count}");
            let col = if *count == 0 { 0xFF_88_8C_99 } else { 0xFF_FF_FF_FF };
            draw.text(&txt, [cx + icon_sz, cy + (icon_sz - 8.0) * 0.5], col, true);
        }
    }
}

/// Draws Soup Visual-style floating Target HUD card.
pub fn draw_target_hud(
    draw: &mut dyn DrawContext,
    target: Option<&TargetSnap>,
    cfg: &CrystalConfig,
    time_s: f32,
) {
    if !cfg.target_hud_enabled {
        return;
    }
    let Some(t) = target else {
        return;
    };
    if t.health <= 0.0 || t.updated.elapsed().as_secs_f32() > 0.8 {
        return;
    }
    let [sw, sh] = draw.size();
    let scale = cfg.target_hud_scale.clamp(0.6, 1.5);
    let w = (132.0 * scale).max(96.0);
    let h = (34.0 * scale).max(28.0);
    let x = (sw * 0.5 + 18.0).min((sw - w - 4.0).max(4.0));
    let y = (sh * 0.5 + 14.0).min((sh - h - 4.0).max(4.0));
    let accent = argb(225, resolve_rgb(cfg.visuals_rgb, cfg.visuals_chroma, time_s, 0.25));

    draw_bordered_panel(draw, x, y, w, h, 0xC6_10_13_1C, accent);
    let pad = 5.0 * scale;
    let title = truncate_name(&t.name, 12);
    draw.text(&title, [x + pad, y + 4.0 * scale], 0xFF_FF_FF_FF, true);

    let hp_str = if t.absorption > 0.05 {
        format!("{:.1}+{:.0}", t.health, t.absorption)
    } else {
        format!("{:.1}/{:.0}", t.health, t.max_health)
    };
    let hp_w = draw.text_width(&hp_str);
    draw.text(&hp_str, [x + w - hp_w - pad, y + 4.0 * scale], 0xFF_B8_E8_FF, true);

    let bar_x = x + pad;
    let bar_y = y + 16.0 * scale;
    let bar_w = w - pad * 2.0;
    let bar_h = (5.0 * scale).max(3.0);
    draw.fill([bar_x, bar_y, bar_w, bar_h], 0x99_20_24_33);
    let frac = if t.max_health > 0.0 {
        (t.health / t.max_health).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fill_col = if frac > 0.5 {
        accent
    } else if frac > 0.25 {
        0xFF_FF_CC_44
    } else {
        0xFF_FF_44_55
    };
    if frac > 0.0 {
        draw.fill([bar_x, bar_y, bar_w * frac, bar_h], fill_col);
    }
    let dist_str = format!("{:.1}m", t.distance);
    draw.text(&dist_str, [x + pad, y + h - 10.0], 0xFF_99_A4_BA, false);
}

fn draw_snap_item(host: &dyn ClientHost, draw: &mut dyn DrawContext, item: &HudItemSnap, x: f32, y: f32) {
    draw_snap_item_sized(host, draw, item, x, y, 16.0);
}

fn draw_snap_item_sized(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    item: &HudItemSnap,
    x: f32,
    y: f32,
    size: f32,
) {
    let mut max_damage = item.max_damage;
    if let Ok(ident) = Identifier::parse(&item.item_id)
        && let Some(key) = host.item_key(&ident)
    {
        if max_damage == 0 && item.damage > 0 {
            max_damage = host.max_damage(key).unwrap_or(0);
        }
        draw.item(key, [x, y], size);
    }
    if item.count > 1 {
        let cnt = format!("{}", item.count);
        let cw = draw.text_width(&cnt);
        draw.text(&cnt, [x + size - cw, y + size - 7.0], 0xFF_FF_FF_FF, true);
    }
    if max_damage > 0 && item.damage > 0 {
        let (frac, col) = durability_color(item.damage, max_damage);
        let bw = (size - 4.0).max(4.0);
        draw.fill([x + 2.0, y + size - 3.0, bw, 2.0], 0xFF_11_11_16);
        draw.fill([x + 2.0, y + size - 3.0, (bw * frac).max(1.0), 1.0], col);
    }
}

fn draw_bordered_panel(
    draw: &mut dyn DrawContext,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    bg: u32,
    border: u32,
) {
    draw.fill([x, y, w, h], bg);
    draw.fill([x, y, w, 1.0], border);
    draw.fill([x, y + h - 1.0, w, 1.0], border);
    draw.fill([x, y, 1.0, h], border);
    draw.fill([x + w - 1.0, y, 1.0, h], border);
}

fn truncate_name(name: &str, max_chars: usize) -> String {
    let mut chars = name.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.nth(1).is_some() {
        format!("{prefix}..")
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durability_thresholds_match_expected_colors() {
        assert_eq!(durability_color(10, 100).1, 0xFF_55_FF_55);
        assert_eq!(durability_color(60, 100).1, 0xFF_FF_DD_55);
        assert_eq!(durability_color(80, 100).1, 0xFF_FF_88_33);
        assert_eq!(durability_color(95, 100).1, 0xFF_FF_44_44);
    }

    #[test]
    fn truncate_name_cuts_at_char_boundary_for_multibyte_names() {
        assert_eq!(truncate_name("Skeleton", 12), "Skeleton");
        assert_eq!(truncate_name("1234567890123", 12), "1234567890123");
        assert_eq!(truncate_name("12345678901234", 12), "123456789012..");
        // Multi-byte UTF-8 where byte 12 would land inside a character
        assert_eq!(truncate_name("İskeletŞövalyesi", 12), "İskeletŞöval..");
        assert_eq!(truncate_name("🔥🔥🔥ZombieBoss🔥🔥", 12), "🔥🔥🔥ZombieBos..");
    }
}
