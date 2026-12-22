use std::collections::HashMap;

use mod_api::{
    ClientHost, Identifier, Ingredient, ItemKey, ItemResource, ItemStack, RecipeRule,
    RecipeTemplate, Tag, Text, TooltipElement,
};

use crate::model::{Category, Index, Modes, Query, Recipe, Searchable, Stack};

pub const RECIPE_TYPES: &[(&str, Category)] = &[
    ("minecraft:crafting", Category::Crafting),
    ("minecraft:smelting", Category::Smelting),
    ("minecraft:smoking", Category::Smoking),
    ("minecraft:blasting", Category::Blasting),
    ("minecraft:campfire_cooking", Category::Campfire),
    ("minecraft:stonecutting", Category::Stonecutting),
    ("minecraft:smithing", Category::Smithing),
    ("minecraft:brewing", Category::Brewing),
];

pub struct Entry {
    pub stack: ItemStack,
    pub key: String,
    pub name: String,
    namespace: String,
    mod_name: String,
    resource_id: String,
    lower_name: String,
    tooltip: String,
    tags: Vec<String>,
    tabs: Vec<String>,
}

impl Entry {
    pub fn tooltip_lines(&self, host: &dyn ClientHost, mod_name: bool, tags: bool) -> Vec<Text> {
        let mut lines: Vec<_> = ItemResource::of(&self.stack)
            .tooltip(host, false, false)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|element| match element {
                TooltipElement::Text(text, _) => Some(text),
                TooltipElement::Image(_) => None,
            })
            .collect();
        if lines.is_empty() {
            lines.push(Text::literal(self.name.clone()));
        }
        if mod_name {
            lines.push(Text::literal(crate::model::mod_display_name(
                &self.namespace,
            )));
        }
        if tags && !self.tags.is_empty() {
            // JEI's tooltip option: the item's tags, shortened to the first few.
            let shown: Vec<&str> = self.tags.iter().take(3).map(String::as_str).collect();
            lines.push(Text::literal(format!("#{}", shown.join(" #"))));
        }
        lines
    }
}

#[derive(Default)]
pub struct Catalog {
    pub entries: Vec<Entry>,
    listed: usize,
    pub index: Index,
    pub machines: Vec<crate::plugins::MachineCategory>,
    by_key: HashMap<String, u32>,
    by_item: HashMap<ItemKey, Vec<u32>>,
    lookup_aliases: HashMap<u32, u32>,
}

impl Catalog {
    pub fn load(host: &dyn ClientHost) -> Self {
        let mut catalog = Self::default();
        crate::special_crafting::begin_load();
        let creative = crate::creative::CreativeItems::load(host);
        for stack in creative.ordered {
            catalog.add(host, stack);
        }
        for item in host.item_keys() {
            if !catalog.by_item.contains_key(&item) && item.id(host) != "minecraft:air" {
                catalog.add(host, ItemStack::of(item));
            }
        }
        catalog.listed = catalog.entries.len();

        let mut recipes = Vec::new();
        for &(kind, category) in RECIPE_TYPES {
            for recipe in host.recipes_of_type(kind).iter() {
                if category == Category::Crafting {
                    crate::special_crafting::note_recipe(recipe);
                }
                if category == Category::Crafting && recipe.rule.is_some() {
                    crate::special_crafting::append(host, &mut catalog, recipe, &mut recipes);
                } else if let Some(recipe) = catalog.convert(host, recipe, category) {
                    recipes.push(recipe);
                }
            }
        }
        let machines = crate::plugins::machines();
        for (index, machine) in machines.iter().enumerate() {
            for recipe in host.recipes_of_type(&machine.recipe_type).iter() {
                if let Some(mut converted) = catalog.convert(host, recipe, Category::Machine(index))
                {
                    // The same recipe type can feed a machine category beside the
                    // vanilla one (a furnace recipe shown by a plugin's oven): the
                    // ids would collide and the index keeps only one of them, so
                    // the machine gets its own namespace.
                    converted.id = format!("{}#{}", machine.id, recipe.id);
                    recipes.push(converted);
                }
            }
        }
        catalog.synthetic(host, &mut recipes);
        crate::brewing::assign_steps(host, &mut catalog, &mut recipes);
        crate::stations::add_recipes(host, &mut catalog, &mut recipes);
        for entry in &mut catalog.entries {
            let item = entry.stack.item();
            if let Some(tags) = creative.tags.get(&item) {
                entry.tags.clone_from(tags);
            }
            if let Some(tabs) = creative.tabs.get(&item) {
                entry.tabs.clone_from(tabs);
            }
        }
        catalog.index = Index::new(recipes, |id| catalog.by_key.get(id).copied());
        catalog
            .index
            .add_aliases(std::mem::take(&mut catalog.lookup_aliases));
        for (index, machine) in machines.iter().enumerate() {
            let stations = machine
                .stations
                .iter()
                .filter_map(|id| catalog.by_key(id))
                .collect();
            catalog
                .index
                .set_catalysts(Category::Machine(index), stations);
        }
        catalog.machines = machines;
        // What each category ended up with: the machine categories are the ones
        // a plugin registers, and an empty one shows no tab.
        if let Ok(path) = mod_api::ConfigPath::new("categories.txt") {
            let mut lines = String::new();
            for category in crate::model::Category::ALL {
                let count = catalog
                    .index
                    .recipes
                    .iter()
                    .filter(|recipe| recipe.category() == category)
                    .count();
                lines.push_str(&format!("{category:?} recipes={count}\n"));
            }
            for (index, machine) in catalog.machines.iter().enumerate() {
                let count = catalog
                    .index
                    .recipes
                    .iter()
                    .filter(|recipe| recipe.category() == crate::model::Category::Machine(index))
                    .count();
                lines.push_str(&format!(
                    "Machine({index}) {} type={} recipes={count}\n",
                    machine.title, machine.recipe_type
                ));
            }
            let _ = host.data_files().write(&path, lines.as_bytes());
        }
        crate::special_crafting::note_machines(catalog.machines.len());
        crate::special_crafting::flush(host);
        catalog
    }

    pub fn by_item(&self, item: ItemKey) -> Option<u32> {
        self.by_item.get(&item)?.first().copied()
    }

    pub fn by_key(&self, key: &str) -> Option<u32> {
        self.by_key.get(key).copied()
    }

    pub(crate) fn ingredient_stacks(&self, ingredient: &Ingredient) -> Vec<Stack> {
        ingredient
            .order
            .iter()
            .filter_map(|id| self.by_key(id).map(Stack::one))
            .collect()
    }

    pub(crate) fn base_items(&self) -> Vec<(u32, ItemStack)> {
        self.entries
            .iter()
            .take(self.listed)
            .enumerate()
            .filter(|(id, entry)| self.by_item(entry.stack.item()) == Some(*id as u32))
            .map(|(id, entry)| (id as u32, entry.stack.clone()))
            .collect()
    }

    pub(crate) fn alias_variant(&mut self, variant: u32, base: u32) {
        if variant != base {
            self.lookup_aliases.insert(variant, base);
        }
    }

    pub fn ids(
        &self,
        text: &str,
        modes: &Modes,
        hidden: &crate::model::Hidden,
        sort: crate::model::Sort,
    ) -> Vec<u32> {
        let filter = Query::parse(text, modes);
        let mut out = self
            .entries
            .iter()
            .take(self.listed)
            .enumerate()
            .filter(|(_, entry)| !hidden.contains(&entry.key))
            .filter(|(_, entry)| {
                filter.matches(
                    &Searchable {
                        name: &entry.lower_name,
                        mod_name: &entry.mod_name,
                        mod_id: &entry.namespace,
                        id: &entry.resource_id,
                        tags: &entry.tags,
                        tabs: &entry.tabs,
                        tooltip: Some(&entry.tooltip),
                    },
                    modes,
                )
            })
            .map(|(id, _)| id as u32)
            .collect::<Vec<u32>>();
        if sort != crate::model::Sort::Creative {
            let entry = |id: &u32| &self.entries[*id as usize];
            match sort {
                crate::model::Sort::Name => {
                    out.sort_by(|a, b| entry(a).lower_name.cmp(&entry(b).lower_name))
                }
                crate::model::Sort::Mod => out.sort_by(|a, b| {
                    let (a, b) = (entry(a), entry(b));
                    a.mod_name
                        .cmp(&b.mod_name)
                        .then(a.lower_name.cmp(&b.lower_name))
                }),
                crate::model::Sort::Creative => {}
            }
        }
        out
    }

    pub(crate) fn add(&mut self, host: &dyn ClientHost, mut stack: ItemStack) -> Stack {
        let item = stack.item();
        let count = stack.count();
        let damage = stack.damage();
        let _ = stack.set_count(1);
        if let Some(id) = self.by_item.get(&item).and_then(|ids| {
            ids.iter()
                .copied()
                .find(|&id| self.entries[id as usize].stack.components() == stack.components())
        }) {
            return Stack { id, count, damage };
        }

        let base = item.id(host);
        let namespace = base
            .split_once(':')
            .map_or("minecraft", |(ns, _)| ns)
            .to_owned();
        let id = self.entries.len() as u32;
        let key = if stack.components().is_some() {
            stack
                .to_nbt(host)
                .map_or_else(|| base.clone(), |nbt| format!("{nbt:?}"))
        } else {
            base.clone()
        };
        let name = host.hover_name(&stack);
        let lower_name = name.to_lowercase();
        self.by_key.insert(key.clone(), id);
        self.by_key.entry(base.clone()).or_insert(id);
        self.by_item.entry(item).or_default().push(id);
        let mut entry = Entry {
            stack,
            key,
            name,
            mod_name: crate::model::mod_display_name(&namespace).to_lowercase(),
            namespace,
            resource_id: base,
            lower_name,
            tooltip: String::new(),
            tags: Vec::new(),
            tabs: Vec::new(),
        };
        entry.tooltip = entry
            .tooltip_lines(host, false, false)
            .iter()
            .skip(1)
            .filter_map(|text| host.text_string(text).ok())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        self.entries.push(entry);
        Stack { id, count, damage }
    }

    fn convert(
        &mut self,
        host: &dyn ClientHost,
        recipe: &mod_api::Recipe,
        category: Category,
    ) -> Option<Recipe> {
        if category == Category::Brewing {
            return crate::brewing::decode(host, self, recipe);
        }
        if category == Category::Smithing {
            return crate::smithing::decode(host, self, recipe);
        }
        if category == Category::Stonecutting {
            let RecipeRule::Stonecutting { input, result } = recipe.rule.as_ref()? else {
                return None;
            };
            let input = self.ingredient_stacks(input);
            return (!input.is_empty()).then(|| Recipe {
                category: Some(category),
                id: recipe.id.clone(),
                inputs: vec![input],
                outputs: vec![vec![self.add(host, result.clone())]],
                ..Recipe::default()
            });
        }
        let results: Vec<_> = recipe
            .results
            .iter()
            .cloned()
            .map(|item| self.add(host, item))
            .collect();
        if results.is_empty() {
            return None;
        }

        let ingredient = |id: &str| self.by_key(id).map(Stack::one);
        let pattern: Vec<_> = recipe
            .json
            .get("pattern")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect();
        let mut inputs: Vec<Vec<_>> = recipe
            .ingredients
            .iter()
            .map(|i| self.ingredient_stacks(i))
            .collect();
        let width = pattern.first().map_or(0, |p| p.chars().count() as u32);
        let height = pattern.len() as u32;
        if let Some(keys) = recipe.json.get("key").and_then(|v| v.as_object()) {
            let shape: Vec<_> = pattern
                .iter()
                .flat_map(|row| row.chars())
                .map(|letter| {
                    let Some(value) = keys.get(&letter.to_string()) else {
                        return Vec::new();
                    };
                    host.recipe_ingredient(&value.to_string())
                        .ok()
                        .flatten()
                        .map(|i| i.order.iter().filter_map(|id| ingredient(id)).collect())
                        .unwrap_or_default()
                })
                .collect();
            if !shape.is_empty() {
                inputs = shape;
            }
        }

        Some(Recipe {
            category: Some(category),
            id: recipe.id.clone(),
            inputs,
            outputs: vec![results],
            width,
            height,
            shapeless: category == Category::Crafting && pattern.is_empty(),
            ticks: recipe.cooking_time.unwrap_or_default(),
            experience: recipe.experience.unwrap_or_default(),
            ..Recipe::default()
        })
    }

    fn synthetic(&self, host: &dyn ClientHost, recipes: &mut Vec<Recipe>) {
        for (id, entry) in self.entries.iter().enumerate() {
            if self.by_item(entry.stack.item()) != Some(id as u32) {
                continue;
            }
            let stack = Stack::one(id as u32);
            let item = entry.stack.item();
            if let Some(ticks) = host.item_burn_time(item).filter(|&ticks| ticks > 0) {
                for (category, item_ticks) in [
                    (Category::SmeltingFuel, 200),
                    (Category::BlastingFuel, 100),
                    (Category::SmokingFuel, 100),
                ] {
                    recipes.push(Recipe {
                        category: Some(category),
                        inputs: vec![vec![stack]],
                        ticks: ticks as u32,
                        item_ticks,
                        ..Recipe::default()
                    });
                }
            }
            if let Some(chance) = host
                .item_compost_chance(item)
                .filter(|&chance| chance > 0.0)
            {
                recipes.push(Recipe {
                    category: Some(Category::Compostable),
                    inputs: vec![vec![stack]],
                    chance,
                    ..Recipe::default()
                });
            }
        }
    }
}

pub(crate) fn assemble_template(
    host: &dyn ClientHost,
    result: &RecipeTemplate,
    base: Option<&ItemStack>,
) -> Option<ItemStack> {
    let mut output = if let Some(id) = &result.item {
        let item = host.item_key(&Identifier::parse(id).ok()?)?;
        let mut output = ItemStack::of(item);
        if let Some(base) = base {
            if let Some(components) = base.components() {
                output.set_components(components.into()).ok()?;
            }
            output.copy_component_from(base, "minecraft:damage");
        }
        output
    } else {
        base?.clone()
    };
    if let Some(Tag::Compound(patch)) = &result.components {
        output.apply_components(patch).ok()?;
    }
    output.set_count(result.count).ok()?;
    Some(output)
}
