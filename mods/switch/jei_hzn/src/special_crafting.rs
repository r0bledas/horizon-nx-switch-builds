//! Special crafting recipes: the grid's own items decide the result.
//!
//! Horizon keeps these recipes' typed [`RecipeRule`] and leaves `results`
//! empty, so the catalog's general import cannot read them. JEI itself builds
//! replacement recipes for only two of them (vanilla's tipped arrow and the
//! shield decoration) and drops the rest; this port shows every rule the
//! engine exposes. [`RecipeRule::RepairItem`] names no item, so it stays out.

use std::sync::Mutex;

use mod_api::{
    ClientHost, Compound, ConfigPath, Ingredient, ItemStack, RecipeRule, RecipeTemplate,
};

use crate::{
    catalog::{Catalog, assemble_template},
    model::{Category, Recipe, Stack},
};

/// What the last catalog load made of the special crafting rules, so a run
/// without a debugger still says which rules arrived and what was built.
static REPORT: Mutex<String> = Mutex::new(String::new());

/// Every `minecraft:crafting` recipe the load saw, with its file type: the
/// list that explains a duplicate display.
static RECIPES: Mutex<String> = Mutex::new(String::new());

/// Clears the reports at the start of a catalog load.
pub(crate) fn begin_load() {
    REPORT.lock().unwrap_or_else(|err| err.into_inner()).clear();
    RECIPES
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clear();
}

/// Records how many machine categories the catalog loaded, for the report.
pub(crate) fn note_machines(count: usize) {
    RECIPES
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push_str(&format!("# machine categories: {count}\n"));
}

/// Records one `minecraft:crafting` recipe: id, its file's `type`, whether it
/// carried a rule, and how many fixed results it had.
pub(crate) fn note_recipe(snapshot: &mod_api::Recipe) {
    let file_type = snapshot
        .json
        .get("type")
        .and_then(|value| value.as_str())
        .unwrap_or("?");
    let rule = snapshot.rule.as_ref().map_or("-", kind);
    let line = format!(
        "{} type={file_type} rule={rule} results={}\n",
        snapshot.id,
        snapshot.results.len()
    );
    RECIPES
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push_str(&line);
}

/// Appends one rule's line to the report; the file is written by [`flush`].
fn report(snapshot: &mod_api::Recipe, rule: &RecipeRule, built: usize) {
    let line = format!("{} {} -> {built}\n", snapshot.id, kind(rule));
    REPORT
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push_str(&line);
}

/// Writes the report of the load that just finished, if it recorded anything.
pub(crate) fn flush(host: &dyn ClientHost) {
    let text = REPORT.lock().unwrap_or_else(|err| err.into_inner()).clone();
    if !text.is_empty()
        && let Ok(path) = ConfigPath::new("special-crafting.txt")
    {
        let _ = host.data_files().write(&path, text.as_bytes());
    }
    let recipes = RECIPES
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    if !recipes.is_empty()
        && let Ok(path) = ConfigPath::new("crafting-recipes.txt")
    {
        let _ = host.data_files().write(&path, recipes.as_bytes());
    }
}

/// The rule's name, for the report.
fn kind(rule: &RecipeRule) -> &'static str {
    match rule {
        RecipeRule::Stonecutting { .. } => "stonecutting",
        RecipeRule::SmithingTransform { .. } => "smithing_transform",
        RecipeRule::SmithingTrim { .. } => "smithing_trim",
        RecipeRule::BannerDuplicate { .. } => "banner_duplicate",
        RecipeRule::ShieldDecoration { .. } => "shield_decoration",
        RecipeRule::Transmute { .. } => "transmute",
        RecipeRule::Dye { .. } => "dye",
        RecipeRule::Imbue { .. } => "imbue",
        RecipeRule::BookCloning { .. } => "book_cloning",
        RecipeRule::FireworkRocket { .. } => "firework_rocket",
        RecipeRule::FireworkStar { .. } => "firework_star",
        RecipeRule::FireworkStarFade { .. } => "firework_star_fade",
        RecipeRule::MapExtending { .. } => "map_extending",
        RecipeRule::DecoratedPot { .. } => "decorated_pot",
        _ => "other",
    }
}

/// How many material slots a bounded rule shows: every slot it allows, within
/// the eight cells a 3x3 grid has around one input.
fn materials(min: usize, max: usize) -> usize {
    max.max(min).clamp(1, 8)
}

/// The 3x3 grid with `material` in the eight outer cells and `centre` in the
/// middle, as vanilla's tipped arrow and map extending put them.
fn ring(centre: Vec<Stack>, material: Vec<Stack>) -> Vec<Vec<Stack>> {
    let mut grid = vec![material; 9];
    grid[4] = centre;
    grid
}

/// The cells packed into the smallest square that holds them
/// (`CraftingGridHelper.getShapelessSize`), where JEI puts a shapeless
/// recipe's items.
fn pack(cells: Vec<Vec<Stack>>) -> Vec<Vec<Stack>> {
    crate::model::crafting_grid(cells, 0, 0, true).0
}

/// One recipe a special crafting rule makes: its 3x3 grid and its output.
struct Built {
    /// The grid's cells, row by row; an empty cell shows an empty slot.
    inputs: Vec<Vec<Stack>>,
    /// JEI lays a shapeless recipe out as packed rather than shaped.
    shapeless: bool,
    output: Stack,
}

/// Appends the displays of one `minecraft:crafting` recipe that carries a rule.
pub(crate) fn append(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    snapshot: &mod_api::Recipe,
    recipes: &mut Vec<Recipe>,
) {
    let Some(rule) = snapshot.rule.as_ref() else {
        return;
    };
    let built = decode(host, catalog, rule);
    report(snapshot, rule, built.len());
    for built in built {
        recipes.push(Recipe {
            category: Some(Category::Crafting),
            id: snapshot.id.clone(),
            inputs: built.inputs,
            outputs: vec![vec![built.output]],
            width: 3,
            height: 3,
            shapeless: built.shapeless,
            ..Recipe::default()
        });
    }
}

fn decode(host: &dyn ClientHost, catalog: &mut Catalog, rule: &RecipeRule) -> Vec<Built> {
    match rule {
        RecipeRule::Imbue {
            source,
            material,
            result,
        } => imbue(host, catalog, source, material, result),
        RecipeRule::ShieldDecoration {
            banner,
            target,
            result,
        } => shield_decoration(host, catalog, banner, target, result),
        RecipeRule::BannerDuplicate { banner, result } => {
            banner_duplicate(host, catalog, banner, result)
        }
        RecipeRule::Transmute {
            input,
            material,
            min,
            max,
            add_count,
            result,
        } => transmute(
            host, catalog, input, material, *min, *max, *add_count, result,
        ),
        RecipeRule::Dye {
            target,
            dye,
            result,
        } => dye_target(host, catalog, target, dye, result),
        RecipeRule::BookCloning {
            source,
            material,
            min,
            max,
            result,
        } => book_cloning(host, catalog, source, material, *min, *max, result),
        RecipeRule::FireworkRocket {
            shell,
            fuel,
            star,
            result,
        } => firework_rocket(host, catalog, shell, fuel, star, result),
        RecipeRule::FireworkStar {
            dye,
            fuel,
            trail,
            twinkle,
            shapes,
            result,
        } => firework_star(host, catalog, dye, fuel, trail, twinkle, shapes, result),
        RecipeRule::FireworkStarFade {
            dye,
            target,
            result,
        } => fade(host, catalog, dye, target, result),
        RecipeRule::MapExtending {
            map,
            material,
            result,
        } => map_extending(host, catalog, map, material, result),
        RecipeRule::DecoratedPot {
            back,
            left,
            right,
            front,
            result,
        } => decorated_pot(host, catalog, back, left, right, front, result),
        // Repairing two damaged items of a kind names no item to show, and
        // newer rules the SDK adds would need their own display.
        _ => Vec::new(),
    }
}

/// The catalog's stacks of an ingredient, `None` when none of them is known.
fn choices(catalog: &Catalog, ingredient: &Ingredient) -> Option<Vec<Stack>> {
    let stacks = catalog.ingredient_stacks(ingredient);
    (!stacks.is_empty()).then_some(stacks)
}

/// One cell per ingredient that has stacks, in the order they fill the grid.
fn cells(catalog: &Catalog, ingredients: &[&Ingredient]) -> Vec<Vec<Stack>> {
    ingredients
        .iter()
        .filter_map(|ingredient| choices(catalog, *ingredient))
        .collect()
}

/// The item stack an entry stands for, copied so the catalog stays free to
/// change beneath it.
fn entry_stack(catalog: &Catalog, stack: Stack) -> ItemStack {
    catalog.entries[stack.id as usize].stack.clone()
}

/// The rule's output over `base`, before the catalog registers it. The rule
/// decides which input supplies the components; `base` is that input's stack.
fn output_stack(
    host: &dyn ClientHost,
    catalog: &Catalog,
    template: &RecipeTemplate,
    base: Option<Stack>,
) -> Option<ItemStack> {
    let base = base.map(|stack| entry_stack(catalog, stack));
    assemble_template(host, template, base.as_ref())
}

/// Registers an output and links its component variant to the item's plain
/// entry, so looking up that item finds this recipe too.
fn register(catalog: &mut Catalog, host: &dyn ClientHost, output: ItemStack) -> Stack {
    let plain = catalog.by_item(output.item());
    let stack = catalog.add(host, output);
    if let Some(plain) = plain {
        catalog.alias_variant(stack.id, plain);
    }
    stack
}

/// The rule's output over `base`, registered.
fn assemble(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    template: &RecipeTemplate,
    base: Option<Stack>,
) -> Option<Stack> {
    let output = output_stack(host, catalog, template, base)?;
    Some(register(catalog, host, output))
}

/// Vanilla's tipped arrow: eight arrows around a lingering potion, whose
/// potion contents the result inherits. One recipe per potion the brewing
/// recipes name, as the game's own recipe book and JEI's replacement recipes
/// both cycle through them.
fn imbue(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    source: &Ingredient,
    material: &Ingredient,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let (Some(sources), Some(material_stacks)) =
        (choices(catalog, source), choices(catalog, material))
    else {
        return Vec::new();
    };
    let mut variants = Vec::new();
    if let Some(source_item) = sources
        .first()
        .map(|stack| catalog.entries[stack.id as usize].stack.item())
    {
        let item = source_item.id(host);
        for potion in crate::brewing::known_potions(host) {
            if let Some(stack) = crate::brewing::potion_stack(host, &item, &potion) {
                variants.push(catalog.add(host, stack));
            }
        }
    }
    if variants.is_empty() {
        variants = sources;
    }
    variants
        .into_iter()
        .filter_map(|base| {
            let output = assemble(host, catalog, result, Some(base))?;
            Some(Built {
                inputs: ring(vec![base], material_stacks.clone()),
                shapeless: false,
                output,
            })
        })
        .collect()
}

/// A banner's patterns on a shield: JEI makes one replacement recipe per
/// banner, each output carrying that banner's colour.
fn shield_decoration(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    banner: &Ingredient,
    target: &Ingredient,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let (Some(targets), Some(banners)) = (choices(catalog, target), choices(catalog, banner))
    else {
        return Vec::new();
    };
    let mut built = Vec::new();
    for shield in targets {
        for banner in &banners {
            let colour = host.item_default_component(
                catalog.entries[banner.id as usize].stack.item(),
                "minecraft:base_color",
            );
            let Some(mut output) = output_stack(host, catalog, result, Some(shield)) else {
                continue;
            };
            let patterns = entry_stack(catalog, *banner);
            output.copy_component_from(&patterns, "minecraft:banner_patterns");
            if let Some(colour) = colour {
                let patch = Compound::from([("minecraft:base_color".into(), colour)]);
                let _ = output.apply_components(&patch);
            }
            built.push(Built {
                inputs: pack(vec![vec![shield], vec![*banner]]),
                shapeless: true,
                output: register(catalog, host, output),
            });
        }
    }
    built
}

/// Copying a patterned banner's patterns onto an unpatterned banner of the
/// same colour.
fn banner_duplicate(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    banner: &Ingredient,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let Some(banners) = choices(catalog, banner) else {
        return Vec::new();
    };
    let mut built = Vec::new();
    for banner in banners {
        let Some(output) = assemble(host, catalog, result, Some(banner)) else {
            continue;
        };
        built.push(Built {
            inputs: pack(vec![vec![banner], vec![banner]]),
            shapeless: true,
            output,
        });
    }
    built
}

/// Keeping one input's components while materials are added: cloning a map,
/// dyeing a shulker box. Shows the rule's maximum of material slots.
fn transmute(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    input: &Ingredient,
    material: &Ingredient,
    min: usize,
    max: usize,
    add_count: bool,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let (Some(inputs), Some(material_stacks)) =
        (choices(catalog, input), choices(catalog, material))
    else {
        return Vec::new();
    };
    let count = materials(min, max);
    let mut built = Vec::new();
    for base in inputs {
        let Some(mut output) = output_stack(host, catalog, result, Some(base)) else {
            continue;
        };
        if add_count {
            let _ = output.set_count(result.count + count as u32);
        }
        let mut grid = vec![vec![base]];
        grid.extend(std::iter::repeat_n(material_stacks.clone(), count));
        built.push(Built {
            inputs: pack(grid),
            shapeless: true,
            output: register(catalog, host, output),
        });
    }
    built
}

/// One target and the dye that colours it, as the game's recipe book shows it
/// (`DyeRecipe`); the colour, and so the output's component, come from the
/// grid rather than from a fixed stack.
fn dye_target(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    target: &Ingredient,
    dye: &Ingredient,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let (Some(targets), Some(dyes)) = (choices(catalog, target), choices(catalog, dye)) else {
        return Vec::new();
    };
    let mut built = Vec::new();
    for target in targets {
        let Some(output) = assemble(host, catalog, result, Some(target)) else {
            continue;
        };
        built.push(Built {
            inputs: pack(vec![vec![target], dyes.clone()]),
            shapeless: true,
            output,
        });
    }
    built
}

/// Copying a written book's contents onto `materials(min, max)` blank books,
/// within the generation range the rule allows.
fn book_cloning(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    source: &Ingredient,
    material: &Ingredient,
    min: i32,
    max: i32,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let (Some(sources), Some(material_stacks)) =
        (choices(catalog, source), choices(catalog, material))
    else {
        return Vec::new();
    };
    let mut built = Vec::new();
    for source in sources {
        let Some(output) = assemble(host, catalog, result, Some(source)) else {
            continue;
        };
        let mut grid = vec![vec![source]];
        grid.extend(std::iter::repeat_n(
            material_stacks.clone(),
            materials(min.max(0) as usize, max.max(0) as usize),
        ));
        built.push(Built {
            inputs: pack(grid),
            shapeless: true,
            output,
        });
    }
    built
}

/// A rocket from a shell, fuel and optional stars, whose flight time and
/// explosions come from the occupied cells.
fn firework_rocket(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    shell: &Ingredient,
    fuel: &Ingredient,
    star: &Ingredient,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let cells = cells(catalog, &[shell, fuel, star]);
    let Some(&base) = cells.first().and_then(|cell| cell.first()) else {
        return Vec::new();
    };
    assemble(host, catalog, result, Some(base))
        .map(|output| Built {
            inputs: pack(cells),
            shapeless: true,
            output,
        })
        .into_iter()
        .collect()
}

/// A star from dyes, fuel and the optional trail, twinkle and shape items.
fn firework_star(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    dye: &Ingredient,
    fuel: &Ingredient,
    trail: &Ingredient,
    twinkle: &Ingredient,
    shapes: &[mod_api::FireworkShapeIngredient],
    result: &RecipeTemplate,
) -> Vec<Built> {
    let mut cells = cells(catalog, &[dye, fuel, trail, twinkle]);
    let shape: Vec<Stack> = shapes
        .iter()
        .filter_map(|shape| choices(catalog, &shape.ingredient))
        .flatten()
        .collect();
    if !shape.is_empty() {
        cells.push(shape);
    }
    let Some(&base) = cells.first().and_then(|cell| cell.first()) else {
        return Vec::new();
    };
    assemble(host, catalog, result, Some(base))
        .map(|output| Built {
            inputs: pack(cells),
            shapeless: true,
            output,
        })
        .into_iter()
        .collect()
}

/// Adding fade colours to a star, which keeps its other explosion properties.
fn fade(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    dye: &Ingredient,
    target: &Ingredient,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let cells = cells(catalog, &[target, dye]);
    let Some(&base) = cells.first().and_then(|cell| cell.first()) else {
        return Vec::new();
    };
    assemble(host, catalog, result, Some(base))
        .map(|output| Built {
            inputs: pack(cells),
            shapeless: true,
            output,
        })
        .into_iter()
        .collect()
}

/// A map and the eight cells of material around it (`MapExtendingRecipe`).
fn map_extending(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    map: &Ingredient,
    material: &Ingredient,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let (Some(maps), Some(material_stacks)) = (choices(catalog, map), choices(catalog, material))
    else {
        return Vec::new();
    };
    maps.into_iter()
        .filter_map(|base| {
            let output = assemble(host, catalog, result, Some(base))?;
            Some(Built {
                inputs: ring(vec![base], material_stacks.clone()),
                shapeless: false,
                output,
            })
        })
        .collect()
}

/// A pot from its four decorated sides.
fn decorated_pot(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    back: &Ingredient,
    left: &Ingredient,
    right: &Ingredient,
    front: &Ingredient,
    result: &RecipeTemplate,
) -> Vec<Built> {
    let cells = cells(catalog, &[back, left, right, front]);
    let Some(&base) = cells.first().and_then(|cell| cell.first()) else {
        return Vec::new();
    };
    assemble(host, catalog, result, Some(base))
        .map(|output| Built {
            inputs: pack(cells),
            shapeless: true,
            output,
        })
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(id: u32) -> Vec<Stack> {
        vec![Stack::one(id)]
    }

    #[test]
    fn the_ring_puts_one_input_in_the_middle_and_material_around_it() {
        let grid = ring(cell(1), cell(2));
        assert_eq!(grid.len(), 9);
        assert_eq!(grid[4], cell(1));
        for (index, slot) in grid.iter().enumerate() {
            if index != 4 {
                assert_eq!(*slot, cell(2), "cell {index}");
            }
        }
    }

    #[test]
    fn bounded_rules_show_their_maximum_within_the_grid() {
        assert_eq!(materials(1, 8), 8);
        assert_eq!(materials(1, 4), 4);
        assert_eq!(materials(3, 2), 3);
        assert_eq!(materials(0, 0), 1);
        assert_eq!(materials(1, 20), 8);
    }

    #[test]
    fn packing_uses_the_smallest_square_that_holds_the_cells() {
        let two = pack(vec![cell(1), cell(2)]);
        let mut expected_two = vec![Vec::new(); 9];
        expected_two[0] = cell(1);
        expected_two[1] = cell(2);
        assert_eq!(two, expected_two);

        let mut nine = vec![Vec::new(); 9];
        for (id, slot) in nine.iter_mut().enumerate() {
            *slot = cell(id as u32);
        }
        assert_eq!(pack(nine.clone()), nine);
    }
}
