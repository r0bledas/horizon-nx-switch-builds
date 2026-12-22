fn fullbright_hook(game: &mut Game<'_>) {
    if let Some(enabled) = mod_crystal_visuals::take_fullbright_extra_sync() {
        game.settings.extras.fullbright = enabled;
        if let Some(r) = game.renderer.as_mut() {
            r.fullbright = enabled && !game.settings.fullbright_held;
        }
    }

    let slots: [Option<(String, u32, u32)>; 36] = std::array::from_fn(|i| {
        game.inventory
            .get(i)
            .and_then(|s| s.as_ref())
            .filter(|s| s.count > 0)
            .map(|s| (s.item.to_string(), s.count, s.damage))
    });
    mod_crystal_visuals::on_inventory_snapshot(&slots);

    if let Some(target_id) = mod_crystal_visuals::active_target_entity_id() {
        if let Some(mob) = game.mobs.iter().find(|m| m.id == target_id && !m.removed) {
            mod_crystal_visuals::on_target_mob_state(
                target_id,
                mob.health,
                mob.kind.max_health,
                mob.hurt_time,
            );
        } else {
            mod_crystal_visuals::on_target_mob_state(target_id, 0.0, 20.0, 0);
        }
    }
}
