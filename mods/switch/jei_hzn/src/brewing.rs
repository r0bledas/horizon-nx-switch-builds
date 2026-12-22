use mod_api::{ClientHost, Compound, ItemStack, Tag, serde_json::Value};

use crate::{
    catalog::Catalog,
    model::{self, Category, Recipe, Stack},
};

pub(crate) fn decode(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    snapshot: &mod_api::Recipe,
) -> Option<Recipe> {
    let mut inputs = Vec::with_capacity(2);
    for name in ["input", "reagent"] {
        let field = snapshot.json.get(name)?;
        let component = field.get("potion_contents");
        let potion_names = component.and_then(|value| value.get("potions"));
        let mut variants = Vec::new();
        for item in host
            .recipe_ingredient(&field.get("item")?.to_string())
            .ok()
            .flatten()?
            .order
        {
            if let Some(potion_names) = potion_names {
                for potion in potion_ids(potion_names) {
                    if let Some(stack) = potion_stack(host, &item, potion) {
                        variants.push(catalog.add(host, stack));
                    }
                }
            } else if let Some(id) = catalog.by_key(&item) {
                variants.push(Stack::one(id));
            }
        }
        if variants.is_empty() {
            return None;
        }
        inputs.push(variants);
    }

    let output = snapshot.json.get("output")?;
    let result = host.recipe_result(&output.to_string()).ok().flatten()?;
    Some(Recipe {
        category: Some(Category::Brewing),
        id: snapshot.id.clone(),
        inputs,
        outputs: vec![vec![catalog.add(host, result)]],
        steps: u32::MAX,
        ..Recipe::default()
    })
}

fn potion_ids(value: &Value) -> impl Iterator<Item = &str> {
    value.as_str().into_iter().chain(
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    )
}

/// The potion ids the loaded brewing recipes name, in load order: every potion
/// a brewing stand can move on, which is every potion a tipped arrow carries.
pub(crate) fn known_potions(host: &dyn ClientHost) -> Vec<String> {
    let mut potions: Vec<String> = Vec::new();
    for recipe in host.recipes_of_type("minecraft:brewing").iter() {
        for field in ["input", "reagent", "output"] {
            let Some(contents) = recipe
                .json
                .get(field)
                .and_then(|field| field.get("potion_contents"))
            else {
                continue;
            };
            for key in ["potion", "potions"] {
                let Some(value) = contents.get(key) else {
                    continue;
                };
                for potion in potion_ids(value) {
                    if !potions.iter().any(|known| known == potion) {
                        potions.push(potion.to_owned());
                    }
                }
            }
        }
    }
    potions
}

pub(crate) fn potion_stack(host: &dyn ClientHost, item: &str, potion: &str) -> Option<ItemStack> {
    let mut stack = host
        .recipe_result(item_json(item).as_str())
        .ok()
        .flatten()?;
    let potion = mod_api::Identifier::parse(potion).ok()?;
    let contents = Compound::from([(
        "potion".into(),
        Tag::String(potion.to_string().as_str().into()),
    )]);
    let patch = Compound::from([("minecraft:potion_contents".into(), Tag::Compound(contents))]);
    stack.apply_components(&patch).ok()?;
    Some(stack)
}

fn item_json(item: &str) -> String {
    Value::String(item.to_owned()).to_string()
}

pub(crate) fn assign_steps(host: &dyn ClientHost, catalog: &mut Catalog, recipes: &mut [Recipe]) {
    let brewing: Vec<_> = recipes
        .iter_mut()
        .filter(|r| r.category() == Category::Brewing)
        .collect();
    if brewing.is_empty() {
        return;
    }
    let water = potion_stack(host, "minecraft:potion", "minecraft:water")
        .map(|stack| catalog.add(host, stack).id);
    let graph: Vec<_> = brewing
        .iter()
        .filter_map(|r| {
            let result = r.outputs.first()?.first()?.id;
            Some((
                r.inputs.first()?.iter().map(|stack| stack.id).collect(),
                result,
            ))
        })
        .collect();
    let steps = model::brewing_steps(&graph, water);
    for recipe in brewing {
        recipe.steps = recipe
            .outputs
            .first()
            .and_then(|slot| slot.first())
            .and_then(|stack| steps.get(&stack.id))
            .copied()
            .unwrap_or(u32::MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::serde_json::json;

    #[test]
    fn supports_single_and_multiple_potion_selectors_in_source_order() {
        assert_eq!(
            potion_ids(&json!("minecraft:water")).collect::<Vec<_>>(),
            ["minecraft:water"]
        );
        assert_eq!(
            potion_ids(&json!(["minecraft:awkward", "minecraft:mundane"])).collect::<Vec<_>>(),
            ["minecraft:awkward", "minecraft:mundane"]
        );
        assert!(potion_ids(&json!(null)).next().is_none());
    }
}
