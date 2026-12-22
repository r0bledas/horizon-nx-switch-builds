fn synced_data(game: &mut Game<'_>, id: i32, values: &[(u8, i32, Value)]) {
    let Some(species) = game
        .mobs
        .iter()
        .find(|m| m.id == id as u32)
        .map(|m| m.species())
    else {
        return;
    };
    for (index, _, value) in values {
        match (species, *index, value) {
            // Creeper.DATA_IS_POWERED
            (horizon_client::mobs::Species::Creeper, 17, Value::Bool(powered)) => {
                ::mod_visuality::bridge::creeper_powered(id as u32, *powered);
            }
            // Chicken's variant, an entry of the synced `minecraft:chicken_variant` registry.
            (horizon_client::mobs::Species::Chicken, 18, Value::Id(variant)) => {
                if let Some(name) = game
                    .remote
                    .as_ref()
                    .and_then(|r| r.registries.name("minecraft:chicken_variant", *variant))
                {
                    ::mod_visuality::bridge::chicken_variant(id as u32, name);
                }
            }
            _ => {}
        }
    }
}
