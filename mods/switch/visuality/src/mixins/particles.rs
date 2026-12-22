fn particles(game: &mut Game<'_>) {
    // The integrated server's thread ticks particles too: it has no camera, and must not
    // take the window's sparkles.
    if game.is_logical_server() {
        return;
    }
    ::mod_visuality::bridge::particle_setting(game.settings.particles == 2);
    // A client has no `LivingEntity` for anyone but its own player, so what the others wear
    // (feet, legs, chest, head) is read here, for those in particle range.
    let camera = game.particles.camera;
    ::mod_visuality::bridge::worn_armor(
        game.mobs
            .iter()
            .filter(|m| {
                let far = (m.position.x - camera[0]).powi(2)
                    + (m.position.y - camera[1]).powi(2)
                    + (m.position.z - camera[2]).powi(2);
                far <= 1024.0 && m.alive() && !m.removed
            })
            .filter_map(|m| {
                let equipment = m.equipment_stacks();
                let worn = [2, 3, 4, 5]
                    .map(|slot| equipment.get(slot).map(|stack| stack.item.to_string()));
                worn.iter()
                    .any(Option::is_some)
                    .then(|| (m.id, worn, m.is_baby()))
            })
            .collect(),
    );
    for (at, lifetime, size) in ::mod_visuality::bridge::take_sparkles() {
        crate::game::render_tick::visuality_sparkle::spawn(game, at, lifetime, size);
    }
}
