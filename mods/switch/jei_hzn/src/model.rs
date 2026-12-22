// Just Enough Items for Horizon: the mod's logic, with no game types, so the
// same file builds and tests on its own (`cargo test` at the mod's root) and is
// what the bundle adds to the game as `crate::game::justenoughitems`.
//
// A port of JustEnoughItems (JEI) by mezz (MIT,
// https://github.com/mezz/JustEnoughItems): its search grammar
// (`ElementPrefixParser`, `IngredientFilter`), the ingredient list and
// bookmark overlays, the recipe lookups and the recipes screen's paging.
// `justenoughitems_glue` reads the game's items and recipes into this model
// and draws it.
use std::collections::HashMap;

pub const ID: &str = "justenoughitems";
pub const NAME: &str = "Just Enough Items";
pub const VERSION: &str = "1.1.2";

/// Russian labels when the game's language is Russian, English otherwise.
pub fn russian(language: &str) -> bool {
    language.starts_with("ru")
}

// ---- search ------------------------------------------------------------------

/// How the item list is ordered. JEI sorts by a chain of stages
/// (`IngredientSortStage`: mod name, ingredient type, creative menu, …); this is
/// the one stage a player picks, with the creative order as the default.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    /// The game's creative order, as the list has always been.
    #[default]
    Creative,
    /// By the item's name.
    Name,
    /// By the mod's name, then the item's name.
    Mod,
}

impl Sort {
    /// In the order the settings row cycles.
    pub const ALL: [Sort; 3] = [Sort::Creative, Sort::Name, Sort::Mod];
    pub fn name(self) -> &'static str {
        match self {
            Sort::Creative => "creative",
            Sort::Name => "name",
            Sort::Mod => "mod",
        }
    }
    pub fn parse(s: &str) -> Option<Sort> {
        Sort::ALL.into_iter().find(|sort| sort.name() == s.trim())
    }
    pub fn next(self) -> Sort {
        let index = Sort::ALL.iter().position(|sort| *sort == self).unwrap_or(0);
        Sort::ALL[(index + 1) % Sort::ALL.len()]
    }
}
/// How a search source takes part (SearchMode).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Plain words search it too.
    Enabled,
    /// Only words with its prefix.
    RequirePrefix,
    /// Never; its prefix is an ordinary character.
    Disabled,
}

impl Mode {
    /// In JEI's order (`SearchMode`).
    pub const ALL: [Mode; 3] = [Mode::Enabled, Mode::RequirePrefix, Mode::Disabled];
    /// The settings file's word: JEI's value name in lower case.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Enabled => "enabled",
            Mode::RequirePrefix => "require_prefix",
            Mode::Disabled => "disabled",
        }
    }
    pub fn parse(s: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.name() == s.trim())
    }
}

/// Where a search word looks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The display name, and every enabled source.
    Any,
    /// `@`: the mod's name or id.
    Mod,
    /// `#`: the tooltip's text.
    Tooltip,
    /// `$`: an item tag.
    Tag,
    /// `%`: a creative tab's name.
    CreativeTab,
    /// `^`: a colour (Horizon has no colour data: never matches).
    Colour,
    /// `&`: the item's id.
    Identifier,
}

impl Source {
    fn of_prefix(c: char) -> Option<Source> {
        Some(match c {
            '@' => Source::Mod,
            '#' => Source::Tooltip,
            '$' => Source::Tag,
            '%' => Source::CreativeTab,
            '^' => Source::Colour,
            '&' => Source::Identifier,
            _ => return None,
        })
    }
}

/// JEI's search modes (`IngredientFilterConfig`), with the creative tab and
/// identifier prefixes on (JEI ships them off).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Modes {
    pub mod_name: Mode,
    pub tooltip: Mode,
    pub tag: Mode,
    pub creative_tab: Mode,
    pub colour: Mode,
    pub identifier: Mode,
}

impl Default for Modes {
    fn default() -> Self {
        Modes {
            mod_name: Mode::RequirePrefix,
            tooltip: Mode::Enabled,
            tag: Mode::RequirePrefix,
            creative_tab: Mode::Disabled,
            colour: Mode::Disabled,
            identifier: Mode::Disabled,
        }
    }
}

impl Modes {
    fn of(&self, source: Source) -> Mode {
        match source {
            Source::Any => Mode::Enabled,
            Source::Mod => self.mod_name,
            Source::Tooltip => self.tooltip,
            Source::Tag => self.tag,
            Source::CreativeTab => self.creative_tab,
            Source::Colour => self.colour,
            Source::Identifier => self.identifier,
        }
    }
}

/// What a search reads of one ingredient, lowercased.
pub struct Searchable<'a> {
    pub name: &'a str,
    /// The mod's display name and its id (`minecraft`).
    pub mod_name: &'a str,
    pub mod_id: &'a str,
    /// `minecraft:stone`.
    pub id: &'a str,
    /// `minecraft:logs`, no `#`.
    pub tags: &'a [String],
    pub tabs: &'a [String],
    /// The tooltip's lines below the name, None while not worked out.
    pub tooltip: Option<&'a str>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Token {
    negate: bool,
    source: Source,
    text: String,
}

/// A parsed search: groups split by `|`, any of which may match; every word
/// of a group must.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Query {
    groups: Vec<Vec<Token>>,
}

/// One word as the tokenizer reads it, before the prefix decides its source.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Word {
    text: String,
    /// The word stood behind a `-` at its start: the item must not match it.
    negate: bool,
}

/// Whether `text` is a lone prefix character (`@`, `#`, `$`, `&`, `%`): a quote
/// after it continues the word instead of ending it, as JEI's tokenizer does.
fn is_prefix(text: &str) -> bool {
    let mut chars = text.chars();
    matches!((chars.next(), chars.next()), (Some(c), None)
        if !c.is_alphanumeric() && c != '-' && c != '|' && c != '"' && c != '\\')
}

/// Splits the search box's text into `|` groups of words, as JEI's
/// `SearchTokenizer` does: spaces separate words, `"` quotes a phrase, `\`
/// escapes the next character, `-` at a word's start excludes it, and `|`
/// starts another group. Empty groups and empty words are dropped.
fn groups(text: &str) -> Vec<Vec<Word>> {
    let mut out: Vec<Vec<Word>> = vec![Vec::new()];
    let mut current = String::new();
    let mut quoted = false;
    let mut negate = false;
    let mut escaped = false;
    let mut started = false;

    let mut flush = |out: &mut Vec<Vec<Word>>, current: &mut String, negate: &mut bool| {
        let text = current.trim().to_owned();
        if !text.is_empty() {
            out.last_mut().expect("a group is always open").push(Word {
                text,
                negate: *negate,
            });
        }
        current.clear();
        *negate = false;
    };

    for c in text.chars() {
        if escaped {
            current.push(c);
            escaped = false;
            started = true;
            continue;
        }
        if c == '\\' {
            escaped = true;
            started = true;
            continue;
        }
        if c == '"' {
            if quoted {
                flush(&mut out, &mut current, &mut negate);
                quoted = false;
                started = false;
            } else if !current.is_empty() && !is_prefix(&current) {
                // A quote after a word ends that word ("iron"sword).
                flush(&mut out, &mut current, &mut negate);
                started = false;
            } else {
                quoted = true;
                started = true;
            }
            continue;
        }
        if !quoted && c.is_whitespace() {
            flush(&mut out, &mut current, &mut negate);
            started = false;
            continue;
        }
        if !quoted && c == '|' {
            flush(&mut out, &mut current, &mut negate);
            out.push(Vec::new());
            started = false;
            continue;
        }
        if !quoted && !started && c == '-' {
            negate = true;
            started = true;
            continue;
        }
        current.push(c);
        started = true;
    }
    flush(&mut out, &mut current, &mut negate);
    out.retain(|group| !group.is_empty());
    out
}

impl Query {
    /// Parses the search box's text as JEI does, with `modes` deciding which
    /// prefixes count.
    pub fn parse(text: &str, modes: &Modes) -> Query {
        let lower = text.to_lowercase();
        let groups = groups(&lower)
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .filter_map(|word| {
                        let rest = word.text.as_str();
                        let first = rest.chars().next()?;
                        let (source, text) = match Source::of_prefix(first) {
                            Some(s) if modes.of(s) != Mode::Disabled => {
                                (s, &rest[first.len_utf8()..])
                            }
                            _ => (Source::Any, rest),
                        };
                        let text = text.trim();
                        (!text.is_empty()).then(|| Token {
                            negate: word.negate,
                            source,
                            text: text.to_owned(),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|g| !g.is_empty())
            .collect();
        Query { groups }
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// The search reads tooltips: a `#` word, or plain words while tooltips
    /// are searched without the prefix.
    pub fn needs_tooltips(&self, modes: &Modes) -> bool {
        self.groups.iter().flatten().any(|t| match t.source {
            Source::Tooltip => true,
            Source::Any => modes.tooltip == Mode::Enabled,
            _ => false,
        })
    }

    pub fn matches(&self, s: &Searchable<'_>, modes: &Modes) -> bool {
        self.is_empty()
            || self
                .groups
                .iter()
                .any(|group| group.iter().all(|t| token_hits(t, s, modes) != t.negate))
    }
}

fn token_hits(t: &Token, s: &Searchable<'_>, modes: &Modes) -> bool {
    let text = t.text.as_str();
    let in_mod = || s.mod_name.contains(text) || s.mod_id.contains(text);
    let in_tooltip = || s.tooltip.is_some_and(|tip| tip.contains(text));
    let in_tags = || s.tags.iter().any(|tag| tag.contains(text));
    let in_tabs = || s.tabs.iter().any(|tab| tab.contains(text));
    let in_id = || s.id.contains(text);
    match t.source {
        Source::Mod => in_mod(),
        Source::Tooltip => in_tooltip(),
        Source::Tag => in_tags(),
        Source::CreativeTab => in_tabs(),
        Source::Colour => false,
        Source::Identifier => in_id(),
        Source::Any => {
            s.name.contains(text)
                || (modes.mod_name == Mode::Enabled && in_mod())
                || (modes.tooltip == Mode::Enabled && in_tooltip())
                || (modes.tag == Mode::Enabled && in_tags())
                || (modes.creative_tab == Mode::Enabled && in_tabs())
                || (modes.identifier == Mode::Enabled && in_id())
        }
    }
}

// ---- grids and pages -----------------------------------------------------------

/// A rectangle in GUI pixels: x, y, width, height.
pub type Rect = [f32; 4];

pub fn inside(p: (f32, f32), r: Rect) -> bool {
    p.0 >= r[0] && p.1 >= r[1] && p.0 < r[0] + r[2] && p.1 < r[1] + r[3]
}

/// How many pages `len` items take, `per_page` a page: at least one.
pub fn pages(len: usize, per_page: usize) -> usize {
    if per_page == 0 {
        return 1;
    }
    len.div_ceil(per_page).max(1)
}

/// The page after `page` turning by `delta`, wrapping around as JEI's
/// navigation does.
pub fn turn(page: usize, delta: i32, pages: usize) -> usize {
    let pages = pages.max(1) as i64;
    (page as i64 + i64::from(delta)).rem_euclid(pages) as usize
}

/// Which of `len` stacks a slot shows at `millis`: one a second, as JEI's
/// cycling slots (`CycleTicker`), shifted by `offset` so slots don't change in
/// step.
pub fn cycle(len: usize, millis: u64, offset: usize) -> usize {
    if len == 0 {
        return 0;
    }
    ((millis / 1000) as usize + offset) % len
}

/// The cycle index at a frozen clock: pausing the cycling keeps the variant
/// the player was looking at instead of jumping back to the first.
pub fn cycle_frozen(paused_at: Option<u64>, now: u64) -> u64 {
    paused_at.unwrap_or(now)
}

// ---- hidden ingredients ----------------------------------------------------------

/// The ingredients the player hid from the list (`hidden.txt`), keyed like the
/// bookmarks. JEI's edit mode hides with Ctrl and a click.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Hidden {
    pub keys: Vec<String>,
}

impl Hidden {
    /// Adds `key`, or takes it away when already hidden: true when added.
    pub fn toggle(&mut self, key: &str) -> bool {
        if let Some(index) = self.keys.iter().position(|k| k == key) {
            self.keys.remove(index);
            return false;
        }
        self.keys.push(key.to_owned());
        true
    }
    /// Adds `key` without toggling: JEI's wildcard hide (Ctrl + right click)
    /// hides every variant of an item at once.
    pub fn insert(&mut self, key: &str) {
        if !self.contains(key) {
            self.keys.push(key.to_owned());
        }
    }
    pub fn contains(&self, key: &str) -> bool {
        self.keys.iter().any(|k| k == key)
    }
    pub fn clear(&mut self) {
        self.keys.clear();
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    /// One key a line; `#` starts a comment.
    pub fn parse(text: &str) -> Hidden {
        let mut keys: Vec<String> = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') || keys.iter().any(|k| k == line) {
                continue;
            }
            keys.push(line.to_owned());
        }
        Hidden { keys }
    }
    pub fn write(&self) -> String {
        let mut out = String::from(
            "# Just Enough Items hidden ingredients: one item a line, as the item list keys it\n",
        );
        for key in &self.keys {
            out.push_str(key);
            out.push('\n');
        }
        out
    }
}

// ---- bookmarks -----------------------------------------------------------------

/// The bookmark list, by stack key (`minecraft:potion[...]`).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Bookmarks {
    pub keys: Vec<String>,
}

impl Bookmarks {
    /// Adds `key` (to the front when `front`, as JEI's "add bookmarks to the
    /// front"), or takes it away when already there: true when added.
    pub fn toggle(&mut self, key: &str, front: bool) -> bool {
        if let Some(i) = self.keys.iter().position(|k| k == key) {
            self.keys.remove(i);
            return false;
        }
        if front {
            self.keys.insert(0, key.to_owned());
        } else {
            self.keys.push(key.to_owned());
        }
        true
    }
    /// One key a line; `#` starts a comment.
    pub fn parse(text: &str) -> Bookmarks {
        let mut keys: Vec<String> = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') || keys.iter().any(|k| k == line) {
                continue;
            }
            keys.push(line.to_owned());
        }
        Bookmarks { keys }
    }
    pub fn write(&self) -> String {
        let mut out =
            String::from("# Just Enough Items bookmarks: one item a line, as /give writes it\n");
        for key in &self.keys {
            out.push_str(key);
            out.push('\n');
        }
        out
    }
}

// ---- recipes ---------------------------------------------------------------------

/// JEI's vanilla recipe categories, in the order JEI registers them
/// (`VanillaPlugin.registerCategories`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Category {
    Crafting,
    Stonecutting,
    Smelting,
    Smoking,
    Blasting,
    Campfire,
    SmeltingFuel,
    SmokingFuel,
    BlastingFuel,
    Brewing,
    Anvil,
    Grindstone,
    Smithing,
    Compostable,
    Machine(usize),
}

impl Category {
    pub const ALL: [Category; 14] = [
        Category::Crafting,
        Category::Stonecutting,
        Category::Smelting,
        Category::Smoking,
        Category::Blasting,
        Category::Campfire,
        Category::SmeltingFuel,
        Category::SmokingFuel,
        Category::BlastingFuel,
        Category::Brewing,
        Category::Anvil,
        Category::Grindstone,
        Category::Smithing,
        Category::Compostable,
    ];
    pub fn index(self) -> usize {
        if let Self::Machine(index) = self {
            return Self::ALL.len() + index;
        }
        Category::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }
    /// The items that make its recipes (`registerRecipeCatalysts`), first one
    /// the tab's icon.
    pub fn catalysts(self) -> &'static [&'static str] {
        match self {
            Category::Crafting => &["minecraft:crafting_table", "minecraft:crafter"],
            Category::Stonecutting => &["minecraft:stonecutter"],
            Category::Smelting | Category::SmeltingFuel => &["minecraft:furnace"],
            Category::Smoking | Category::SmokingFuel => &["minecraft:smoker"],
            Category::Blasting | Category::BlastingFuel => &["minecraft:blast_furnace"],
            Category::Campfire => &["minecraft:campfire", "minecraft:soul_campfire"],
            Category::Brewing => &["minecraft:brewing_stand"],
            Category::Anvil => &["minecraft:anvil"],
            Category::Grindstone => &["minecraft:grindstone"],
            Category::Smithing => &["minecraft:smithing_table"],
            Category::Compostable => &["minecraft:composter"],
            Category::Machine(_) => &[],
        }
    }
}

/// A stack of a recipe: `id` is the ingredient's (one per item and
/// components, damage and count aside), with its count and damage here.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Stack {
    pub id: u32,
    pub count: u32,
    pub damage: u32,
}

impl Stack {
    pub fn one(id: u32) -> Stack {
        Stack {
            id,
            count: 1,
            damage: 0,
        }
    }
}

/// One recipe as JEI shows it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Recipe {
    pub category: Option<Category>,
    /// `minecraft:oak_planks`, or "" for one JEI makes up.
    pub id: String,
    /// Each input slot's stacks, any one of which fits; empty for an empty
    /// slot. Crafting: the grid row by row, `width` wide.
    pub inputs: Vec<Vec<Stack>>,
    /// Each output slot's stacks (one slot but for the grindstone's XP-less
    /// case, several stacks when it varies).
    pub outputs: Vec<Vec<Stack>>,
    pub width: u32,
    pub height: u32,
    pub shapeless: bool,
    /// Cooking: ticks and experience. Fuel: burn ticks. Compost: chance.
    /// Anvil: the level cost.
    pub ticks: u32,
    pub experience: f32,
    pub chance: f32,
    pub cost: u32,
    /// The recipe book's id, -1 when the book doesn't show it.
    pub book_id: i32,
    /// Shown but not looked up: a furnace's fuel slot (any fuel).
    pub fuel: Vec<Stack>,
    /// Fuel: the ticks one item takes to smelt (`FuelingRecipe.cookingTime`).
    pub item_ticks: u32,
    /// Brewing: the steps from a water bottle, `u32::MAX` when unknown.
    pub steps: u32,
    /// The output is only drawn: "show recipes" doesn't find it (the grindstone).
    pub render_only_output: bool,
    /// Anvil: the cost of each output, when it varies (enchanted books).
    pub costs: Vec<u32>,
    /// Smithing: the addition is also linked to the output for armor trims.
    pub smithing_trim: bool,
}

impl Recipe {
    pub fn category(&self) -> Category {
        self.category.unwrap_or(Category::Crafting)
    }

    /// JEI's focus link (`IRecipeLayoutBuilder.createFocusLink`, as the anvil
    /// and the grindstone set it): the slots whose alternatives go together
    /// index by index (a book and the item it enchants, an enchanted item and
    /// what the grindstone gives back), limited together to the alternatives
    /// that hold `focus` (`FocusLink.getVisibleIngredientIndexes`).
    pub fn focus_link(&self, focus: Option<u32>) -> FocusLink {
        let mut link = FocusLink::default();
        if self.category == Some(Category::Smithing) {
            let output = &self.outputs[0];
            link.inputs = if self.smithing_trim {
                vec![1, 2]
            } else {
                vec![1]
            };
            link.output = true;
            if let Some(focus) = focus {
                link.indexes = (0..output.len())
                    .filter(|&i| {
                        output[i].id == focus
                            || link
                                .inputs
                                .iter()
                                .any(|&slot| self.inputs[slot][i].id == focus)
                    })
                    .collect();
            }
            return link;
        }
        if !matches!(self.category, Some(Category::Anvil | Category::Grindstone)) {
            return link;
        }
        let empty: Vec<Stack> = Vec::new();
        let input = |i: usize| self.inputs.get(i).unwrap_or(&empty);
        let output = self.outputs.first().unwrap_or(&empty);
        let n = output.len();
        // JEI links the slots that have as many alternatives as the output
        // when the other one has a single stack (an empty slot here is JEI's
        // list of empty stacks, as long as the others).
        let (left, right) = (input(0).len(), input(1).len());
        let fits = |len: usize| len == n || len == 0;
        let linked: Vec<usize> = match (fits(left), fits(right)) {
            (true, true) => vec![0, 1],
            (true, false) if right == 1 => vec![0],
            (false, true) if left == 1 => vec![1],
            _ => Vec::new(),
        };
        let linked: Vec<usize> = linked
            .into_iter()
            .filter(|&i| !input(i).is_empty())
            .collect();
        if n < 2 || linked.is_empty() {
            return link;
        }
        if let Some(f) = focus {
            link.indexes = (0..n)
                .filter(|&k| output[k].id == f || linked.iter().any(|&i| input(i)[k].id == f))
                .collect();
        }
        link.inputs = linked;
        link.output = true;
        link
    }
}

/// The slots of a recipe that show the same alternative, and the alternatives
/// the focus limits them to (none: all, cycling together).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FocusLink {
    pub inputs: Vec<usize>,
    pub output: bool,
    pub indexes: Vec<usize>,
}

impl FocusLink {
    /// The index of the alternative the linked slots show now, of `len`.
    pub fn index(&self, len: usize, millis: u64) -> usize {
        if self.indexes.is_empty() {
            cycle(len, millis, 0)
        } else {
            self.indexes[cycle(self.indexes.len(), millis, 0)]
        }
    }

    fn limit(&self, stacks: &[Stack]) -> Vec<Stack> {
        if self.indexes.is_empty() {
            return stacks.to_vec();
        }
        self.indexes
            .iter()
            .filter_map(|&k| stacks.get(k).copied())
            .collect()
    }

    /// Input slot `i`'s stacks as shown.
    pub fn input(&self, r: &Recipe, i: usize) -> Vec<Stack> {
        let stacks = r.inputs.get(i).map_or(&[][..], Vec::as_slice);
        if self.inputs.contains(&i) {
            self.limit(stacks)
        } else {
            stacks.to_vec()
        }
    }

    /// The output slot's stacks as shown.
    pub fn output(&self, r: &Recipe) -> Vec<Stack> {
        let stacks = r.outputs.first().map_or(&[][..], Vec::as_slice);
        if self.output {
            self.limit(stacks)
        } else {
            stacks.to_vec()
        }
    }
}

/// What the recipes screen shows: an ingredient's recipes or uses, or a
/// whole category (a catalyst's tab, or a tab of all its recipes).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Lookup {
    Recipes(u32),
    Uses(u32),
    Category(Category),
}

impl Lookup {
    pub fn focus(self) -> Option<u32> {
        match self {
            Lookup::Recipes(id) | Lookup::Uses(id) => Some(id),
            Lookup::Category(_) => None,
        }
    }
}

/// Which recipes make and use each ingredient, and each category's.
#[derive(Clone, Debug, Default)]
pub struct Index {
    pub recipes: Vec<Recipe>,
    by_output: HashMap<u32, Vec<usize>>,
    by_input: HashMap<u32, Vec<usize>>,
    aliases: HashMap<u32, u32>,
    by_category: HashMap<Category, Vec<usize>>,
    /// The ingredient ids of each category's catalysts.
    catalysts: HashMap<Category, Vec<u32>>,
}

impl Index {
    /// `catalysts` maps an item id (`minecraft:furnace`) to its ingredient.
    pub fn new(recipes: Vec<Recipe>, catalyst: impl Fn(&str) -> Option<u32>) -> Index {
        let mut index = Index::default();
        for (i, r) in recipes.iter().enumerate() {
            let mut seen_out = Vec::new();
            let outputs = if r.render_only_output {
                &[][..]
            } else {
                r.outputs.as_slice()
            };
            for s in outputs.iter().flatten() {
                if !seen_out.contains(&s.id) {
                    seen_out.push(s.id);
                    index.by_output.entry(s.id).or_default().push(i);
                }
            }
            let mut seen_in = Vec::new();
            for s in r.inputs.iter().flatten() {
                if !seen_in.contains(&s.id) {
                    seen_in.push(s.id);
                    index.by_input.entry(s.id).or_default().push(i);
                }
            }
            index.by_category.entry(r.category()).or_default().push(i);
        }
        for c in Category::ALL {
            let ids: Vec<u32> = c.catalysts().iter().filter_map(|id| catalyst(id)).collect();
            index.catalysts.insert(c, ids);
        }
        index.recipes = recipes;
        index
    }
    pub fn catalysts(&self, c: Category) -> &[u32] {
        self.catalysts.get(&c).map_or(&[], Vec::as_slice)
    }
    pub fn of_category(&self, c: Category) -> &[usize] {
        self.by_category.get(&c).map_or(&[], Vec::as_slice)
    }
    pub fn set_catalysts(&mut self, category: Category, items: Vec<u32>) {
        self.catalysts.insert(category, items);
    }
    pub fn add_aliases(&mut self, aliases: HashMap<u32, u32>) {
        for map in [&mut self.by_input, &mut self.by_output] {
            for (&variant, &base) in &aliases {
                if let Some(found) = map.get(&variant).cloned() {
                    map.entry(base).or_default().extend(found);
                }
            }
            for ids in map.values_mut() {
                ids.sort_unstable();
                ids.dedup();
            }
        }
        self.aliases = aliases;
    }
    pub fn base_ingredient(&self, id: u32) -> u32 {
        self.aliases.get(&id).copied().unwrap_or(id)
    }
    /// The tabs `lookup` shows: each category with its recipes, in JEI's
    /// order; uses of a catalyst start with its categories' every recipe.
    pub fn lookup(&self, lookup: Lookup) -> Vec<(Category, Vec<usize>)> {
        let mut tabs: Vec<(Category, Vec<usize>)> = Vec::new();
        let add = |c: Category, i: usize, tabs: &mut Vec<(Category, Vec<usize>)>| match tabs
            .iter_mut()
            .find(|(t, _)| *t == c)
        {
            Some((_, list)) => {
                if !list.contains(&i) {
                    list.push(i);
                }
            }
            None => tabs.push((c, vec![i])),
        };
        match lookup {
            Lookup::Recipes(id) => {
                let base = self.base_ingredient(id);
                for &i in self.by_output.get(&base).map_or(&[][..], Vec::as_slice) {
                    add(self.recipes[i].category(), i, &mut tabs);
                }
            }
            Lookup::Uses(id) => {
                let id = self.base_ingredient(id);
                for &c in self.by_category.keys() {
                    if self.catalysts(c).contains(&id) {
                        for &i in self.of_category(c) {
                            add(c, i, &mut tabs);
                        }
                    }
                }
                for &i in self.by_input.get(&id).map_or(&[][..], Vec::as_slice) {
                    add(self.recipes[i].category(), i, &mut tabs);
                }
            }
            // "Show all recipes": every category, this one selected.
            Lookup::Category(_) => {
                for &c in self.by_category.keys() {
                    for &i in self.of_category(c) {
                        add(c, i, &mut tabs);
                    }
                }
            }
        }
        tabs.sort_by_key(|(c, _)| c.index());
        tabs
    }
}

// ---- the recipes screen's state ------------------------------------------------

/// The recipes screen: what it shows, the tab and the page, the lookups
/// before it (Backspace goes back) and the ones left behind by going back
/// (the forward key returns to them).
#[derive(Clone, Debug, Default)]
pub struct Screen {
    pub lookup: Option<Lookup>,
    pub tabs: Vec<(Category, Vec<usize>)>,
    pub tab: usize,
    pub page: usize,
    pub history: Vec<(Lookup, Category, usize)>,
    pub forward: Vec<(Lookup, Category, usize)>,
}

impl Screen {
    pub fn is_open(&self) -> bool {
        self.lookup.is_some()
    }
    /// The lookup, its category and page: what the history keeps.
    fn current(&self) -> Option<(Lookup, Category, usize)> {
        let (category, _) = self.tabs.get(self.tab)?;
        Some((self.lookup?, *category, self.page))
    }
    /// Shows `lookup`; false (and nothing changes) when it has no recipes.
    /// The screen open before goes on the history, and a changed lookup drops
    /// the forward history, as a browser does.
    pub fn open(&mut self, index: &Index, lookup: Lookup) -> bool {
        let tabs = index.lookup(lookup);
        if tabs.is_empty() {
            return false;
        }
        if self.lookup == Some(lookup) {
            return true;
        }
        if let Some(current) = self.current() {
            self.history.push(current);
        }
        self.forward.clear();
        self.lookup = Some(lookup);
        self.tab = match lookup {
            Lookup::Category(c) => tabs.iter().position(|(t, _)| *t == c).unwrap_or(0),
            _ => 0,
        };
        self.tabs = tabs;
        self.page = 0;
        true
    }
    /// The lookup before: false when there was none (the screen closes).
    pub fn back(&mut self, index: &Index) -> bool {
        while let Some((lookup, category, page)) = self.history.pop() {
            let tabs = index.lookup(lookup);
            if tabs.is_empty() {
                continue;
            }
            let current = self.current();
            self.tab = tabs.iter().position(|(c, _)| *c == category).unwrap_or(0);
            self.tabs = tabs;
            self.lookup = Some(lookup);
            self.page = page;
            if let Some(current) = current {
                self.forward.push(current);
            }
            return true;
        }
        false
    }
    /// The lookup a `back` left behind: false when there is none.
    pub fn advance(&mut self, index: &Index) -> bool {
        while let Some((lookup, category, page)) = self.forward.pop() {
            let tabs = index.lookup(lookup);
            if tabs.is_empty() {
                continue;
            }
            let current = self.current();
            self.tab = tabs.iter().position(|(c, _)| *c == category).unwrap_or(0);
            self.tabs = tabs;
            self.lookup = Some(lookup);
            self.page = page;
            if let Some(current) = current {
                self.history.push(current);
            }
            return true;
        }
        false
    }
    /// Whether `advance` would go anywhere.
    pub fn can_advance(&self) -> bool {
        !self.forward.is_empty()
    }
    pub fn close(&mut self) {
        *self = Screen::default();
    }
    pub fn category(&self) -> Option<Category> {
        self.tabs.get(self.tab).map(|(c, _)| *c)
    }
    pub fn recipes(&self) -> &[usize] {
        self.tabs.get(self.tab).map_or(&[], |(_, r)| r.as_slice())
    }
    pub fn select_tab(&mut self, tab: usize) {
        if tab < self.tabs.len() && tab != self.tab {
            self.tab = tab;
            self.page = 0;
        }
    }
    pub fn turn_tab(&mut self, delta: i32) {
        let tab = turn(self.tab, delta, self.tabs.len());
        self.select_tab(tab);
    }
    pub fn turn_page(&mut self, delta: i32, per_page: usize) {
        self.page = turn(self.page, delta, pages(self.recipes().len(), per_page));
    }
}

// ---- settings ----------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    /// The ingredient list beside container screens (Ctrl+O).
    pub overlay: bool,
    /// Clicks on the list give the item (creative, or `/give` where cheats
    /// are allowed).
    pub cheat: bool,
    pub bookmarks: bool,
    /// New bookmarks go first.
    pub bookmarks_front: bool,
    /// The mod's name at the foot of item tooltips, blue and italic.
    pub mod_name: bool,
    /// The search box sits in the middle of the screen's foot.
    pub center_search: bool,
    /// The tag (#) and list badges on recipe slots with several items.
    pub badges: bool,
    /// How each prefixed source takes part in a search (JEI's Search >
    /// Matching): `@` mod name, `$` tag, `#` tooltip, `&` id, `%` creative tab.
    pub search_mod_name: Mode,
    pub search_tag: Mode,
    pub search_tooltip: Mode,
    pub search_identifier: Mode,
    pub search_creative_tab: Mode,
    /// JEI's "Hide ingredients when not searching": the list stays empty until
    /// the search box has text.
    pub hide_when_not_searching: bool,
    /// How the item list is ordered.
    pub sort: Sort,
    /// Whether an item's tags get a line in its tooltip.
    pub tooltip_tags: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let m = Modes::default();
        Settings {
            overlay: true,
            cheat: false,
            bookmarks: true,
            bookmarks_front: false,
            mod_name: true,
            center_search: false,
            badges: true,
            search_mod_name: m.mod_name,
            search_tag: m.tag,
            search_tooltip: m.tooltip,
            search_identifier: m.identifier,
            search_creative_tab: m.creative_tab,
            hide_when_not_searching: false,
            sort: Sort::Creative,
            tooltip_tags: false,
        }
    }
}

impl Settings {
    /// The switches of the mod's settings page.
    pub const KEYS: [&'static str; 10] = [
        "overlay",
        "cheat",
        "bookmarks",
        "bookmarks_front",
        "mod_name",
        "tooltip_search",
        "center_search",
        "badges",
        "hide_when_not_searching",
        "tooltip_tags",
    ];
    /// The search modes' keys in the settings file.
    pub const MODE_KEYS: [&'static str; 5] = [
        "search_mod_name",
        "search_tag",
        "search_tooltip",
        "search_identifier",
        "search_creative_tab",
    ];
    /// Reads the settings, `get` giving one key's stored value.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Settings {
        let d = Settings::default();
        let flag = |key: &str, default: bool| match get(key).as_deref().map(str::trim) {
            Some("true") => true,
            Some("false") => false,
            _ => default,
        };
        let mut s = Settings {
            overlay: flag("overlay", d.overlay),
            cheat: flag("cheat", d.cheat),
            bookmarks: flag("bookmarks", d.bookmarks),
            bookmarks_front: flag("bookmarks_front", d.bookmarks_front),
            mod_name: flag("mod_name", d.mod_name),
            center_search: flag("center_search", d.center_search),
            badges: flag("badges", d.badges),
            hide_when_not_searching: flag("hide_when_not_searching", d.hide_when_not_searching),
            tooltip_tags: flag("tooltip_tags", d.tooltip_tags),
            sort: get("sort")
                .as_deref()
                .and_then(Sort::parse)
                .unwrap_or(d.sort),
            ..d
        };
        // 1.0.0 kept the tooltip's mode as an on/off "tooltip_search".
        s.set(
            "tooltip_search",
            flag("tooltip_search", d.search_tooltip == Mode::Enabled),
        );
        for key in Settings::MODE_KEYS {
            if let Some(mode) = get(key).as_deref().and_then(Mode::parse) {
                s.set_mode(key, mode);
            }
        }
        s
    }
    pub fn get(&self, key: &str) -> bool {
        match key {
            "overlay" => self.overlay,
            "cheat" => self.cheat,
            "bookmarks" => self.bookmarks,
            "bookmarks_front" => self.bookmarks_front,
            "mod_name" => self.mod_name,
            "tooltip_search" => self.search_tooltip == Mode::Enabled,
            "center_search" => self.center_search,
            "badges" => self.badges,
            "hide_when_not_searching" => self.hide_when_not_searching,
            "tooltip_tags" => self.tooltip_tags,
            _ => false,
        }
    }
    pub fn set(&mut self, key: &str, on: bool) {
        match key {
            "overlay" => self.overlay = on,
            "cheat" => self.cheat = on,
            "bookmarks" => self.bookmarks = on,
            "bookmarks_front" => self.bookmarks_front = on,
            "mod_name" => self.mod_name = on,
            "tooltip_search" => {
                self.search_tooltip = if on {
                    Mode::Enabled
                } else {
                    Mode::RequirePrefix
                }
            }
            "center_search" => self.center_search = on,
            "badges" => self.badges = on,
            "hide_when_not_searching" => self.hide_when_not_searching = on,
            "tooltip_tags" => self.tooltip_tags = on,
            _ => {}
        }
    }
    /// A search source's mode, by its key in `MODE_KEYS`.
    pub fn mode(&self, key: &str) -> Mode {
        match key {
            "search_mod_name" => self.search_mod_name,
            "search_tag" => self.search_tag,
            "search_tooltip" => self.search_tooltip,
            "search_identifier" => self.search_identifier,
            _ => self.search_creative_tab,
        }
    }
    pub fn set_mode(&mut self, key: &str, mode: Mode) {
        match key {
            "search_mod_name" => self.search_mod_name = mode,
            "search_tag" => self.search_tag = mode,
            "search_tooltip" => self.search_tooltip = mode,
            "search_identifier" => self.search_identifier = mode,
            "search_creative_tab" => self.search_creative_tab = mode,
            _ => {}
        }
    }
    /// Every stored key with its value as the settings file keeps it.
    pub fn stored(&self) -> Vec<(&'static str, &'static str)> {
        let word = |on: bool| if on { "true" } else { "false" };
        let mut out: Vec<(&'static str, &'static str)> = Settings::KEYS
            .iter()
            .map(|&k| (k, word(self.get(k))))
            .collect();
        out.extend(
            Settings::MODE_KEYS
                .iter()
                .map(|&k| (k, self.mode(k).name())),
        );
        out.push(("sort", self.sort.name()));
        out
    }
    pub fn modes(&self) -> Modes {
        Modes {
            mod_name: self.search_mod_name,
            tooltip: self.search_tooltip,
            tag: self.search_tag,
            creative_tab: self.search_creative_tab,
            identifier: self.search_identifier,
            ..Modes::default()
        }
    }
}

/// The menu type of the station whose screen takes this category's recipes
/// (JEI's transfer handlers); `None` for a category no menu shows.
pub fn station_menu(category: Category) -> Option<&'static str> {
    use Category::*;
    Some(match category {
        Crafting => "minecraft:crafting",
        Smelting | SmeltingFuel => "minecraft:furnace",
        Smoking | SmokingFuel => "minecraft:smoker",
        Blasting | BlastingFuel => "minecraft:blast_furnace",
        Stonecutting => "minecraft:stonecutter",
        Smithing => "minecraft:smithing",
        Anvil => "minecraft:anvil",
        Grindstone => "minecraft:grindstone",
        Brewing => "minecraft:brewing_stand",
        Campfire | Compostable | Machine(_) => return None,
    })
}

/// Whether the recipe's items are quick-moved into the open station rather
/// than transferred by recipe id. Crafting keeps the game's own transfer; a
/// campfire and a composter have no screen to move items in.
pub fn transfers_into_station(category: Category) -> bool {
    !matches!(
        category,
        Category::Crafting | Category::Campfire | Category::Compostable | Category::Machine(_)
    )
}

// ---- recipe makers ---------------------------------------------------------------------

/// Where input `i` of a `width` x `height` recipe goes in the 3x3 grid
/// (`CraftingGridHelper.getCraftingIndex`): narrow and short recipes sit in
/// the middle column or row.
pub fn crafting_index(i: usize, width: u32, height: u32) -> usize {
    if width == 1 {
        if height >= 2 { i * 3 + 1 } else { 4 }
    } else if height == 1 {
        i + 3
    } else if width == 2 {
        i + i / 2
    } else if height == 2 {
        i + 3
    } else {
        i
    }
}

/// A crafting recipe's inputs laid on the 3x3 grid, with the grid size used:
/// shaped by its own size, shapeless in the smallest square that holds them.
pub fn crafting_grid(
    inputs: Vec<Vec<Stack>>,
    width: u32,
    height: u32,
    shapeless: bool,
) -> (Vec<Vec<Stack>>, u32, u32) {
    let (w, h) = if shapeless || width == 0 || height == 0 {
        let n = inputs.len();
        let side = if n > 4 {
            3
        } else if n > 1 {
            2
        } else {
            1
        };
        (side, side)
    } else {
        (width.min(3), height.min(3))
    };
    let mut grid = vec![Vec::new(); 9];
    for (i, slot) in inputs.into_iter().enumerate() {
        let at = crafting_index(i, w, h);
        if let Some(cell) = grid.get_mut(at) {
            *cell = slot;
        }
    }
    (grid, w, h)
}

/// The damage left when two worn items of `max` durability are combined:
/// their durability added with a bonus of `bonus_percent` of `max` (12 on an
/// anvil, `AnvilMenu.createResult`; 5 on a grindstone, `mergeItems`).
pub fn combined_damage(max: u32, a: u32, b: u32, bonus_percent: u32) -> u32 {
    let left = (max - a.min(max)) + (max - b.min(max)) + max * bonus_percent / 100;
    max.saturating_sub(left)
}

/// The chance vanilla's named compost providers add a layer
/// (`context_int_provider/compostable/*`: `ComposterBlock.COMPOSTABLES`).
pub fn compost_chance_named(name: &str) -> Option<f32> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    Some(match name.strip_prefix("compostable/")? {
        "low" => 0.3,
        "low_medium" => 0.5,
        "medium" => 0.65,
        "high" => 0.85,
        "always_add_one" => 1.0,
        _ => return None,
    })
}

// ---- keys and labels ------------------------------------------------------------------

/// One key the mod registers on Options > Controls (JEI's `KeyBindings`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    /// The id within the mod, also the settings file's name for it.
    pub id: &'static str,
    /// The translation key Controls shows (`key.jei.showRecipe`).
    pub label: &'static str,
    /// The declared default key (`key.keyboard.unknown` for unbound).
    pub key: &'static str,
    /// The modifiers the default holds, in GLFW's encoding (shift 1, control 2).
    pub modifiers: u32,
}

/// The mod's keys, in JEI's order and with its defaults: most act in a GUI,
/// the recipe ones only while the recipe screen is open.
pub const KEYS: [Key; 24] = [
    Key {
        id: "show_recipe",
        label: "key.jei.showRecipe",
        key: "key.keyboard.r",
        modifiers: 0,
    },
    Key {
        id: "show_uses",
        label: "key.jei.showUses",
        key: "key.keyboard.u",
        modifiers: 0,
    },
    Key {
        id: "bookmark",
        label: "key.jei.bookmark",
        key: "key.keyboard.a",
        modifiers: 0,
    },
    Key {
        id: "recipe_back",
        label: "key.jei.recipeBack",
        key: "key.keyboard.backspace",
        modifiers: 0,
    },
    Key {
        id: "recipe_forward",
        label: "key.jei.recipeForward",
        key: "key.keyboard.unknown",
        modifiers: 0,
    },
    Key {
        id: "previous_category",
        label: "key.jei.previousCategory",
        key: "key.keyboard.page.up",
        modifiers: 1,
    },
    Key {
        id: "next_category",
        label: "key.jei.nextCategory",
        key: "key.keyboard.page.down",
        modifiers: 1,
    },
    Key {
        id: "previous_page",
        label: "key.jei.previousPage",
        key: "key.keyboard.page.up",
        modifiers: 0,
    },
    Key {
        id: "next_page",
        label: "key.jei.nextPage",
        key: "key.keyboard.page.down",
        modifiers: 0,
    },
    Key {
        id: "previous_recipe_page",
        label: "key.jei.previousRecipePage",
        key: "key.keyboard.page.up",
        modifiers: 0,
    },
    Key {
        id: "next_recipe_page",
        label: "key.jei.nextRecipePage",
        key: "key.keyboard.page.down",
        modifiers: 0,
    },
    Key {
        id: "toggle_overlay",
        label: "key.jei.toggleOverlay",
        key: "key.keyboard.o",
        modifiers: 2,
    },
    Key {
        id: "focus_search",
        label: "key.jei.focusSearch",
        key: "key.keyboard.f",
        modifiers: 2,
    },
    Key {
        id: "copy_recipe_id",
        label: "key.jei.copy.recipe.id",
        key: "key.keyboard.unknown",
        modifiers: 0,
    },
    Key {
        id: "toggle_cheat",
        label: "key.jei.toggleCheatMode",
        key: "key.keyboard.unknown",
        modifiers: 0,
    },
    Key {
        id: "toggle_bookmarks",
        label: "key.jei.toggleBookmarkOverlay",
        key: "key.keyboard.unknown",
        modifiers: 0,
    },
    // JEI's remaining cheat keys and its edit mode: unbound, as JEI leaves them.
    Key {
        id: "cheat_one_item_2",
        label: "key.jei.cheatOneItem2",
        key: "key.keyboard.unknown",
        modifiers: 0,
    },
    Key {
        id: "cheat_item_stack_2",
        label: "key.jei.cheatItemStack2",
        key: "key.keyboard.unknown",
        modifiers: 0,
    },
    Key {
        id: "toggle_edit_mode",
        label: "key.jei.toggleEditMode",
        key: "key.keyboard.unknown",
        modifiers: 0,
    },
    Key {
        id: "previous_search",
        label: "key.jei.previousSearch",
        key: "key.keyboard.up",
        modifiers: 4,
    },
    Key {
        id: "next_search",
        label: "key.jei.nextSearch",
        key: "key.keyboard.down",
        modifiers: 4,
    },
    Key {
        id: "pause_recipe_cycling",
        label: "key.jei.pauseRecipeCycling",
        key: "key.keyboard.left.shift",
        modifiers: 0,
    },
    /// JEI's `toggleHideIngredient`: Ctrl and the left mouse button. A binding
    /// on a mouse button is what Controls offers for it, and the game hands it
    /// to the mod as a key.
    Key {
        id: "toggle_hide_ingredient",
        label: "key.jei.toggleHideIngredient",
        key: "key.mouse.left",
        modifiers: 2,
    },
    /// JEI's `toggleWildcardHideIngredient`: Ctrl and the right mouse button.
    Key {
        id: "toggle_wildcard_hide_ingredient",
        label: "key.jei.toggleWildcardHideIngredient",
        key: "key.mouse.right",
        modifiers: 2,
    },
];

/// The declared key with its default, for a key the game did not answer.
pub fn declared_key(id: &str) -> Option<Key> {
    KEYS.iter().find(|key| key.id == id).copied()
}

/// A label in English or Russian (JEI's `en_us` and `ru_ru`; the mod's own
/// settings where JEI has none).
pub fn tr(ru: bool, key: &str) -> &'static str {
    let (en, ru_text) = match key {
        "description" => (
            "Item and recipe viewer: every item beside container screens, its recipes and uses.",
            "ÃÅ¸Ã‘â‚¬ÃÂ¾Ã‘ÂÃÂ¼ÃÂ¾Ã‘â€šÃ‘â‚¬ ÃÂ¿Ã‘â‚¬ÃÂµÃÂ´ÃÂ¼ÃÂµÃ‘â€šÃÂ¾ÃÂ² ÃÂ¸ Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€šÃÂ¾ÃÂ²: ÃÂ²Ã‘ÂÃÂµ ÃÂ¿Ã‘â‚¬ÃÂµÃÂ´ÃÂ¼ÃÂµÃ‘â€šÃ‘â€¹ Ã‘â‚¬Ã‘ÂÃÂ´ÃÂ¾ÃÂ¼ Ã‘Â ÃÂ¸ÃÂ½ÃÂ²ÃÂµÃÂ½Ã‘â€šÃÂ°Ã‘â‚¬Ã‘â€˜ÃÂ¼, ÃÂ¸Ã‘â€¦ Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€šÃ‘â€¹ ÃÂ¸ ÃÂ¿Ã‘â‚¬ÃÂ¸ÃÂ¼ÃÂµÃÂ½ÃÂµÃÂ½ÃÂ¸ÃÂµ.",
        ),
        "modmenu_configure" => ("Configure...", "ÃÂÃÂ°Ã‘ÂÃ‘â€šÃ‘â‚¬ÃÂ¾ÃÂ¹ÃÂºÃÂ¸..."),
        "on" => ("ON", "Ãâ€™ÃÅ¡Ãâ€º"),
        "off" => ("OFF", "Ãâ€™ÃÂ«ÃÅ¡Ãâ€º"),
        "overlay" => (
            "Ingredient list",
            "ÃÂ¡ÃÂ¿ÃÂ¸Ã‘ÂÃÂ¾ÃÂº ÃÂ¸ÃÂ½ÃÂ³Ã‘â‚¬ÃÂµÃÂ´ÃÂ¸ÃÂµÃÂ½Ã‘â€šÃÂ¾ÃÂ²",
        ),
        "cheat" => (
            "Cheat mode",
            "ÃÂ ÃÂµÃÂ¶ÃÂ¸ÃÂ¼ ÃÂ¶Ã‘Æ’ÃÂ»Ã‘Å’ÃÂ½ÃÂ¸Ã‘â€¡ÃÂµÃ‘ÂÃ‘â€šÃÂ²ÃÂ°",
        ),
        "bookmarks" => ("Bookmarks", "Ãâ€”ÃÂ°ÃÂºÃÂ»ÃÂ°ÃÂ´ÃÂºÃÂ¸"),
        "bookmarks_front" => (
            "Add new bookmarks to the front",
            "ÃÂÃÂ¾ÃÂ²Ã‘â€¹ÃÂµ ÃÂ·ÃÂ°ÃÂºÃÂ»ÃÂ°ÃÂ´ÃÂºÃÂ¸ ÃÂ² ÃÂ½ÃÂ°Ã‘â€¡ÃÂ°ÃÂ»ÃÂ¾",
        ),
        "mod_name" => (
            "Mod name in tooltips",
            "ÃÂÃÂ°ÃÂ·ÃÂ²ÃÂ°ÃÂ½ÃÂ¸ÃÂµ ÃÂ¼ÃÂ¾ÃÂ´ÃÂ° ÃÂ² ÃÂ¿ÃÂ¾ÃÂ´Ã‘ÂÃÂºÃÂ°ÃÂ·ÃÂºÃÂ°Ã‘â€¦",
        ),
        "tooltip_search" => (
            "Search tooltips",
            "ÃÅ¸ÃÂ¾ÃÂ¸Ã‘ÂÃÂº ÃÂ¿ÃÂ¾ ÃÂ¿ÃÂ¾ÃÂ´Ã‘ÂÃÂºÃÂ°ÃÂ·ÃÂºÃÂ°ÃÂ¼",
        ),
        "center_search" => (
            "Search bar in the middle",
            "ÃÂ¡Ã‘â€šÃ‘â‚¬ÃÂ¾ÃÂºÃÂ° ÃÂ¿ÃÂ¾ÃÂ¸Ã‘ÂÃÂºÃÂ° ÃÂ¿ÃÂ¾ Ã‘â€ ÃÂµÃÂ½Ã‘â€šÃ‘â‚¬Ã‘Æ’",
        ),
        "clear_bookmarks" => (
            "Clear bookmarks",
            "ÃÅ¾Ã‘â€¡ÃÂ¸Ã‘ÂÃ‘â€šÃÂ¸Ã‘â€šÃ‘Å’ ÃÂ·ÃÂ°ÃÂºÃÂ»ÃÂ°ÃÂ´ÃÂºÃÂ¸",
        ),
        "badges" => (
            "Tag badges (#) on recipe slots",
            "Ãâ€”ÃÂ½ÃÂ°Ã‘â€¡ÃÂºÃÂ¸ Ã‘â€šÃÂµÃÂ³ÃÂ¾ÃÂ² (#) ÃÂ½ÃÂ° Ã‘ÂÃÂ»ÃÂ¾Ã‘â€šÃÂ°Ã‘â€¦ Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€šÃÂ¾ÃÂ²",
        ),
        "key_show_recipe" => (
            "Show Recipe",
            "ÃÅ¸ÃÂ¾ÃÂºÃÂ°ÃÂ·ÃÂ°Ã‘â€šÃ‘Å’ Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€š",
        ),
        "key_show_uses" => (
            "Show Uses",
            "ÃÅ¸ÃÂ¾ÃÂºÃÂ°ÃÂ·ÃÂ°Ã‘â€šÃ‘Å’ ÃÂ¿Ã‘â‚¬ÃÂ¸ÃÂ¼ÃÂµÃÂ½ÃÂµÃÂ½ÃÂ¸ÃÂµ",
        ),
        "key_bookmark" => (
            "Add/Remove Bookmark",
            "Ãâ€ÃÂ¾ÃÂ±ÃÂ°ÃÂ²ÃÂ¸Ã‘â€šÃ‘Å’/Ã‘Æ’ÃÂ´ÃÂ°ÃÂ»ÃÂ¸Ã‘â€šÃ‘Å’ ÃÂ·ÃÂ°ÃÂºÃÂ»ÃÂ°ÃÂ´ÃÂºÃ‘Æ’",
        ),
        "key_recipe_back" => (
            "Show Previous Recipe Page",
            "ÃÅ¸Ã‘â‚¬ÃÂµÃÂ´Ã‘â€¹ÃÂ´Ã‘Æ’Ã‘â€°ÃÂ°Ã‘Â Ã‘ÂÃ‘â€šÃ‘â‚¬ÃÂ°ÃÂ½ÃÂ¸Ã‘â€ ÃÂ° Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€šÃÂ¾ÃÂ²",
        ),
        "key_toggle_overlay" => (
            "Show/Hide Item List (Ctrl+)",
            "ÃÅ¸ÃÂ¾ÃÂºÃÂ°ÃÂ·ÃÂ°Ã‘â€šÃ‘Å’/Ã‘ÂÃÂºÃ‘â‚¬Ã‘â€¹Ã‘â€šÃ‘Å’ Ã‘ÂÃÂ¿ÃÂ¸Ã‘ÂÃÂ¾ÃÂº (Ctrl+)",
        ),
        "key_focus_search" => (
            "Select Search Bar (Ctrl+)",
            "Ãâ€™Ã‘â€¹ÃÂ±Ã‘â‚¬ÃÂ°Ã‘â€šÃ‘Å’ Ã‘ÂÃ‘â€šÃ‘â‚¬ÃÂ¾ÃÂºÃ‘Æ’ ÃÂ¿ÃÂ¾ÃÂ¸Ã‘ÂÃÂºÃÂ° (Ctrl+)",
        ),
        "key_previous_page" => (
            "Show Previous Page",
            "ÃÅ¸Ã‘â‚¬ÃÂµÃÂ´Ã‘â€¹ÃÂ´Ã‘Æ’Ã‘â€°ÃÂ°Ã‘Â Ã‘ÂÃ‘â€šÃ‘â‚¬ÃÂ°ÃÂ½ÃÂ¸Ã‘â€ ÃÂ°",
        ),
        "key_next_page" => (
            "Show Next Page",
            "ÃÂ¡ÃÂ»ÃÂµÃÂ´Ã‘Æ’Ã‘Å½Ã‘â€°ÃÂ°Ã‘Â Ã‘ÂÃ‘â€šÃ‘â‚¬ÃÂ°ÃÂ½ÃÂ¸Ã‘â€ ÃÂ°",
        ),
        "key_toggle_cheat" => (
            "Toggle Cheat Mode",
            "ÃÂ ÃÂµÃÂ¶ÃÂ¸ÃÂ¼ ÃÂ¶Ã‘Æ’ÃÂ»Ã‘Å’ÃÂ½ÃÂ¸Ã‘â€¡ÃÂµÃ‘ÂÃ‘â€šÃÂ²ÃÂ°",
        ),
        "key_toggle_bookmarks" => (
            "Show/Hide Bookmarks",
            "ÃÅ¸ÃÂ¾ÃÂºÃÂ°ÃÂ·ÃÂ°Ã‘â€šÃ‘Å’/Ã‘ÂÃÂºÃ‘â‚¬Ã‘â€¹Ã‘â€šÃ‘Å’ ÃÂ·ÃÂ°ÃÂºÃÂ»ÃÂ°ÃÂ´ÃÂºÃÂ¸",
        ),
        "show_recipes" => (
            "Show all recipes",
            "ÃÅ¾Ã‘â€šÃÂ¾ÃÂ±Ã‘â‚¬ÃÂ°ÃÂ·ÃÂ¸Ã‘â€šÃ‘Å’ Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€šÃ‘â€¹",
        ),
        "show_all_hotkey" => (
            "CLICK to show all recipes.",
            "ÃÅ¡Ãâ€ºÃËœÃÅ¡ Ã¢â‚¬â€ ÃÂ¿ÃÂ¾ÃÂºÃÂ°ÃÂ·ÃÂ°Ã‘â€šÃ‘Å’ ÃÂ²Ã‘ÂÃÂµ Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€šÃ‘â€¹.",
        ),
        "transfer" => (
            "Move Items",
            "ÃÅ¸ÃÂµÃ‘â‚¬ÃÂµÃÂ¼ÃÂµÃ‘ÂÃ‘â€šÃÂ¸Ã‘â€šÃ‘Å’ ÃÂ¿Ã‘â‚¬ÃÂµÃÂ´ÃÂ¼ÃÂµÃ‘â€šÃ‘â€¹",
        ),
        "missing" => (
            "Missing Items",
            "ÃÅ¾Ã‘â€šÃ‘ÂÃ‘Æ’Ã‘â€šÃ‘ÂÃ‘â€šÃÂ²Ã‘Æ’Ã‘Å½Ã‘â€š ÃÂ¿Ã‘â‚¬ÃÂµÃÂ´ÃÂ¼ÃÂµÃ‘â€šÃ‘â€¹.",
        ),
        "no_room" => (
            "Inventory full",
            "ÃËœÃÂ½ÃÂ²ÃÂµÃÂ½Ã‘â€šÃÂ°Ã‘â‚¬Ã‘Å’ ÃÂ¿ÃÂ¾ÃÂ»ÃÂ¾ÃÂ½",
        ),
        "no_fit" => (
            "Recipe does not fit this menu",
            "ÃÂ ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€š ÃÂ½ÃÂµ ÃÂ¿ÃÂ¾ÃÂ´Ã‘â€¦ÃÂ¾ÃÂ´ÃÂ¸Ã‘â€š ÃÂº Ã‘ÂÃ‘â€šÃÂ¾ÃÂ¼Ã‘Æ’ ÃÂ¾ÃÂºÃÂ½Ã‘Æ’",
        ),
        "too_large" => (
            "Recipe is too large to fit in the player's inventory crafting grid.",
            "ÃÂ ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€š Ã‘ÂÃÂ»ÃÂ¸Ã‘Ë†ÃÂºÃÂ¾ÃÂ¼ ÃÂ±ÃÂ¾ÃÂ»Ã‘Å’Ã‘Ë†ÃÂ¾ÃÂ¹ ÃÂ´ÃÂ»Ã‘Â Ã‘ÂÃÂµÃ‘â€šÃÂºÃÂ¸ ÃÂºÃ‘â‚¬ÃÂ°Ã‘â€žÃ‘â€šÃÂ° ÃÂ² ÃÂ¸ÃÂ½ÃÂ²ÃÂµÃÂ½Ã‘â€šÃÂ°Ã‘â‚¬ÃÂµ.",
        ),
        "shapeless" => (
            "Shapeless Recipe",
            "Ãâ€˜ÃÂµÃ‘ÂÃ‘â€žÃÂ¾Ã‘â‚¬ÃÂ¼ÃÂµÃÂ½ÃÂ½Ã‘â€¹ÃÂ¹ Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€š",
        ),
        "config" => (
            "JEI Config",
            "ÃÅ¡ÃÂ¾ÃÂ½Ã‘â€žÃÂ¸ÃÂ³Ã‘Æ’Ã‘â‚¬ÃÂ°Ã‘â€ ÃÂ¸Ã‘Â JEI",
        ),
        "cheat_on" => (
            "Cheat mode enabled.",
            "Ãâ€ÃÂ¾Ã‘ÂÃ‘â€šÃ‘Æ’ÃÂ¿ÃÂ½Ã‘â€¹ÃÂ¹ Ã‘â‚¬ÃÂµÃÂ¶ÃÂ¸ÃÂ¼ ÃÂ¶Ã‘Æ’ÃÂ»Ã‘Å’ÃÂ½ÃÂ¸Ã‘â€¡ÃÂµÃ‘ÂÃ‘â€šÃÂ²ÃÂ°",
        ),
        "cheat_hint" => (
            "Press \"Ctrl + CLICK\" here to toggle it.",
            "Ctrl + ÃÅ¡Ãâ€ºÃËœÃÅ¡ Ã‘ÂÃ‘Å½ÃÂ´ÃÂ°, Ã‘â€¡Ã‘â€šÃÂ¾ÃÂ±Ã‘â€¹ ÃÂ²ÃÂºÃÂ»/ÃÂ²Ã‘â€¹ÃÂºÃÂ».",
        ),
        "overlay_off" => (
            "JEI overlays are hidden.",
            "ÃÂÃÂ°ÃÂ»ÃÂ¾ÃÂ¶ÃÂµÃÂ½ÃÂ¸Ã‘Â JEI ÃÂ¾Ã‘â€šÃÂºÃÂ»Ã‘Å½Ã‘â€¡ÃÂµÃÂ½Ã‘â€¹.",
        ),
        "overlay_off_fix" => (
            "Press \"Ctrl + O\" to show them again.",
            "ÃÂÃÂ°ÃÂ¶ÃÂ¼ÃÂ¸ \"Ctrl + O\", Ã‘â€¡Ã‘â€šÃÂ¾ÃÂ±Ã‘â€¹ ÃÂ¸Ã‘â€¦ ÃÂ²ÃÂºÃÂ»Ã‘Å½Ã‘â€¡ÃÂ¸Ã‘â€šÃ‘Å’.",
        ),
        "bookmarks_enable" => (
            "Show Bookmarks",
            "ÃÅ¸ÃÂ¾ÃÂºÃÂ°ÃÂ·ÃÂ°Ã‘â€šÃ‘Å’ ÃÂ·ÃÂ°ÃÂºÃÂ»ÃÂ°ÃÂ´ÃÂºÃÂ¸",
        ),
        "bookmarks_disable" => (
            "Hide Bookmarks",
            "ÃÂ¡ÃÂºÃ‘â‚¬Ã‘â€¹Ã‘â€šÃ‘Å’ ÃÂ·ÃÂ°ÃÂºÃÂ»ÃÂ°ÃÂ´ÃÂºÃÂ¸",
        ),
        "bookmarks_usage" => (
            "Hover over an ingredient and press \"A\" to bookmark it.",
            "ÃÂÃÂ°ÃÂ²ÃÂµÃÂ´ÃÂ¸ ÃÂºÃ‘Æ’Ã‘â‚¬Ã‘ÂÃÂ¾Ã‘â‚¬ÃÂ¾ÃÂ¼ ÃÂ½ÃÂ° ÃÂ¸ÃÂ½ÃÂ³Ã‘â‚¬ÃÂµÃÂ´ÃÂ¸ÃÂµÃÂ½Ã‘â€š ÃÂ¸ ÃÂ½ÃÂ°ÃÂ¶ÃÂ¼ÃÂ¸ \"A\", Ã‘â€¡Ã‘â€šÃÂ¾ÃÂ±Ã‘â€¹ ÃÂ´ÃÂ¾ÃÂ±ÃÂ°ÃÂ²ÃÂ¸Ã‘â€šÃ‘Å’ ÃÂµÃÂ³ÃÂ¾ ÃÂ² ÃÂ·ÃÂ°ÃÂºÃÂ»ÃÂ°ÃÂ´ÃÂºÃÂ¸.",
        ),
        "any_fuel" => (
            "Any Fuel",
            "Ãâ€ºÃ‘Å½ÃÂ±ÃÂ¾ÃÂµ Ã‘â€šÃÂ¾ÃÂ¿ÃÂ»ÃÂ¸ÃÂ²ÃÂ¾",
        ),
        "recipe_id" => ("Recipe ID: ", "ID Ã‘â‚¬ÃÂµÃ‘â€ ÃÂµÃÂ¿Ã‘â€šÃÂ°: "),
        _ => ("", ""),
    };
    if ru { ru_text } else { en }
}

/// A category's title (`gui.jei.category.*`); the anvil's and the smithing
/// table's are the game's own block names, which the glue looks up.
pub fn category_title(ru: bool, c: Category) -> &'static str {
    let (en, ru_text) = match c {
        Category::Machine(_) => ("", ""),
        Category::Crafting => ("Crafting", "ÃÂ¡ÃÂ¾ÃÂ·ÃÂ´ÃÂ°ÃÂ½ÃÂ¸ÃÂµ"),
        Category::Stonecutting => ("Stonecutting", "ÃÂ ÃÂµÃÂ·ÃÂºÃÂ° ÃÂºÃÂ°ÃÂ¼ÃÂ½Ã‘Â"),
        Category::Smelting => ("Smelting", "ÃÅ¸ÃÂ»ÃÂ°ÃÂ²ÃÂºÃÂ°"),
        Category::Smoking => ("Smoking", "ÃÅ¡ÃÂ¾ÃÂ¿Ã‘â€¡ÃÂµÃÂ½ÃÂ¸ÃÂµ"),
        Category::Blasting => ("Blasting", "Ãâ€Ã‘Æ’Ã‘â€šÃ‘Å’Ã‘â€˜"),
        Category::Campfire => (
            "Campfire Cooking",
            "ÃÅ¸Ã‘â‚¬ÃÂ¸ÃÂ³ÃÂ¾Ã‘â€šÃÂ¾ÃÂ²ÃÂ»ÃÂµÃÂ½ÃÂ¸ÃÂµ ÃÂ½ÃÂ° ÃÂºÃÂ¾Ã‘ÂÃ‘â€šÃ‘â‚¬ÃÂµ",
        ),
        Category::SmeltingFuel => (
            "Smelting Fuel",
            "ÃÂ¢ÃÂ¾ÃÂ¿ÃÂ»ÃÂ¸ÃÂ²ÃÂ¾ ÃÂ´ÃÂ»Ã‘Â ÃÂ¿ÃÂµÃ‘â‚¬ÃÂµÃÂ¿ÃÂ»ÃÂ°ÃÂ²ÃÂºÃÂ¸",
        ),
        Category::SmokingFuel => (
            "Smoking Fuel",
            "ÃÂ¢ÃÂ¾ÃÂ¿ÃÂ»ÃÂ¸ÃÂ²ÃÂ¾ ÃÂ´ÃÂ»Ã‘Â ÃÂºÃÂ¾ÃÂ¿Ã‘â€¡ÃÂµÃÂ½ÃÂ¸Ã‘Â",
        ),
        Category::BlastingFuel => (
            "Blasting Fuel",
            "ÃÂ¢ÃÂ¾ÃÂ¿ÃÂ»ÃÂ¸ÃÂ²ÃÂ¾ ÃÂ´ÃÂ»Ã‘Â ÃÂ¿ÃÂ»ÃÂ°ÃÂ²ÃÂºÃÂ¸",
        ),
        Category::Brewing => ("Brewing", "Ãâ€™ÃÂ°Ã‘â‚¬ÃÂºÃÂ°"),
        Category::Anvil => ("Anvil", "ÃÂÃÂ°ÃÂºÃÂ¾ÃÂ²ÃÂ°ÃÂ»Ã‘Å’ÃÂ½Ã‘Â"),
        Category::Grindstone => ("Grinding", "Ãâ€”ÃÂ°Ã‘â€šÃÂ¾Ã‘â€¡ÃÂºÃÂ°"),
        Category::Smithing => (
            "Smithing Table",
            "ÃÅ¡Ã‘Æ’ÃÂ·ÃÂ½ÃÂµÃ‘â€¡ÃÂ½Ã‘â€¹ÃÂ¹ Ã‘ÂÃ‘â€šÃÂ¾ÃÂ»",
        ),
        Category::Compostable => (
            "Composting",
            "Ãâ€˜ÃÂ¸ÃÂ¾Ã‘â‚¬ÃÂ°ÃÂ·ÃÂ»ÃÂ°ÃÂ³ÃÂ°ÃÂµÃÂ¼ÃÂ¾Ã‘ÂÃ‘â€šÃ‘Å’",
        ),
    };
    if ru { ru_text } else { en }
}

/// Java's `Float.toString` for the plain numbers JEI prints: `0.1`, `1.0`.
pub fn java_float(v: f32) -> String {
    let s = format!("{v}");
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("NaN") {
        s
    } else {
        format!("{s}.0")
    }
}

/// `gui.jei.category.smelting.time.seconds`: whole seconds, cut down.
pub fn cooking_time(ru: bool, ticks: u32) -> String {
    let s = ticks / 20;
    if ru {
        format!("{s} Ã‘ÂÃÂµÃÂºÃ‘Æ’ÃÂ½ÃÂ´")
    } else {
        format!("{s}s")
    }
}

/// `gui.jei.category.smelting.experience`.
pub fn experience(ru: bool, xp: f32) -> String {
    let xp = java_float(xp);
    if ru {
        format!("ÃÅ¾ÃÂ¿Ã‘â€¹Ã‘â€š: {xp}")
    } else {
        format!("{xp} XP")
    }
}

/// `gui.jei.category.fuel.smeltCount`: `ticks` of fuel smelt this many items
/// at `per_item` ticks an item (up to two decimals).
pub fn smelt_count(ru: bool, ticks: u32, per_item: u32) -> String {
    let count = f64::from(ticks) / f64::from(per_item.max(1));
    if count == 1.0 {
        return if ru {
            "ÃÅ¸ÃÂ»ÃÂ°ÃÂ²ÃÂ¸Ã‘â€š 1 ÃÂ¿Ã‘â‚¬ÃÂµÃÂ´ÃÂ¼ÃÂµÃ‘â€š"
        } else {
            "Smelts 1 item"
        }
        .into();
    }
    let text = format!("{count:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if ru {
        format!("ÃÅ¸ÃÂ»ÃÂ°ÃÂ²ÃÂ¸Ã‘â€š {text} ÃÂ¿Ã‘â‚¬ÃÂµÃÂ´ÃÂ¼ÃÂµÃ‘â€šÃÂ¾ÃÂ²")
    } else {
        format!("Smelts {text} items")
    }
}

/// `gui.jei.category.compostable.chance`.
pub fn compost_chance(ru: bool, chance: f32) -> String {
    let percent = (chance * 100.0).floor() as u32;
    if ru {
        format!("Ãâ€™ÃÂµÃ‘â‚¬ÃÂ¾Ã‘ÂÃ‘â€šÃÂ½ÃÂ¾Ã‘ÂÃ‘â€šÃ‘Å’: {percent}%")
    } else {
        format!("Chance: {percent}%")
    }
}

/// `gui.jei.category.grindstone.experience`: `least` to twice that.
pub fn grindstone_xp(ru: bool, least: u32) -> String {
    let most = least * 2;
    if ru {
        format!("ÃÅ¾Ã‘â€š {least} ÃÂ´ÃÂ¾ {most} ÃÂ¾ÃÂ¿Ã‘â€¹Ã‘â€šÃÂ°")
    } else {
        format!("{least} to {most} XP")
    }
}

/// `gui.jei.category.brewing.steps`.
pub fn brewing_steps_text(ru: bool, steps: u32) -> String {
    let n = if steps == u32::MAX {
        "?".to_owned()
    } else {
        steps.to_string()
    };
    if ru {
        format!("ÃÂ¨ÃÂ°ÃÂ³ÃÂ¸: {n}")
    } else {
        format!("Steps: {n}")
    }
}

/// JEI's brewing steps (`BrewingRecipeUtil`): the water bottle is 0, a potion
/// one more than the fewest steps of a potion brewed into it; a potion nothing
/// reaches is left out. `recipes` are (input potions, output potion).
pub fn brewing_steps(recipes: &[(Vec<u32>, u32)], water: Option<u32>) -> HashMap<u32, u32> {
    let mut steps: HashMap<u32, u32> = HashMap::new();
    if let Some(w) = water {
        steps.insert(w, 0);
    }
    loop {
        let mut changed = false;
        for (inputs, output) in recipes {
            let best = inputs.iter().filter_map(|i| steps.get(i)).min().copied();
            if let Some(b) = best {
                let s = b.saturating_add(1);
                if steps.get(output).is_none_or(|&o| s < o) {
                    steps.insert(*output, s);
                    changed = true;
                }
            }
        }
        if !changed {
            return steps;
        }
    }
}

// ---- formatting --------------------------------------------------------------------

/// A mod's display name from its id when it has no other: `minecraft` as
/// `Minecraft`, `my_mod` as `My Mod`.
pub fn mod_display_name(id: &str) -> String {
    id.split(['_', '-'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tokenizer's reading, as `(text, negate)` per group: the cases below
    /// are JEI's own `SearchTokenizerTest`.
    fn read(text: &str) -> Vec<Vec<(String, bool)>> {
        groups(text)
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .map(|word| (word.text, word.negate))
                    .collect()
            })
            .collect()
    }

    fn one(text: &str, negate: bool) -> Vec<(String, bool)> {
        vec![(text.to_owned(), negate)]
    }

    #[test]
    fn the_tokenizer_reads_jeis_search_syntax() {
        // simpleWords
        assert_eq!(
            read("iron sword"),
            vec![vec![
                ("iron".to_owned(), false),
                ("sword".to_owned(), false)
            ]]
        );
        // quotedPhrase, and an unpaired opening quote
        assert_eq!(read("\"iron sword\""), vec![one("iron sword", false)]);
        assert_eq!(read("\"iron sword"), vec![one("iron sword", false)]);
        // exclusion, and a quoted phrase behind it
        assert_eq!(read("-diamond"), vec![one("diamond", true)]);
        assert_eq!(read("-\"iron sword\""), vec![one("iron sword", true)]);
        // a dash inside quotes is text
        assert_eq!(read("\"-iron sword"), vec![one("-iron sword", false)]);
        assert_eq!(read("\"-iron sword\""), vec![one("-iron sword", false)]);
        // mixed
        assert_eq!(
            read("sword \"iron pick\" -wood"),
            vec![vec![
                ("sword".to_owned(), false),
                ("iron pick".to_owned(), false),
                ("wood".to_owned(), true)
            ]]
        );
        // nothing to search
        for empty in ["", "   ", "-   ", " \"  ", "\"\""] {
            assert!(read(empty).is_empty(), "{empty:?} has no word");
        }
        // escaped quotes inside and outside quotes
        assert_eq!(read("iron\\\"sword"), vec![one("iron\"sword", false)]);
        assert_eq!(
            read("\"the \\\"best\\\" sword\""),
            vec![one("the \"best\" sword", false)]
        );
        assert_eq!(
            read("-\"the \\\"best\\\" sword\""),
            vec![one("the \"best\" sword", true)]
        );
        // a prefix before the quote keeps the prefix
        assert_eq!(
            read("$\"tooltip says \\\"place\\\"\" -@\"mod \\\"name\\\"\""),
            vec![vec![
                ("$tooltip says \"place\"".to_owned(), false),
                ("@mod \"name\"".to_owned(), true)
            ]]
        );
        assert_eq!(
            read("%\"redstone blocks\""),
            vec![one("%redstone blocks", false)]
        );
        assert_eq!(
            read("-%\"redstone blocks\""),
            vec![one("%redstone blocks", true)]
        );
        // whitespace inside quotes stays, and is trimmed at the ends
        assert_eq!(
            read("\"  iron sword  \" -\"  gold ingot  \""),
            vec![vec![
                ("iron sword".to_owned(), false),
                ("gold ingot".to_owned(), true)
            ]]
        );
        assert_eq!(
            read("iron\t\"gold ingot\"\n-wood\r\n\"red\tstone\""),
            vec![vec![
                ("iron".to_owned(), false),
                ("gold ingot".to_owned(), false),
                ("wood".to_owned(), true),
                ("red\tstone".to_owned(), false)
            ]]
        );
        // `|` separates groups, but a quoted one keeps it
        assert_eq!(
            read("iron|wood"),
            vec![one("iron", false), one("wood", false)]
        );
        assert_eq!(read("\"a|b\""), vec![one("a|b", false)]);
    }

    fn item<'a>(
        name: &'a str,
        id: &'a str,
        tags: &'a [String],
        tooltip: Option<&'a str>,
    ) -> Searchable<'a> {
        Searchable {
            name,
            mod_name: "minecraft",
            mod_id: id.split(':').next().unwrap_or(""),
            id,
            tags,
            tabs: &[],
            tooltip,
        }
    }

    #[test]
    fn plain_words_must_all_be_in_the_name_or_tooltip() {
        let m = Modes::default();
        let tags = vec!["minecraft:logs".to_owned()];
        let log = item(
            "oak log",
            "minecraft:oak_log",
            &tags,
            Some("building blocks"),
        );
        assert!(Query::parse("oak", &m).matches(&log, &m));
        assert!(Query::parse("OAK LOG", &m).matches(&log, &m));
        assert!(Query::parse("log oak", &m).matches(&log, &m));
        assert!(!Query::parse("oak plank", &m).matches(&log, &m));
        // Tooltips are searched without the prefix by default.
        assert!(Query::parse("building", &m).matches(&log, &m));
        let m2 = Settings {
            search_tooltip: Mode::RequirePrefix,
            ..Settings::default()
        }
        .modes();
        assert!(!Query::parse("building", &m2).matches(&log, &m2));
        assert!(Query::parse("#building", &m2).matches(&log, &m2));
    }

    #[test]
    fn prefixes_exclusions_alternatives_and_quotes() {
        let m = Modes::default();
        let tags = vec!["minecraft:logs".to_owned()];
        let log = item("oak log", "minecraft:oak_log", &tags, None);
        let none: Vec<String> = Vec::new();
        let stone = item("stone", "minecraft:stone", &none, None);
        assert!(Query::parse("$logs", &m).matches(&log, &m));
        assert!(!Query::parse("$logs", &m).matches(&stone, &m));
        // Tags need their prefix.
        assert!(!Query::parse("logs", &m).matches(&stone, &m));
        assert!(Query::parse("@minecraft", &m).matches(&stone, &m));
        assert!(!Query::parse("@other", &m).matches(&stone, &m));
        assert!(Query::parse("-oak", &m).matches(&stone, &m));
        assert!(!Query::parse("-oak", &m).matches(&log, &m));
        assert!(Query::parse("stone | oak", &m).matches(&log, &m));
        assert!(Query::parse("stone|oak", &m).matches(&stone, &m));
        assert!(Query::parse("\"oak log\"", &m).matches(&log, &m));
        assert!(!Query::parse("\"log oak\"", &m).matches(&log, &m));
        assert!(!Query::parse("&oak_log", &m).matches(&log, &m));
        let with_identifier = Modes {
            identifier: Mode::RequirePrefix,
            ..m
        };
        assert!(Query::parse("&oak_log", &with_identifier).matches(&log, &with_identifier));
        // A lone prefix or dash is no word: everything shows.
        assert!(Query::parse("@", &with_identifier).is_empty());
        assert!(Query::parse("  ", &with_identifier).is_empty());
        assert!(Query::parse("-", &with_identifier).is_empty());
        // `^` (colour) is off: a plain character in the name.
        assert!(!Query::parse("^red", &with_identifier).matches(&stone, &with_identifier));
        assert!(Query::parse("#x", &m).needs_tooltips(&m));
        assert!(!Query::parse("@x", &m).needs_tooltips(&m));
    }

    #[test]
    fn pages_wrap_and_slots_cycle() {
        assert!(inside((5.0, 5.0), [0.0, 0.0, 10.0, 10.0]));
        assert!(!inside((10.0, 5.0), [0.0, 0.0, 10.0, 10.0]));
        assert_eq!(pages(0, 10), 1);
        assert_eq!(pages(21, 10), 3);
        assert_eq!(turn(0, -1, 3), 2);
        assert_eq!(turn(2, 1, 3), 0);
        assert_eq!(cycle(3, 2500, 0), 2);
        assert_eq!(cycle(3, 2500, 2), 1);
    }

    #[test]
    fn bookmarks_toggle_and_survive_a_round_trip() {
        let mut b = Bookmarks::default();
        assert!(b.toggle("minecraft:stone", false));
        assert!(b.toggle("minecraft:dirt", true));
        assert_eq!(b.keys, ["minecraft:dirt", "minecraft:stone"]);
        assert!(!b.toggle("minecraft:dirt", true));
        assert_eq!(b.keys, ["minecraft:stone"]);
        b.toggle(
            "minecraft:potion[minecraft:potion_contents={potion:\"minecraft:swiftness\"}]",
            false,
        );
        let again = Bookmarks::parse(&b.write());
        assert_eq!(again, b);
        assert_eq!(Bookmarks::parse("a\n\na\n# c\nb").keys, ["a", "b"]);
    }

    fn recipe(category: Category, inputs: &[u32], output: u32) -> Recipe {
        Recipe {
            category: Some(category),
            inputs: inputs.iter().map(|&i| vec![Stack::one(i)]).collect(),
            outputs: vec![vec![Stack::one(output)]],
            ..Recipe::default()
        }
    }

    #[test]
    fn lookups_group_by_category_and_catalysts_lead_uses() {
        // 1 log, 2 planks, 3 sticks, 4 crafting table, 5 furnace, 6 charcoal.
        let recipes = vec![
            recipe(Category::Crafting, &[1], 2),
            recipe(Category::Crafting, &[2, 2], 3),
            recipe(Category::Smelting, &[1], 6),
            recipe(Category::Crafting, &[2, 2, 2, 2], 4),
        ];
        let index = Index::new(recipes, |id| match id {
            "minecraft:crafting_table" => Some(4),
            "minecraft:furnace" => Some(5),
            _ => None,
        });
        let uses = index.lookup(Lookup::Uses(1));
        assert_eq!(
            uses,
            vec![(Category::Crafting, vec![0]), (Category::Smelting, vec![2])]
        );
        let table = index.lookup(Lookup::Uses(4));
        assert_eq!(table, vec![(Category::Crafting, vec![0, 1, 3])]);
        assert_eq!(
            index.lookup(Lookup::Recipes(3)),
            vec![(Category::Crafting, vec![1])]
        );
        assert_eq!(
            index.lookup(Lookup::Uses(5)),
            vec![(Category::Smelting, vec![2])]
        );
        assert!(index.lookup(Lookup::Recipes(1)).is_empty());

        let mut screen = Screen::default();
        assert!(!screen.open(&index, Lookup::Recipes(1)));
        assert!(!screen.is_open());
        assert!(screen.open(&index, Lookup::Uses(1)));
        screen.select_tab(1);
        assert_eq!(screen.category(), Some(Category::Smelting));
        assert!(screen.open(&index, Lookup::Recipes(3)));
        assert!(screen.back(&index));
        assert_eq!(
            (screen.lookup, screen.category()),
            (Some(Lookup::Uses(1)), Some(Category::Smelting))
        );
        assert!(!screen.back(&index));
        assert!(screen.open(&index, Lookup::Category(Category::Smelting)));
        assert_eq!(screen.recipes(), &[2]);
    }

    #[test]
    fn smithing_lookup_finds_the_base_recipes_and_pairs_material_with_trim() {
        let stacks = |ids: &[u32]| ids.iter().copied().map(Stack::one).collect();
        let trim = Recipe {
            category: Some(Category::Smithing),
            inputs: vec![stacks(&[1]), stacks(&[2, 2, 3]), stacks(&[4, 5, 4])],
            outputs: vec![stacks(&[6, 7, 8])],
            smithing_trim: true,
            ..Recipe::default()
        };
        assert_eq!(trim.focus_link(Some(7)).indexes, [1]);
        assert_eq!(trim.focus_link(Some(2)).indexes, [0, 1]);
        assert_eq!(trim.focus_link(Some(4)).indexes, [0, 2]);

        let mut index = Index::new(vec![recipe(Category::Crafting, &[9], 2), trim], |_| None);
        index.add_aliases(HashMap::from([(6, 2), (7, 2), (8, 3)]));
        assert_eq!(
            index.lookup(Lookup::Recipes(6)),
            index.lookup(Lookup::Recipes(2))
        );
        assert_eq!(index.lookup(Lookup::Uses(6)), index.lookup(Lookup::Uses(2)));
    }

    #[test]
    fn a_lookup_that_went_back_can_be_advanced_again() {
        let recipes = vec![recipe(Category::Crafting, &[1], 2)];
        let index = Index::new(recipes, |_| None);
        let mut screen = Screen::default();
        assert!(screen.open(&index, Lookup::Recipes(2)));
        assert!(screen.open(&index, Lookup::Uses(1)));
        assert!(!screen.can_advance(), "a new lookup has nothing ahead");
        assert!(screen.back(&index));
        assert_eq!(screen.lookup, Some(Lookup::Recipes(2)));
        assert!(screen.can_advance());
        assert!(screen.advance(&index));
        assert_eq!(screen.lookup, Some(Lookup::Uses(1)));
        assert!(!screen.can_advance(), "advancing uses up the future");

        // A new lookup drops what a back left ahead, as a browser does.
        assert!(screen.back(&index));
        assert!(screen.can_advance());
        assert!(screen.open(&index, Lookup::Category(Category::Crafting)));
        assert!(!screen.can_advance());
    }

    #[test]
    fn the_declared_keys_are_unique_and_named_for_controls() {
        let mut ids: Vec<&str> = KEYS.iter().map(|key| key.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), KEYS.len());
        for key in KEYS {
            assert!(
                key.label.starts_with("key.jei."),
                "{} has no Controls label",
                key.id
            );
        }
        assert_eq!(declared_key("show_recipe").unwrap().key, "key.keyboard.r");
        assert_eq!(declared_key("show_recipe").unwrap().modifiers, 0);
        assert_eq!(declared_key("toggle_overlay").unwrap().modifiers, 2);
        assert_eq!(declared_key("previous_category").unwrap().modifiers, 1);
        // JEI's hide keys sit on the mouse, behind Ctrl, and skip the plain click
        // because the screen handles that itself.
        for (id, key) in [
            ("toggle_hide_ingredient", "key.mouse.left"),
            ("toggle_wildcard_hide_ingredient", "key.mouse.right"),
        ] {
            let declared = declared_key(id).unwrap();
            assert_eq!(declared.key, key, "{id}");
            assert_eq!(declared.modifiers, 2, "{id} is behind Ctrl");
            assert!(declared.label.starts_with("key.jei.toggle"), "{id}");
        }
        // JEI leaves these unbound and so do we.
        for id in ["recipe_forward", "toggle_cheat", "toggle_bookmarks"] {
            assert_eq!(
                declared_key(id).unwrap().key,
                "key.keyboard.unknown",
                "{id}"
            );
        }
        assert!(declared_key("nonsense").is_none());
    }

    #[test]
    fn the_sort_order_round_trips_and_cycles() {
        assert_eq!(Sort::default(), Sort::Creative);
        for sort in Sort::ALL {
            assert_eq!(Sort::parse(sort.name()), Some(sort), "{sort:?} round-trips");
        }
        assert_eq!(Sort::Creative.next(), Sort::Name);
        assert_eq!(Sort::Name.next(), Sort::Mod);
        assert_eq!(Sort::Mod.next(), Sort::Creative, "the row cycles");
        assert_eq!(Sort::parse("bogus"), None);
        // The settings file carries it beside the switches.
        assert!(Settings::default().stored().contains(&("sort", "creative")));
        let read = Settings::read(|k| (k == "sort").then(|| "mod".to_owned()));
        assert_eq!(read.sort, Sort::Mod, "a stored order is read back");
    }

    #[test]
    fn settings_read_their_files() {
        let s = Settings::read(|k| (k == "cheat").then(|| "true\n".to_owned()));
        assert!(s.cheat && s.overlay && s.mod_name);
        let mut t = s;
        t.set("overlay", false);
        assert!(!t.get("overlay"));
    }

    #[test]
    fn crafting_recipes_sit_on_the_grid_as_in_jei() {
        let s = |i: u32| vec![Stack::one(i)];
        // A stick (1x2) in the middle column; a 2x2 in the top left corner.
        let (grid, w, h) = crafting_grid(vec![s(1), s(1)], 1, 2, false);
        assert_eq!((w, h), (1, 2));
        assert_eq!(grid[1], s(1));
        assert_eq!(grid[4], s(1));
        let (grid, ..) = crafting_grid(vec![s(1), s(2), s(3), s(4)], 2, 2, false);
        assert_eq!(
            [&grid[0], &grid[1], &grid[3], &grid[4]],
            [&s(1), &s(2), &s(3), &s(4)]
        );
        // A 3x1 row in the middle row.
        let (grid, ..) = crafting_grid(vec![s(1), s(2), s(3)], 3, 1, false);
        assert_eq!([&grid[3], &grid[4], &grid[5]], [&s(1), &s(2), &s(3)]);
        // Shapeless: one in the middle, three in a 2x2, five in the 3x3.
        let (grid, w, _) = crafting_grid(vec![s(9)], 0, 0, true);
        assert_eq!((w, &grid[4]), (1, &s(9)));
        let (grid, w, _) = crafting_grid(vec![s(1), s(2), s(3)], 0, 0, true);
        assert_eq!((w, &grid[3]), (2, &s(3)));
        let (_, w, _) = crafting_grid(vec![s(1); 5], 0, 0, true);
        assert_eq!(w, 3);
    }

    #[test]
    fn repairs_and_compost() {
        // Two diamond swords worn to a quarter: the anvil's 12% bonus.
        assert_eq!(
            combined_damage(1561, 1170, 1170, 12),
            1561 - (391 + 391 + 187)
        );
        assert_eq!(combined_damage(100, 0, 0, 12), 0);
        assert_eq!(compost_chance_named("minecraft:compostable/low"), Some(0.3));
        assert_eq!(
            compost_chance_named("minecraft:compostable/always_add_one"),
            Some(1.0)
        );
        assert_eq!(compost_chance_named("minecraft:cooking/x"), None);
        assert_eq!(compost_chance(false, 0.65), "Chance: 65%");
        assert_eq!(
            compost_chance(true, 0.3),
            "Ãâ€™ÃÂµÃ‘â‚¬ÃÂ¾Ã‘ÂÃ‘â€šÃÂ½ÃÂ¾Ã‘ÂÃ‘â€šÃ‘Å’: 30%"
        );
        assert_eq!(experience(false, 0.1), "0.1 XP");
        assert_eq!(experience(false, 1.0), "1.0 XP");
        assert_eq!(cooking_time(false, 230), "11s");
        assert_eq!(smelt_count(false, 1600, 200), "Smelts 8 items");
        assert_eq!(smelt_count(false, 300, 200), "Smelts 1.5 items");
        assert_eq!(smelt_count(false, 200, 200), "Smelts 1 item");
    }

    #[test]
    fn brewing_steps_count_from_the_water_bottle() {
        // 1 water, 2 awkward, 3 swiftness, 4 long swiftness, 5 unreachable.
        let recipes = vec![(vec![1], 2), (vec![2], 3), (vec![3], 4), (vec![9], 5)];
        let steps = brewing_steps(&recipes, Some(1));
        assert_eq!((steps[&2], steps[&3], steps[&4]), (1, 2, 3));
        assert!(!steps.contains_key(&5));
        assert_eq!(brewing_steps_text(false, u32::MAX), "Steps: ?");
    }

    #[test]
    fn numbers_as_jei_writes_them() {
        assert_eq!(mod_display_name("minecraft"), "Minecraft");
        assert_eq!(mod_display_name("my_mod"), "My Mod");
    }

    fn stacks(ids: &[u32]) -> Vec<Stack> {
        ids.iter().map(|&id| Stack::one(id)).collect()
    }

    /// A sword (1) with Sharpness I..V books (11..15) making swords (21..25).
    fn sharpness() -> Recipe {
        Recipe {
            category: Some(Category::Anvil),
            inputs: vec![stacks(&[1]), stacks(&[11, 12, 13, 14, 15])],
            outputs: vec![stacks(&[21, 22, 23, 24, 25])],
            cost: 1,
            costs: vec![1, 2, 3, 4, 5],
            ..Recipe::default()
        }
    }

    #[test]
    fn anvil_books_and_results_cycle_together() {
        let r = sharpness();
        let link = r.focus_link(None);
        assert_eq!((link.inputs.as_slice(), link.output), (&[1][..], true));
        for second in 0..10 {
            let k = link.index(5, second * 1000);
            assert_eq!(k, second as usize % 5);
        }
        assert_eq!(link.input(&r, 1), r.inputs[1]);
        assert_eq!(link.input(&r, 0), stacks(&[1]));
    }

    #[test]
    fn a_focused_result_or_book_holds_its_partner() {
        let r = sharpness();
        // Recipes for the Sharpness V sword: the level V book, its cost.
        let link = r.focus_link(Some(25));
        assert_eq!(link.output(&r), stacks(&[25]));
        assert_eq!(link.input(&r, 1), stacks(&[15]));
        for second in 0..5 {
            assert_eq!(r.costs[link.index(r.costs.len(), second * 1000)], 5);
        }
        // Uses of the level III book: the Sharpness III sword.
        let link = r.focus_link(Some(13));
        assert_eq!(
            (link.input(&r, 1), link.output(&r)),
            (stacks(&[13]), stacks(&[23]))
        );
        // The plain sword is in no linked slot: all of them, together.
        let link = r.focus_link(Some(1));
        assert!(link.indexes.is_empty());
        assert_eq!(link.output(&r).len(), 5);
    }

    #[test]
    fn grindstone_keeps_the_enchanted_item_with_the_one_it_gives_back() {
        // Sharpness II off a sword (31) or an axe (32), giving 41 or 42 back.
        let r = Recipe {
            category: Some(Category::Grindstone),
            inputs: vec![stacks(&[31, 32]), Vec::new()],
            outputs: vec![stacks(&[41, 42])],
            render_only_output: true,
            ..Recipe::default()
        };
        let link = r.focus_link(Some(42));
        assert_eq!(
            (link.input(&r, 0), link.output(&r)),
            (stacks(&[32]), stacks(&[42]))
        );
        assert!(link.input(&r, 1).is_empty());
        let link = r.focus_link(Some(31));
        assert_eq!(link.output(&r), stacks(&[41]));
    }

    #[test]
    fn only_the_anvil_and_grindstone_link_their_slots() {
        let crafting = Recipe {
            category: Some(Category::Crafting),
            inputs: vec![stacks(&[1, 2])],
            outputs: vec![stacks(&[3, 4])],
            ..Recipe::default()
        };
        assert_eq!(crafting.focus_link(Some(4)), FocusLink::default());
        // Slots of other sizes stay apart, as JEI only links equal lists.
        let mut uneven = sharpness();
        uneven.inputs[1] = stacks(&[11, 12]);
        let link = uneven.focus_link(Some(25));
        assert_eq!(link, FocusLink::default());
        assert_eq!(link.input(&uneven, 1), stacks(&[11, 12]));
    }
}
