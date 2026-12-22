use mod_api::{
    ClientHost, Compound, Identifier, ItemResource, ItemStack, PackType, Tag, serde_json::Value,
};

use crate::{
    catalog::Catalog,
    model::{Category, Recipe, Stack, combined_damage},
};

pub(crate) fn add_recipes(host: &dyn ClientHost, catalog: &mut Catalog, recipes: &mut Vec<Recipe>) {
    let bases = catalog.base_items();
    let mut enchantable = Vec::new();
    for (id, item) in bases {
        let resource = ItemResource::of(&item);
        if resource.enchantable(host) {
            enchantable.push((id, item.clone()));
        }
        let Some(max) = host.max_damage(item.item()).filter(|&value| value > 0) else {
            continue;
        };
        if !resource.damageable(host) {
            continue;
        }

        let worn = Stack {
            damage: max * 3 / 4,
            ..Stack::one(id)
        };
        let name = item.item().id(host);
        recipes.push(repair_recipe(
            Category::Grindstone,
            &name,
            worn,
            vec![worn],
            combined_damage(max, worn.damage, worn.damage, 5),
        ));
        if host
            .item_default_component(item.item(), "minecraft:enchantments")
            .is_some()
        {
            let mut recipe = repair_recipe(
                Category::Anvil,
                &name,
                worn,
                vec![worn],
                combined_damage(max, worn.damage, worn.damage, 12),
            );
            recipe.cost = 2;
            recipes.push(recipe);
        }
        let materials = repair_materials(host, catalog, &item);
        if !materials.is_empty() && max / 4 > 0 {
            let damaged = Stack {
                damage: max,
                ..Stack::one(id)
            };
            let mut recipe =
                repair_recipe(Category::Anvil, &name, damaged, materials, max - max / 4);
            recipe.id = station_id("anvil/material_repair", &name);
            recipe.cost = 1;
            recipes.push(recipe);
        }
    }
    add_enchantments(host, catalog, &enchantable, recipes);
}

fn repair_recipe(
    category: Category,
    name: &str,
    base: Stack,
    materials: Vec<Stack>,
    damage: u32,
) -> Recipe {
    let kind = if category == Category::Anvil {
        "anvil/self_repair"
    } else {
        "grindstone/self_repair"
    };
    Recipe {
        category: Some(category),
        id: station_id(kind, name),
        inputs: vec![vec![base], materials],
        outputs: vec![vec![Stack { damage, ..base }]],
        render_only_output: category == Category::Grindstone,
        ..Recipe::default()
    }
}

fn station_id(kind: &str, item: &str) -> String {
    format!("jei_hzn:{kind}/{}", item.replace(':', "/"))
}

fn repair_materials(host: &dyn ClientHost, catalog: &Catalog, item: &ItemStack) -> Vec<Stack> {
    let Some(Tag::Compound(patch)) =
        host.item_default_component(item.item(), "minecraft:repairable")
    else {
        return Vec::new();
    };
    let Some(ingredient) = patch.get(&"items".into()).and_then(holder_set_json) else {
        return Vec::new();
    };
    host.recipe_ingredient(&ingredient.to_string())
        .ok()
        .flatten()
        .into_iter()
        .flat_map(|i| i.order)
        .filter_map(|name| catalog.by_key(&name))
        .map(Stack::one)
        .collect()
}

fn holder_set_json(value: &Tag) -> Option<Value> {
    match value {
        Tag::String(name) => Some(Value::String(name.to_string_lossy())),
        Tag::List(names) => Some(Value::Array(
            names
                .iter()
                .filter_map(|member| match member {
                    Tag::String(name) => Some(Value::String(name.to_string_lossy())),
                    _ => None,
                })
                .collect(),
        )),
        _ => None,
    }
}

fn add_enchantments(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    enchantable: &[(u32, ItemStack)],
    recipes: &mut Vec<Recipe>,
) {
    let book_id = Identifier::parse("minecraft:enchanted_book").expect("vanilla item id");
    let Some(book) = host.item_key(&book_id).map(ItemStack::of) else {
        return;
    };
    for enchantment in host.enchantments() {
        let targets: Vec<_> = enchantable
            .iter()
            .filter(|(_, item)| host.enchantment_supports(&enchantment.id, item.item()))
            .collect();
        if targets.is_empty() || enchantment.max_level == 0 {
            continue;
        }
        let fee = enchantment_fee(host, &enchantment.id);
        let books: Vec<_> = (1..=enchantment.max_level)
            .filter_map(|level| {
                enchanted(
                    &book,
                    "minecraft:stored_enchantments",
                    &enchantment.id,
                    level,
                    false,
                )
            })
            .map(|item| catalog.add(host, item))
            .collect();
        if books.is_empty() {
            continue;
        }
        let mut grinding: Vec<Vec<Stack>> =
            vec![Vec::new(); (enchantment.max_level.min(10)) as usize];
        let clean: Vec<_> = targets.iter().map(|(id, _)| Stack::one(*id)).collect();
        for (base, item) in targets {
            let mut outputs = Vec::with_capacity(books.len());
            for (index, _) in books.iter().enumerate() {
                let level = index as u32 + 1;
                let Some(result) =
                    enchanted(item, "minecraft:enchantments", &enchantment.id, level, true)
                else {
                    break;
                };
                let stack = catalog.add(host, result);
                catalog.alias_variant(stack.id, *base);
                outputs.push(stack);
                if !enchantment.curse && index < grinding.len() {
                    grinding[index].push(stack);
                }
            }
            if outputs.len() == books.len() {
                recipes.push(Recipe {
                    category: Some(Category::Anvil),
                    id: format!(
                        "{}/{}",
                        station_id("anvil/enchant", &item.item().id(host)),
                        enchantment.id.replace(':', "/")
                    ),
                    inputs: vec![vec![Stack::one(*base)], books.clone()],
                    outputs: vec![outputs],
                    costs: (1..=enchantment.max_level)
                        .map(|level| fee.map_or(0, |fee| fee.saturating_mul(level)))
                        .collect(),
                    ..Recipe::default()
                });
            }
        }
        for (index, inputs) in grinding.into_iter().enumerate() {
            if inputs.len() != clean.len() {
                continue;
            }
            let level = index as u32 + 1;
            let representative_experience = host
                .enchantment_min_cost(&enchantment.id, level)
                .unwrap_or(0)
                .max(0) as u32;
            recipes.push(Recipe {
                category: Some(Category::Grindstone),
                id: format!(
                    "{}/{level}",
                    station_id("grindstone/disenchant", &enchantment.id)
                ),
                inputs: vec![inputs, Vec::new()],
                outputs: vec![clean.clone()],
                cost: representative_experience.div_ceil(2),
                render_only_output: true,
                ..Recipe::default()
            });
        }
    }
}

fn enchanted(
    item: &ItemStack,
    component: &str,
    enchantment: &str,
    level: u32,
    repair_cost: bool,
) -> Option<ItemStack> {
    let value = Tag::Compound(Compound::from([(
        enchantment.into(),
        Tag::Int(i32::try_from(level).ok()?),
    )]));
    let mut patch = Compound::from([(component.into(), value)]);
    if repair_cost {
        patch.insert("minecraft:repair_cost".into(), Tag::Int(1));
    }
    let mut item = item.clone();
    item.apply_components(&patch).ok()?;
    Some(item)
}

fn enchantment_fee(host: &dyn ClientHost, name: &str) -> Option<u32> {
    let (namespace, path) = name.split_once(':')?;
    let resource = format!("enchantment/{path}.json");
    let id = Identifier::from_parts(namespace, &resource).ok()?;
    let bytes = host.resource(PackType::ServerData, &id).or_else(|| {
        let valid_segment = |part: &str| !part.is_empty() && part != "." && part != "..";
        if namespace == "minecraft" && path.split('/').all(valid_segment) {
            let root = crate::creative::prepared_resources()?;
            std::fs::read(root.join("data/minecraft").join(resource)).ok()
        } else {
            None
        }
    })?;
    let json: Value = mod_api::serde_json::from_slice(&bytes).ok()?;
    let fee = u32::try_from(json.get("anvil_cost")?.as_u64()?).ok()?;
    Some((fee / 2).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_item_locations_accept_single_tags_and_ordered_lists() {
        assert_eq!(
            holder_set_json(&Tag::String("#minecraft:stone_tool_materials".into())),
            Some(Value::String("#minecraft:stone_tool_materials".into()))
        );
        assert_eq!(
            holder_set_json(&Tag::List(vec![
                Tag::String("minecraft:diamond".into()),
                Tag::String("minecraft:emerald".into())
            ])),
            Some(mod_api::serde_json::json!([
                "minecraft:diamond",
                "minecraft:emerald"
            ]))
        );
        assert_eq!(holder_set_json(&Tag::Int(1)), None);
    }

    #[test]
    fn grindstone_repair_keeps_the_result_out_of_recipe_lookup() {
        let input = Stack {
            damage: 1170,
            ..Stack::one(8)
        };
        let repair = repair_recipe(
            Category::Grindstone,
            "minecraft:diamond_sword",
            input,
            vec![input],
            combined_damage(1561, input.damage, input.damage, 5),
        );
        assert_eq!(
            repair.id,
            "jei_hzn:grindstone/self_repair/minecraft/diamond_sword"
        );
        assert_eq!(repair.inputs, [vec![input], vec![input]]);
        assert_eq!(repair.outputs[0][0].damage, 701);
        assert!(repair.render_only_output);
    }
}
