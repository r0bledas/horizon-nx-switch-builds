//! Clean-room world-space visual geometry, hand/armor shader transformations, and shulker box
//! tint mapping for `crystal_visuals`.

use crate::config::{ArmorMode, FireColorMode, HandShaderMode, abgr, argb, resolve_rgb};
use mod_api::{WorldDepth, WorldLine, WorldQuad};

/// Decoupled representation of a first-person hand/item vertex (`horizon_client_render::render_geometry::Vertex`)
/// so shader math can be unit-tested standalone without linking the full renderer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HandVert {
    pub pos: [f32; 3],
    pub normal: [i8; 4],
    pub color: u32,
    pub light: u32,
    pub glint_uv: [f32; 2],
    pub uv: [f32; 2],
}

/// Applies the configured hand shader (`Glass`, `Chams`, `Invert`, `Glint`) to first-person
/// hand/item vertices.
pub fn apply_hand_shader(
    verts: &mut [HandVert],
    mode: HandShaderMode,
    glass_alpha: u8,
    tint_rgb: u32,
    chroma: bool,
    time_s: f32,
) {
    if mode == HandShaderMode::Off || verts.is_empty() {
        return;
    }
    let rgb = resolve_rgb(tint_rgb, chroma, time_s, 0.28);
    match mode {
        HandShaderMode::Off => {}
        HandShaderMode::Glass => {
            let tint_abgr = abgr(glass_alpha.clamp(24, 245), rgb);
            for v in verts {
                v.color = tint_abgr;
                v.light = 0x00F0_00F0;
                v.normal = [0, 0, 0, 0];
            }
        }
        HandShaderMode::Chams => {
            let tint_abgr = abgr(255, rgb);
            for v in verts {
                v.color = tint_abgr;
                v.light = 0x00F0_00F0;
                v.normal = [0, 0, 0, 0];
            }
        }
        HandShaderMode::Invert => {
            for v in verts {
                let a = (v.color >> 24) & 0xFF;
                let b = 255 - ((v.color >> 16) & 0xFF);
                let g = 255 - ((v.color >> 8) & 0xFF);
                let r = 255 - (v.color & 0xFF);
                v.color = (a << 24) | (b << 16) | (g << 8) | r;
                v.light = 0x00F0_00F0;
            }
        }
        HandShaderMode::Glint => {
            let tint_abgr = abgr(255, rgb);
            for v in verts {
                v.color = tint_abgr;
                v.glint_uv = [
                    (v.uv[0] * 2.0 + time_s * 0.45).fract(),
                    (v.uv[1] * 2.0 + time_s * 0.25).fract(),
                ];
            }
        }
    }
}

/// Applies the configured armor style (`Glass`, `Tinted`, `Chroma`, `ForceGlint`, `Hidden`)
/// to `(uv, color, overlay, glows)` layer tuples.
pub fn apply_armor_layers(
    layers: &mut Vec<([f32; 4], u32, u32, bool)>,
    mode: ArmorMode,
    glass_alpha: u8,
    tint_rgb: u32,
    time_s: f32,
    armor_glint_overlay: u32,
) {
    match mode {
        ArmorMode::Off => {}
        ArmorMode::Hidden => layers.clear(),
        ArmorMode::Glass => {
            let col = abgr(glass_alpha.clamp(24, 240), tint_rgb);
            for (_, color, overlay, glows) in layers.iter_mut() {
                *color = col;
                *overlay = armor_glint_overlay;
                *glows = true;
            }
        }
        ArmorMode::Tinted => {
            let col = abgr(255, tint_rgb);
            for (_, color, _, _) in layers.iter_mut() {
                *color = col;
            }
        }
        ArmorMode::Chroma => {
            let rgb = resolve_rgb(tint_rgb, true, time_s, 0.30);
            let col = abgr(230, rgb);
            for (_, color, overlay, glows) in layers.iter_mut() {
                *color = col;
                *overlay = armor_glint_overlay;
                *glows = true;
            }
        }
        ArmorMode::ForceGlint => {
            for (_, _, overlay, _) in layers.iter_mut() {
                *overlay = armor_glint_overlay;
            }
        }
    }
}

/// Resolves the ARGB tint for first-person low fire overlay.
pub fn fire_overlay_argb(mode: FireColorMode, alpha_frac: f32, time_s: f32) -> Option<u32> {
    let a = (alpha_frac.clamp(0.05, 1.0) * 255.0).round() as u8;
    let rgb = match mode {
        FireColorMode::Vanilla => 0xFF_FF_FF,
        FireColorMode::SoulBlue => 0x45_D6_FF,
        FireColorMode::Crimson => 0xFF_3B_4E,
        FireColorMode::Emerald => 0x3A_F0_88,
        FireColorMode::Chroma => resolve_rgb(0xFF_FF_FF, true, time_s, 0.35),
        FireColorMode::Hidden => return None,
    };
    Some(argb(a, rgb))
}

/// Builds an expanding, fading world-space ring of `WorldLine`s for a jump circle.
pub fn build_jump_circle_lines(
    center: [f64; 3],
    age_s: f32,
    duration_s: f32,
    rgb: u32,
) -> Vec<WorldLine> {
    if age_s < 0.0 || age_s >= duration_s || duration_s <= 0.0 {
        return Vec::new();
    }
    let t = (age_s / duration_s).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let radius = 0.35 + 1.35 * (ease as f64);
    let alpha = ((1.0 - t) * 255.0).round().clamp(0.0, 255.0) as u8;
    let color = argb(alpha, rgb);
    let mut lines = build_horizontal_ring([center[0], center[1] + 0.04, center[2]], radius, 28, color, 3.5);
    let inner_alpha = ((1.0 - t) * 165.0).round().clamp(0.0, 255.0) as u8;
    lines.extend(build_horizontal_ring(
        [center[0], center[1] + 0.04, center[2]],
        radius * 0.72,
        24,
        argb(inner_alpha, rgb),
        2.0,
    ));
    lines
}

fn build_horizontal_ring(
    center: [f64; 3],
    radius: f64,
    segments: usize,
    color: u32,
    width: f32,
) -> Vec<WorldLine> {
    let mut lines = Vec::with_capacity(segments);
    for i in 0..segments {
        let a0 = (i as f64 / segments as f64) * std::f64::consts::TAU;
        let a1 = ((i + 1) as f64 / segments as f64) * std::f64::consts::TAU;
        let p0 = [
            center[0] + radius * a0.cos(),
            center[1],
            center[2] + radius * a0.sin(),
        ];
        let p1 = [
            center[0] + radius * a1.cos(),
            center[1],
            center[2] + radius * a1.sin(),
        ];
        lines.push(WorldLine::new(p0, p1, color, width, WorldDepth::Tested));
    }
    lines
}

/// Builds 6 translucent face quads for a block's collision/outline AABB `[min_x..max_z]`.
pub fn build_block_fill_quads(pos: [i32; 3], boxes: &[[f64; 6]], argb_color: u32) -> Vec<WorldQuad> {
    const EPS: f64 = 0.0025;
    let mut quads = Vec::new();
    let ox = f64::from(pos[0]);
    let oy = f64::from(pos[1]);
    let oz = f64::from(pos[2]);

    let bounds: Vec<[f64; 6]> = if boxes.is_empty() {
        vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
    } else {
        boxes.to_vec()
    };

    for b in bounds.into_iter().take(4) {
        let x0 = ox + b[0] - EPS;
        let y0 = oy + b[1] - EPS;
        let z0 = oz + b[2] - EPS;
        let x1 = ox + b[3] + EPS;
        let y1 = oy + b[4] + EPS;
        let z1 = oz + b[5] + EPS;

        // Top (+Y) & Bottom (-Y)
        quads.push(WorldQuad::new(
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
            argb_color,
            WorldDepth::Tested,
        ));
        quads.push(WorldQuad::new(
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
            argb_color,
            WorldDepth::Tested,
        ));
        // North (-Z) & South (+Z)
        quads.push(WorldQuad::new(
            [[x1, y1, z0], [x1, y0, z0], [x0, y0, z0], [x0, y1, z0]],
            argb_color,
            WorldDepth::Tested,
        ));
        quads.push(WorldQuad::new(
            [[x0, y1, z1], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1]],
            argb_color,
            WorldDepth::Tested,
        ));
        // West (-X) & East (+X)
        quads.push(WorldQuad::new(
            [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
            argb_color,
            WorldDepth::Tested,
        ));
        quads.push(WorldQuad::new(
            [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
            argb_color,
            WorldDepth::Tested,
        ));
    }
    quads
}

/// Maps all 17 vanilla shulker box item IDs to their ShulkerBoxTooltip-style ARGB accent color.
pub fn shulker_box_tint_argb(item_id: &str) -> u32 {
    match item_id {
        "minecraft:white_shulker_box" => 0xFF_E4_E8_E8,
        "minecraft:orange_shulker_box" => 0xFF_F0_76_13,
        "minecraft:magenta_shulker_box" => 0xFF_BD_44_B3,
        "minecraft:light_blue_shulker_box" => 0xFF_3A_AF_D9,
        "minecraft:yellow_shulker_box" => 0xFF_F8_C6_27,
        "minecraft:lime_shulker_box" => 0xFF_70_B9_19,
        "minecraft:pink_shulker_box" => 0xFF_ED_8D_AC,
        "minecraft:gray_shulker_box" => 0xFF_3E_44_47,
        "minecraft:light_gray_shulker_box" => 0xFF_8E_8E_86,
        "minecraft:cyan_shulker_box" => 0xFF_15_89_91,
        "minecraft:purple_shulker_box" => 0xFF_97_69_B4,
        "minecraft:blue_shulker_box" => 0xFF_35_39_9D,
        "minecraft:brown_shulker_box" => 0xFF_72_47_28,
        "minecraft:green_shulker_box" => 0xFF_54_6D_1B,
        "minecraft:red_shulker_box" => 0xFF_A1_27_22,
        "minecraft:black_shulker_box" => 0xFF_26_26_2B,
        _ => 0xFF_97_69_B4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_vert() -> HandVert {
        HandVert {
            pos: [0.1, 0.2, -0.5],
            normal: [0, 127, 0, 0],
            color: 0xFF_20_40_60,
            light: 0x0010_0020,
            glint_uv: [0.0, 0.0],
            uv: [0.25, 0.5],
        }
    }

    #[test]
    fn glass_and_invert_hand_shaders_modify_vertices() {
        let mut glass = [sample_vert()];
        apply_hand_shader(&mut glass, HandShaderMode::Glass, 130, 0x11_22_33, false, 0.0);
        assert_eq!(glass[0].color, abgr(130, 0x11_22_33));
        assert_eq!(glass[0].light, 0x00F0_00F0);
        assert_eq!(glass[0].normal, [0, 0, 0, 0]);

        let mut inv = [sample_vert()];
        apply_hand_shader(&mut inv, HandShaderMode::Invert, 130, 0, false, 0.0);
        assert_eq!(inv[0].color, 0xFF_DF_BF_9F);
    }

    #[test]
    fn armor_glass_sets_glow_alpha_and_glint() {
        let mut layers = vec![([0.0, 0.0, 1.0, 1.0], 0xFF_FF_FF_FF, 0, false)];
        apply_armor_layers(&mut layers, ArmorMode::Glass, 120, 0x44_88_FF, 0.0, 36);
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].1, abgr(120, 0x44_88_FF));
        assert_eq!(layers[0].2, 36);
        assert!(layers[0].3);

        apply_armor_layers(&mut layers, ArmorMode::Hidden, 120, 0x44_88_FF, 0.0, 36);
        assert!(layers.is_empty());
    }

    #[test]
    fn world_visual_builders_produce_valid_geometry() {
        let ring = build_jump_circle_lines([0.0, 64.0, 0.0], 0.2, 0.8, 0x55_DD_FF);
        assert_eq!(ring.len(), 52);
        assert!(build_jump_circle_lines([0.0, 64.0, 0.0], 1.0, 0.8, 0x55_DD_FF).is_empty());

        let fill = build_block_fill_quads([1, 64, 2], &[], 0x30_55_DD_FF);
        assert_eq!(fill.len(), 6);
    }
}
