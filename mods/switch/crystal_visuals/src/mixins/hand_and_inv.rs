fn hand_and_inv_hook(out: &mut Vec<Vertex>) {
    if out.is_empty() {
        return;
    }
    let mut verts: Vec<mod_crystal_visuals::HandVert> = out
        .iter()
        .map(|v| mod_crystal_visuals::HandVert {
            pos: v.pos,
            normal: v.normal,
            color: v.color,
            light: v.light,
            glint_uv: v.glint_uv,
            uv: v.uv,
        })
        .collect();
    mod_crystal_visuals::on_hand_geometry(&mut verts);
    for (dst, src) in out.iter_mut().zip(verts.into_iter()) {
        dst.color = src.color;
        dst.light = src.light;
        dst.normal = src.normal;
        dst.glint_uv = src.glint_uv;
    }
}
