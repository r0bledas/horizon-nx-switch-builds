fn player_armor_glass(
    mut layers: Vec<(&Part, [f32; 4], u32, u32, bool)>,
) -> Vec<(&Part, [f32; 4], u32, u32, bool)> {
    if layers.is_empty() {
        return layers;
    }
    let mut stripped: Vec<([f32; 4], u32, u32, bool)> = layers
        .iter()
        .map(|(_, uv, c, o, g)| (*uv, *c, *o, *g))
        .collect();
    let keep = mod_crystal_visuals::on_armor_layers(&mut stripped);
    if !keep {
        layers.clear();
        return layers;
    }
    for (dst, (uv, c, o, g)) in layers.iter_mut().zip(stripped.into_iter()) {
        dst.1 = uv;
        dst.2 = c;
        dst.3 = o;
        dst.4 = g;
    }
    layers
}
