use mod_api::{ClientHost, Compound, RecipeRule, RecipeTrimPattern, Tag};

use crate::{
    catalog::{Catalog, assemble_template},
    model::{Category, Recipe},
};

pub(crate) fn decode(
    host: &dyn ClientHost,
    catalog: &mut Catalog,
    snapshot: &mod_api::Recipe,
) -> Option<Recipe> {
    let (template, base, addition, trim, transform) = match snapshot.rule.as_ref()? {
        RecipeRule::SmithingTransform {
            template,
            base,
            addition,
            result,
        } => (
            template.as_ref(),
            base,
            addition.as_ref(),
            None,
            Some(result),
        ),
        RecipeRule::SmithingTrim {
            template,
            base,
            addition,
            pattern,
        } => (
            Some(template),
            base,
            Some(addition),
            Some(pattern_tag(pattern)?),
            None,
        ),
        _ => return None,
    };
    let templates = template.map(|ingredient| catalog.ingredient_stacks(ingredient));
    let additions = addition.map(|ingredient| catalog.ingredient_stacks(ingredient));
    if templates.as_ref().is_some_and(Vec::is_empty)
        || additions.as_ref().is_some_and(Vec::is_empty)
    {
        return None;
    }
    let bases = catalog.ingredient_stacks(base);
    let mut shown_bases = Vec::new();
    let mut shown_additions = Vec::new();
    let mut outputs = Vec::new();
    let is_trim = trim.is_some();

    if let Some(pattern) = trim {
        let materials: Vec<_> = additions
            .unwrap_or_default()
            .into_iter()
            .filter_map(|stack| {
                let item = &catalog.entries[stack.id as usize].stack;
                let material =
                    host.item_default_component(item.item(), "minecraft:provides_trim_material")?;
                Some((stack, trim_patch(material, &pattern)))
            })
            .collect();
        for offset in 0..materials.len() {
            for (index, &base) in bases.iter().enumerate() {
                let (addition, patch) = &materials[(index + offset) % materials.len()];
                let mut output = catalog.entries[base.id as usize].stack.clone();
                if output.apply_components(patch).is_ok() {
                    let output = catalog.add(host, output);
                    catalog.alias_variant(output.id, base.id);
                    shown_bases.push(base);
                    shown_additions.push(*addition);
                    outputs.push(output);
                }
            }
        }
    } else if let Some(transform) = transform {
        shown_additions = additions.unwrap_or_default();
        for base in bases {
            let item = &catalog.entries[base.id as usize].stack;
            if let Some(output) = assemble_template(host, transform, Some(item)) {
                let base_id = catalog.by_item(output.item());
                let output = catalog.add(host, output);
                if let Some(base_id) = base_id {
                    catalog.alias_variant(output.id, base_id);
                }
                shown_bases.push(base);
                outputs.push(output);
            }
        }
    }
    (!outputs.is_empty()).then(|| Recipe {
        id: snapshot.id.clone(),
        category: Some(Category::Smithing),
        inputs: vec![templates.unwrap_or_default(), shown_bases, shown_additions],
        outputs: vec![outputs],
        smithing_trim: is_trim,
        ..Recipe::default()
    })
}

fn pattern_tag(pattern: &RecipeTrimPattern) -> Option<Tag> {
    match pattern {
        RecipeTrimPattern::Reference(id) => Some(Tag::String(id.as_str().into())),
        RecipeTrimPattern::Inline {
            asset_id,
            description,
            decal,
            ..
        } => Some(Tag::Compound(Compound::from([
            ("asset_id".into(), Tag::String(asset_id.as_str().into())),
            ("description".into(), description.clone()),
            ("decal".into(), Tag::Byte(i8::from(*decal))),
        ]))),
        _ => None,
    }
}

fn trim_patch(material: Tag, pattern: &Tag) -> Compound {
    let trim = Compound::from([
        ("material".into(), material),
        ("pattern".into(), pattern.clone()),
    ]);
    Compound::from([("minecraft:trim".into(), Tag::Compound(trim))])
}
