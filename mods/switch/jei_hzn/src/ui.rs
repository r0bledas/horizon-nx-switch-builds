use std::time::Instant;

use mod_api::{ClientHost, ConfigPath, ItemKey};

use crate::catalog::Catalog;
use crate::model::{self, Bookmarks, Lookup, Rect, Screen, Settings};

#[derive(Clone, Copy)]
pub(crate) enum Target {
    Item(u32),
    Search,
    Config,
    Page(Region, i32),
    Tab(usize),
    TurnTab(i32),
    Bookmarks,
    History,
    All,
    Transfer(usize),
    /// The configuration panel's search box.
    ConfigFilter,
    /// A recipe's own body: hovered, not clicked (JEI's copy-recipe-id key).
    Body(usize),
    Setting(usize),
    Panel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Region {
    List,
    Bookmarks,
    History,
    Recipes,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Background {
    #[default]
    None,
    Panel,
    Border,
    Grid,
}

impl Background {
    pub fn parse(value: &str) -> Self {
        match value {
            "panel" => Self::Panel,
            "border" => Self::Border,
            "grid" => Self::Grid,
            _ => Self::None,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::None => Self::Panel,
            Self::Panel => Self::Border,
            Self::Border => Self::Grid,
            Self::Grid => Self::None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Panel => "panel",
            Self::Border => "border",
            Self::Grid => "grid",
        }
    }
}

pub(crate) enum Action {
    Give(ItemKey, bool),
    Transfer(String, bool),
    /// Into the open station: quick-move one matching stack per recipe input
    /// from the player's inventory, as a shift-click does. Each input is the
    /// set of items that fits its slot (a tag's logs, a potion's variants).
    TransferStation {
        inputs: Vec<Vec<ItemKey>>,
        max: bool,
    },
}

impl Action {
    /// Runs the action: `Err` for a failure, `Ok(Some(..))` for a line to show.
    pub fn run(self, host: &mut dyn ClientHost) -> Result<Option<String>, String> {
        match self {
            Self::Give(item, max) => {
                let count = if max {
                    host.max_stack_size(item).unwrap_or(1)
                } else {
                    1
                };
                match host.give(item, count) {
                    Ok(()) => Ok(None),
                    // `give` is the creative way; in survival with cheats the server
                    // part's own command fills the inventory.
                    Err(creative_only) => {
                        let id = item.id(host);
                        host.send_chat(&format!("/jei give {id} {count}"))
                            .map_err(|error| format!("{creative_only} ({error})"))
                            .map(|()| None)
                    }
                }
            }
            Self::Transfer(id, max) => {
                host.transfer_recipe_id(&id, max);
                Ok(Some(format!("Transfer requested: {id}")))
            }
            Self::TransferStation { inputs, max } => {
                transfer_station(host, &inputs, max).map(|()| None)
            }
        }
    }
}

/// Moves one matching stack per recipe input into the open station's slots.
/// A quick-move lets the game route the stack (a furnace puts a fuel into its
/// fuel slot), so no slot table of our own has to be right. `max` is accepted
/// for the same key as the crafting transfer; a quick-move moves the stack.
fn transfer_station(
    host: &mut dyn ClientHost,
    inputs: &[Vec<ItemKey>],
    _max: bool,
) -> Result<(), String> {
    if inputs.is_empty() {
        return Err("This recipe has no ingredients to move.".to_owned());
    }
    let Some(player) = host.local_player() else {
        return Err("Only in a world with a player.".to_owned());
    };
    let Some(menu) = player.container_menu(host) else {
        return Err("Open the recipe's station first.".to_owned());
    };
    let Some(kinds) = menu.slot_kinds(host) else {
        return Err("This menu's slots are unknown.".to_owned());
    };
    let mut used: Vec<usize> = Vec::new();
    // A container menu ends with the player's 36 slots: what comes before them
    // belongs to the station. Some menus (the stonecutter's, the grindstone's)
    // do not name their player slots at all, so this is the reliable cut.
    let station_slots = kinds.len().saturating_sub(36);
    let mut candidates: Vec<usize> = (0..kinds.len())
        .filter(|&slot| matches!(kinds[slot], mod_api::MenuSlotKind::Player(_)))
        .collect();
    if candidates.is_empty() {
        candidates = (station_slots..kinds.len()).collect();
    }
    let mut log = format!(
        "inputs={} kinds={} station_slots={station_slots} candidates={} first_candidates={:?}\n",
        inputs.len(),
        kinds.len(),
        candidates.len(),
        candidates.iter().take(6).collect::<Vec<_>>()
    );
    for (index, input) in inputs.iter().enumerate() {
        let found = candidates.iter().copied().find(|&slot| {
            !used.contains(&slot)
                && menu.slot(host, slot).flatten().is_some_and(|stack| {
                    let item = stack.item();
                    input.contains(&item)
                })
        });
        log.push_str(&format!(
            "input {index}: ids={:?} found={found:?}\n",
            input.iter().map(|item| item.id(host)).collect::<Vec<_>>()
        ));
        let Some(slot) = found else {
            write(host, "transfer-station.txt", log.as_bytes());
            let first = input.first().map(|item| item.id(host)).unwrap_or_default();
            return Err(format!("Nothing to move: {first} is not in the inventory."));
        };
        let clicked = menu.click(host, &[mod_api::MenuClick::QuickMove { slot }]);
        // The game can take a quick move and still leave the stack where it was,
        // or move it somewhere in the inventory instead of into the station: only
        // a station slot that now holds the item counts as landed.
        let landed = (0..station_slots).any(|station_slot| {
            menu.slot(host, station_slot)
                .flatten()
                .is_some_and(|stack| input.contains(&stack.item()))
        });
        log.push_str(&format!("input {index}: click={clicked} landed={landed}\n"));
        if !landed {
            write(host, "transfer-station.txt", log.as_bytes());
            let first = input.first().map(|item| item.id(host)).unwrap_or_default();
            return Err(if clicked {
                format!("The station did not take {first}: its input slot may already be filled.")
            } else {
                "The game refused the move.".to_owned()
            });
        }
        used.push(slot);
    }
    write(host, "transfer-station.txt", log.as_bytes());
    Ok(())
}

#[derive(Default)]
pub(crate) struct State {
    pub catalog: Option<Catalog>,
    pub search: String,
    history: Vec<String>,
    history_cursor: Option<usize>,
    pub filtered: Vec<u32>,
    pub stale_filter: bool,
    pub selection: bool,
    pub searching: bool,
    pub settings: Settings,
    pub background: Background,
    pub loaded: bool,
    pub config_open: bool,
    /// JEI's edit mode: a plain click on an ingredient hides it (Ctrl+click does
    /// that without the mode).
    pub edit_mode: bool,
    /// The configuration panel shows the key list instead of the settings.
    pub keys_page: bool,
    /// The configuration panel's own search box (JEI's config search).
    pub config_filter: String,
    pub config_filtering: bool,
    /// The cursor's position the last time the overlay was drawn.
    pub mouse: [f32; 2],
    /// When the screen last hid an ingredient, so a binding press does not
    /// toggle the same item a second time.
    pub hide_stamp: Option<Instant>,
    pub bookmarks: Bookmarks,
    /// The ingredients the player hid from the list (Ctrl+click).
    pub hidden: model::Hidden,
    pub list_page: usize,
    pub bookmark_page: usize,
    pub lookup_history: Vec<String>,
    pub history_open: bool,
    pub lookup_page: usize,
    pub recipes: Screen,
    pub hits: Vec<(Rect, Target)>,
    pub areas: Vec<(Rect, Region, usize, usize)>,
    swallowed_button: Option<i32>,
    pub pending: Option<Action>,
    pub status: Option<(String, Instant)>,
    /// While set, the recipe screen's variant cycling stands still at this
    /// millisecond (JEI's `pauseRecipeCycling`).
    pub cycling_frozen: Option<u64>,
}

impl State {
    pub fn invalidate(&mut self) {
        self.close();
        self.catalog = None;
        self.filtered.clear();
        self.stale_filter = true;
    }

    pub fn close(&mut self) {
        self.remember_search();
        self.searching = false;
        self.config_open = false;
        self.recipes.close();
        self.hits.clear();
        self.areas.clear();
        self.swallowed_button = None;
        self.pending = None;
        self.status = None;
    }

    /// JEI''s hide keys (Ctrl and a mouse button). The game may hand the press to
    /// the binding instead of the screen, so the mod also asks the binding itself.
    pub(crate) fn hide_key_press(&mut self, host: &mut dyn ClientHost) -> bool {
        let left = host.consume_click("jei_hzn", "toggle_hide_ingredient");
        let right = host.consume_click("jei_hzn", "toggle_wildcard_hide_ingredient");
        if !left && !right {
            return false;
        }
        // A click the screen already handled must not toggle the item twice.
        if self
            .hide_stamp
            .is_some_and(|stamp| stamp.elapsed() < std::time::Duration::from_millis(200))
        {
            return true;
        }
        let Some(id) = hit(&self.hits, self.mouse).and_then(|target| match target {
            Target::Item(id) => Some(id),
            _ => None,
        }) else {
            return true;
        };
        self.click(host, self.mouse, if right { 1 } else { 0 }, 2)
    }

    fn modal(&self) -> bool {
        self.recipes.is_open() || self.config_open
    }

    pub fn click(
        &mut self,
        host: &dyn ClientHost,
        mouse: [f32; 2],
        button: i32,
        modifiers: u32,
    ) -> bool {
        if button != 0 && button != 1 {
            return self.modal();
        }
        let target = hit(&self.hits, mouse);
        if !matches!(target, Some(Target::Search)) && self.searching {
            self.remember_search();
            self.searching = false;
        }
        let Some(target) = target else {
            return self.modal();
        };
        self.swallowed_button = Some(button);
        match target {
            // JEI's edit mode wins over the cheat mode's give: Ctrl and a click
            // hides the ingredient, another one brings it back. Ctrl and the
            // right button hides every variant of the item at once.
            Target::Item(id) if modifiers & 2 != 0 || self.edit_mode => {
                let Some(catalog) = &self.catalog else {
                    return true;
                };
                let Some(entry) = catalog.entries.get(id as usize) else {
                    return true;
                };
                let hidden = if button == 1 {
                    let item = entry.stack.item();
                    let keys: Vec<String> = catalog
                        .entries
                        .iter()
                        .filter(|other| other.stack.item() == item)
                        .map(|other| other.key.clone())
                        .collect();
                    for key in keys {
                        self.hidden.insert(&key);
                    }
                    true
                } else {
                    self.hidden.toggle(&entry.key)
                };
                let name = entry.name.clone();
                self.hide_stamp = Some(Instant::now());
                write(host, "hidden.txt", self.hidden.write().as_bytes());
                self.stale_filter = true;
                self.status = Some((
                    if hidden {
                        format!("Hid {name} (Ctrl+click undoes it).")
                    } else {
                        format!("Showed {name} again.")
                    },
                    Instant::now(),
                ));
            }
            Target::Item(id) if self.settings.cheat && !self.recipes.is_open() => {
                if let Some(entry) = self
                    .catalog
                    .as_ref()
                    .and_then(|c| c.entries.get(id as usize))
                {
                    // JEI's cheat mode: a left click gives one item, shift and a
                    // left click the whole stack (its `cheatOneItem` and
                    // `cheatItemStack`). Both go through the game's give: the
                    // client cannot put a stack on the cursor.
                    let stack = button == 1 || modifiers & 1 != 0;
                    self.pending = Some(Action::Give(entry.stack.item(), stack));
                }
            }
            Target::Item(id) => self.open(if button == 0 {
                Lookup::Recipes(id)
            } else {
                Lookup::Uses(id)
            }),
            Target::Search => {
                self.searching = true;
                self.selection = false;
                if button == 1 {
                    self.search.clear();
                    self.changed();
                }
            }
            Target::Config if modifiers & 2 != 0 => {
                self.settings.cheat = !self.settings.cheat;
                self.save_settings(host);
            }
            Target::Config => self.config_open = !self.config_open,
            Target::Page(region, delta) => self.turn(region, delta),
            Target::Tab(tab) => self.recipes.select_tab(tab),
            Target::TurnTab(delta) => self.recipes.turn_tab(delta),
            Target::Bookmarks => {
                self.settings.bookmarks = !self.settings.bookmarks;
                self.save_settings(host);
            }
            Target::History => self.history_open = !self.history_open,
            Target::All => {
                if let Some(category) = self.recipes.category() {
                    self.open(Lookup::Category(category));
                }
            }
            Target::Transfer(recipe) => {
                write(
                    host,
                    "transfer-click.txt",
                    format!("click on transfer {recipe}\n").as_bytes(),
                );
                if let Some(recipe) = self
                    .catalog
                    .as_ref()
                    .and_then(|c| c.index.recipes.get(recipe))
                {
                    let max = modifiers & 1 != 0;
                    self.pending = Some(if model::transfers_into_station(recipe.category()) {
                        // A station takes the recipe's items; crafting keeps the
                        // game's own transfer by recipe id. A slot's set holds
                        // every item that fits it, in the ingredient's order.
                        let inputs = recipe
                            .inputs
                            .iter()
                            .filter(|slot| !slot.is_empty())
                            .map(|slot| {
                                let mut items: Vec<ItemKey> = Vec::new();
                                for stack in slot {
                                    let Some(entry) = self
                                        .catalog
                                        .as_ref()
                                        .and_then(|catalog| catalog.entries.get(stack.id as usize))
                                    else {
                                        continue;
                                    };
                                    let item = entry.stack.item();
                                    if !items.contains(&item) {
                                        items.push(item);
                                    }
                                }
                                items
                            })
                            .filter(|items| !items.is_empty())
                            .collect();
                        Action::TransferStation { inputs, max }
                    } else {
                        // JEI's own path for a machine's recipe: ask the game for
                        // a transfer by recipe id. The machine's mod answers it on
                        // the server with `menu_transfer`; vanilla menus never are.
                        let menu = host
                            .local_player()
                            .and_then(|player| player.container_menu(host))
                            .and_then(|menu| menu.slot_kinds(host))
                            .map(|kinds| kinds.len());
                        let route = format!(
                            "recipe={} path=recipe_id category={:?} menu_slots={menu:?}\n",
                            recipe.id,
                            recipe.category()
                        );
                        write(host, "transfer-route.txt", route.as_bytes());
                        Action::Transfer(recipe.id.clone(), max)
                    });
                }
            }
            Target::Setting(index) => self.setting(host, index),
            Target::Panel | Target::Body(_) => {}
            Target::ConfigFilter => {
                self.config_filtering = true;
                self.config_filter.clear();
            }
        }
        true
    }

    pub fn release(&mut self, button: i32) -> bool {
        if self.swallowed_button == Some(button) {
            self.swallowed_button = None;
            true
        } else {
            self.modal()
        }
    }

    pub fn scroll(&mut self, mouse: [f32; 2], vertical: f64) -> bool {
        if vertical == 0.0 {
            return false;
        }
        if let Some((_, region, _, _)) = self
            .areas
            .iter()
            .rev()
            .find(|(rect, _, _, _)| in_rect(mouse, *rect))
        {
            self.turn(*region, if vertical < 0.0 { 1 } else { -1 });
            true
        } else {
            self.modal()
        }
    }

    pub fn key(
        &mut self,
        host: &dyn ClientHost,
        mouse: [f32; 2],
        key: &str,
        modifiers: u32,
        repeat: bool,
    ) -> bool {
        let key = key.strip_prefix("key.keyboard.").unwrap_or(key);
        // The mod's own bindings come from Options > Controls; the game's key
        // names they compare against are the same strings this hook reports.
        let pressed = |id: &str| is_pressed(host, key, modifiers, id);
        if pressed("toggle_overlay") && !repeat {
            self.settings.overlay = !self.settings.overlay;
            self.close();
            self.save_settings(host);
            return true;
        }
        // JEI's two unbound toggles and its copy-recipe-id key.
        if pressed("toggle_cheat") && !repeat {
            self.settings.cheat = !self.settings.cheat;
            self.save_settings(host);
            return true;
        }
        if pressed("toggle_bookmarks") && !repeat {
            self.settings.bookmarks = !self.settings.bookmarks;
            self.save_settings(host);
            return true;
        }
        if pressed("toggle_edit_mode") && !repeat {
            self.edit_mode = !self.edit_mode;
            self.status = Some((
                if self.edit_mode {
                    "Edit mode on: a click on an ingredient hides it.".to_owned()
                } else {
                    "Edit mode off.".to_owned()
                },
                Instant::now(),
            ));
            return true;
        }
        if pressed("copy_recipe_id") && !repeat {
            if let Some(id) = self.hovered_recipe(mouse) {
                let _ = host.set_clipboard_text(&id);
                self.status = Some((format!("Copied recipe id: {id}"), Instant::now()));
            }
            return true;
        }
        if self.config_open {
            if self.keys_page {
                // The key list has no filter of its own.
                if key == "escape" || key == "backspace" {
                    self.keys_page = false;
                }
                return true;
            }
            if self.config_filtering {
                match key {
                    "escape" => {
                        self.config_filtering = false;
                        self.config_filter.clear();
                    }
                    "enter" => self.config_filtering = false,
                    "backspace" | "delete" => {
                        self.config_filter.pop();
                    }
                    _ => {}
                }
                return true;
            }
            if key == "escape" {
                self.config_open = false
            }
            return true;
        }
        if !self.settings.overlay {
            return false;
        }
        if pressed("pause_recipe_cycling") && !repeat {
            self.cycling_frozen = if self.cycling_frozen.is_some() {
                None
            } else {
                Some(millis())
            };
            return true;
        }
        if pressed("focus_search") {
            self.searching = true;
            self.selection = true;
            return true;
        }
        if self.searching {
            self.edit_key(host, key, modifiers);
            return true;
        }
        if self.recipes.is_open() {
            if key == "escape" {
                self.recipes.close();
                return true;
            }
            if pressed("recipe_back") {
                if !self
                    .catalog
                    .as_ref()
                    .is_some_and(|c| self.recipes.back(&c.index))
                {
                    self.recipes.close();
                }
                return true;
            }
            if pressed("recipe_forward") {
                if let Some(catalog) = &self.catalog {
                    self.recipes.advance(&catalog.index);
                }
                return true;
            }
            if pressed("previous_category") {
                self.recipes.turn_tab(-1);
                return true;
            }
            if pressed("next_category") {
                self.recipes.turn_tab(1);
                return true;
            }
            if pressed("previous_recipe_page") {
                self.turn(Region::Recipes, -1);
                return true;
            }
            if pressed("next_recipe_page") {
                self.turn(Region::Recipes, 1);
                return true;
            }
        } else if pressed("previous_page") {
            self.turn(Region::List, -1);
            return true;
        } else if pressed("next_page") {
            self.turn(Region::List, 1);
            return true;
        }
        let id = match hit(&self.hits, mouse) {
            Some(Target::Item(id)) => Some(id),
            None if !self.recipes.is_open() => host
                .screen_hovered_item()
                .and_then(|key| self.catalog.as_ref()?.by_item(key)),
            _ => None,
        };
        let Some(id) = id else { return self.modal() };
        if pressed("show_recipe") {
            self.open(Lookup::Recipes(id))
        } else if pressed("show_uses") {
            self.open(Lookup::Uses(id))
        } else if pressed("bookmark") && !repeat {
            if let Some(entry) = self
                .catalog
                .as_ref()
                .and_then(|c| c.entries.get(id as usize))
            {
                self.bookmarks
                    .toggle(&entry.key, self.settings.bookmarks_front);
                write(host, "bookmarks.txt", self.bookmarks.write().as_bytes());
            }
        } else if (pressed("cheat_one_item_2") || pressed("cheat_item_stack_2")) && !repeat {
            // JEI's two extra cheat keys: one item, or the whole stack, of the
            // item under the mouse.
            if let Some(entry) = self
                .catalog
                .as_ref()
                .and_then(|c| c.entries.get(id as usize))
            {
                let stack = pressed("cheat_item_stack_2");
                self.pending = Some(Action::Give(entry.stack.item(), stack));
            }
        } else {
            return self.modal();
        }
        true
    }

    fn edit_key(&mut self, host: &dyn ClientHost, key: &str, modifiers: u32) {
        let ctrl = modifiers & 2 != 0;
        // JEI's own search history keys (Alt+Up/Down) and the plain arrows.
        if is_pressed(host, key, modifiers, "previous_search") {
            self.turn_history(-1);
            return;
        }
        if is_pressed(host, key, modifiers, "next_search") {
            self.turn_history(1);
            return;
        }
        match (ctrl, key) {
            (_, "escape" | "enter") => {
                self.remember_search();
                self.searching = false;
            }
            (true, "a") => self.selection = true,
            (true, "c") => {
                let _ = host.set_clipboard_text(&self.search);
            }
            (true, "v") => {
                if let Some(text) = host.clipboard_text() {
                    self.insert(&text);
                }
            }
            (_, "backspace" | "delete") => {
                if self.selection {
                    self.search.clear();
                    self.selection = false;
                } else {
                    self.search.pop();
                }
                self.changed();
            }
            (_, "up" | "down") => self.turn_history(if key == "up" { -1 } else { 1 }),
            _ => {}
        }
    }

    /// Steps through the remembered searches, as JEI's `previousSearch` and
    /// `nextSearch` do.
    fn turn_history(&mut self, delta: i32) {
        let len = self.history.len();
        if len == 0 {
            return;
        }
        let current = self.history_cursor.unwrap_or(len - 1);
        let next = (current as i32 + delta).clamp(0, len as i32 - 1) as usize;
        self.history_cursor = Some(next);
        self.search = self.history[next].clone();
        self.selection = false;
        self.changed();
    }

    pub fn character(&mut self, c: char) -> bool {
        if self.config_open && self.config_filtering {
            self.config_filter.push(c);
            return true;
        }
        if !self.searching {
            return self.modal();
        }
        self.insert(c.encode_utf8(&mut [0; 4]));
        true
    }

    fn insert(&mut self, text: &str) {
        if self.selection {
            self.search.clear();
            self.selection = false;
        }
        self.search.extend(
            text.chars()
                .filter(|c| !c.is_control())
                .take(128usize.saturating_sub(self.search.chars().count())),
        );
        self.changed();
    }

    fn changed(&mut self) {
        self.stale_filter = true;
        self.list_page = 0;
    }

    fn remember_search(&mut self) {
        if !self.search.is_empty() && self.history.last() != Some(&self.search) {
            if self.history.len() == 50 {
                self.history.remove(0);
            }
            self.history.push(self.search.clone());
        }
        self.history_cursor = None;
    }

    fn open(&mut self, lookup: Lookup) {
        let Some(catalog) = &self.catalog else { return };
        if self.recipes.open(&catalog.index, lookup) {
            if let Some(entry) = lookup
                .focus()
                .and_then(|id| catalog.entries.get(id as usize))
            {
                self.lookup_history.retain(|key| key != &entry.key);
                self.lookup_history.insert(0, entry.key.clone());
                self.lookup_history.truncate(50);
                self.lookup_page = 0;
            }
        }
    }

    fn turn(&mut self, region: Region, delta: i32) {
        let Some((_, _, per, total)) = self.areas.iter().find(|(_, r, _, _)| *r == region) else {
            return;
        };
        match region {
            Region::List => {
                self.list_page = model::turn(self.list_page, delta, model::pages(*total, *per))
            }
            Region::Bookmarks => {
                self.bookmark_page =
                    model::turn(self.bookmark_page, delta, model::pages(*total, *per))
            }
            Region::Recipes => self.recipes.turn_page(delta, *per),
            Region::History => {
                self.lookup_page = model::turn(self.lookup_page, delta, model::pages(*total, *per))
            }
        }
    }

    /// The id of the recipe whose body the mouse is over, for JEI's
    /// copy-recipe-id key.
    fn hovered_recipe(&self, mouse: [f32; 2]) -> Option<String> {
        let index = self
            .hits
            .iter()
            .rev()
            .find_map(|(rect, target)| match target {
                Target::Body(index) if in_rect(mouse, *rect) => Some(*index),
                _ => None,
            })?;
        self.catalog
            .as_ref()
            .and_then(|catalog| catalog.index.recipes.get(index))
            .map(|recipe| recipe.id.clone())
            .filter(|id| !id.is_empty())
    }

    fn setting(&mut self, host: &dyn ClientHost, index: usize) {
        match index {
            0 => self.settings.overlay = !self.settings.overlay,
            1 => self.settings.cheat = !self.settings.cheat,
            2 => self.settings.bookmarks = !self.settings.bookmarks,
            3 => self.settings.bookmarks_front = !self.settings.bookmarks_front,
            4 => self.settings.mod_name = !self.settings.mod_name,
            5 => self.settings.center_search = !self.settings.center_search,
            6 => self.settings.badges = !self.settings.badges,
            7 => self.background = self.background.next(),
            8 => self.settings.hide_when_not_searching = !self.settings.hide_when_not_searching,
            9 => self.settings.search_tooltip = next_mode(self.settings.search_tooltip),
            10 => self.settings.search_tag = next_mode(self.settings.search_tag),
            11 => self.settings.search_mod_name = next_mode(self.settings.search_mod_name),
            12 => self.settings.search_identifier = next_mode(self.settings.search_identifier),
            13 => self.settings.search_creative_tab = next_mode(self.settings.search_creative_tab),
            // Tags in a tooltip (JEI's tooltips category).
            14 => {
                self.settings.tooltip_tags = !self.settings.tooltip_tags;
            }
            15 => {
                // "Reset to defaults", as JEI's config page has it.
                self.settings = model::Settings::default();
                self.background = Background::None;
                self.stale_filter = true;
            }
            // The item list's order (JEI's ingredientSorting), cycled by a click.
            16 => {
                self.settings.sort = self.settings.sort.next();
                self.stale_filter = true;
            }
            17 => {
                // "Hidden ingredients": clicking the row brings them all back.
                self.hidden.clear();
                write(host, "hidden.txt", self.hidden.write().as_bytes());
                self.stale_filter = true;
            }
            // The "Keys" row opens the panel's key list, JEI's own page for its
            // bindings; the game's Options > Controls still does the binding.
            18 => self.keys_page = true,
            99 => self.keys_page = false,
            _ => self.config_open = false,
        }
        if (8..=17).contains(&index) {
            self.stale_filter = true;
        }
        self.save_settings(host);
    }
    /// The sort row's value: the order's name, in the panel's language.
    fn sort_name(sort: crate::model::Sort, german: bool) -> String {
        match (sort, german) {
            (crate::model::Sort::Creative, true) => "Kreativ",
            (crate::model::Sort::Name, true) => "Name",
            (crate::model::Sort::Mod, true) => "Mod",
            (crate::model::Sort::Creative, false) => "Creative",
            (crate::model::Sort::Name, false) => "Name",
            (crate::model::Sort::Mod, false) => "Mod",
        }
        .to_owned()
    }
    /// The configuration panel's rows in drawing order: label and value, the
    /// last row closing the panel. Both the drawing and the click use this
    /// list, so a row cannot drift.
    pub(crate) fn setting_rows(&self, german: bool) -> Vec<(String, String)> {
        let labels: [&str; 20] = if german {
            [
                "Overlay",
                "Cheat",
                "Lesezeichen",
                "Lesezeichen zuerst",
                "Modname",
                "Suche mittig",
                "Badges",
                "Hintergrund",
                "Ohne Suche leer",
                "Tooltip-Suche",
                "Tag-Suche",
                "Mod-Suche",
                "Id-Suche",
                "Kreativtab-Suche",
                "Tags im Tooltip",
                "Zuruecksetzen",
                "Sortierung",
                "Versteckte Items",
                "Tasten",
                "Schliessen",
            ]
        } else {
            [
                "Overlay",
                "Cheat mode",
                "Bookmarks",
                "New bookmarks first",
                "Mod name",
                "Centered search",
                "Badges",
                "Background",
                "Hide when not searching",
                "Search tooltips",
                "Search tags",
                "Search mods",
                "Search ids",
                "Search creative tabs",
                "Tags in tooltips",
                "Reset to defaults",
                "Sort order",
                "Hidden ingredients",
                "Keys",
                "Close",
            ]
        };
        let on_off = |value: bool| if value { "✓" } else { "–" }.to_owned();
        let mode = |value: model::Mode| {
            match (value, german) {
                (model::Mode::Enabled, true) => "An",
                (model::Mode::Enabled, false) => "On",
                (model::Mode::RequirePrefix, true) => "Praefix",
                (model::Mode::RequirePrefix, false) => "Prefix",
                (model::Mode::Disabled, true) => "Aus",
                (model::Mode::Disabled, false) => "Off",
            }
            .to_owned()
        };
        let background = match (self.background, german) {
            (Background::None, true) => "Aus",
            (Background::None, false) => "Off",
            (Background::Panel, _) => "Panel",
            (Background::Border, true) => "Rahmen",
            (Background::Border, false) => "Border",
            (Background::Grid, true) => "Raster",
            (Background::Grid, false) => "Grid",
        }
        .to_owned();
        let settings = &self.settings;
        vec![
            (labels[0].to_owned(), on_off(settings.overlay)),
            (labels[1].to_owned(), on_off(settings.cheat)),
            (labels[2].to_owned(), on_off(settings.bookmarks)),
            (labels[3].to_owned(), on_off(settings.bookmarks_front)),
            (labels[4].to_owned(), on_off(settings.mod_name)),
            (labels[5].to_owned(), on_off(settings.center_search)),
            (labels[6].to_owned(), on_off(settings.badges)),
            (labels[7].to_owned(), background),
            (
                labels[8].to_owned(),
                if settings.hide_when_not_searching {
                    "✓".to_owned()
                } else {
                    "–".to_owned()
                },
            ),
            (labels[9].to_owned(), mode(settings.search_tooltip)),
            (labels[10].to_owned(), mode(settings.search_tag)),
            (labels[11].to_owned(), mode(settings.search_mod_name)),
            (labels[12].to_owned(), mode(settings.search_identifier)),
            (labels[13].to_owned(), mode(settings.search_creative_tab)),
            (labels[14].to_owned(), on_off(settings.tooltip_tags)),
            (labels[15].to_owned(), String::new()),
            (
                labels[16].to_owned(),
                Self::sort_name(settings.sort, german),
            ),
            (labels[17].to_owned(), format!("{}", self.hidden.len())),
            (labels[18].to_owned(), String::new()),
            (labels[19].to_owned(), String::new()),
        ]
    }

    /// What a configuration row does, shown while the mouse rests on it (JEI's
    /// per-option help).
    pub(crate) fn setting_help(index: usize, german: bool) -> &'static str {
        let help: [&str; 20] = if german {
            [
                "Zeigt die Itemliste neben Truhen und Maschinen.",
                "Klicks auf die Liste geben das Item (kreativ).",
                "Die Lesezeichen-Leiste unter dem Inventar.",
                "Neue Lesezeichen kommen nach vorne.",
                "Der Modname im Tooltip eines Items.",
                "Das Suchfeld sitzt in der Mitte statt links.",
                "Tag- und Listen-Zahlen an Rezeptschlitzen.",
                "Hintergrund der Liste: aus, Panel, Rahmen oder Raster.",
                "Ohne Suchtext bleibt die Liste leer.",
                "Tooltip-Text durchsuchbar (an, Praefix, aus).",
                "Tags durchsuchbar (an, Praefix, aus).",
                "Modnamen durchsuchbar (an, Praefix, aus).",
                "Item-IDs durchsuchbar (an, Praefix, aus).",
                "Kreativtabs durchsuchbar (an, Praefix, aus).",
                "Die Tags eines Items im Tooltip (hoechstens drei).",
                "Alle Einstellungen auf Standard zurueck.",
                "Reihenfolge der Itemliste: Kreativ, Name oder Mod.",
                "Versteckte Zutaten zaehlen; Klick zeigt alle wieder.",
                "Die Tasten des Mods mit ihrer Belegung.",
                "Panel schliessen.",
            ]
        } else {
            [
                "Shows the item list beside chests and machines.",
                "Clicks on the list give the item (creative).",
                "The bookmark bar under the inventory.",
                "New bookmarks go to the front.",
                "The mod's name in an item's tooltip.",
                "The search box sits in the middle instead of the left.",
                "Tag and list counts on recipe slots.",
                "List background: off, panel, border or grid.",
                "The list stays empty until the search has text.",
                "Tooltip text is searchable (on, prefix, off).",
                "Tags are searchable (on, prefix, off).",
                "Mod names are searchable (on, prefix, off).",
                "Item ids are searchable (on, prefix, off).",
                "Creative tabs are searchable (on, prefix, off).",
                "The item's tags in its tooltip (at most three).",
                "Every setting back to its default.",
                "The order of the item list: creative, name or mod.",
                "How many ingredients are hidden; a click shows them again.",
                "The keys of this mod with their bindings.",
                "Close the panel.",
            ]
        };
        help.get(index).copied().unwrap_or("")
    }

    /// The clock the variant cycling reads: frozen while the player paused it.
    pub(crate) fn now(&self) -> u64 {
        model::cycle_frozen(self.cycling_frozen, millis())
    }

    fn save_settings(&self, host: &dyn ClientHost) {
        let mut text: String = self
            .settings
            .stored()
            .into_iter()
            .map(|(key, value)| format!("{key}={value}\n"))
            .collect();
        text.push_str(&format!("background={}\n", self.background.key()));
        write(host, "settings.txt", text.as_bytes());
    }
}

/// Milliseconds since the epoch, the clock the variant cycling runs on.
pub(crate) fn millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// The key and modifiers bound to the mod's binding `id`: the player's choice
/// on Options > Controls, else the declared default.
pub(crate) fn binding(host: &dyn ClientHost, id: &str) -> Option<(String, u32)> {
    let declared = model::declared_key(id)?;
    match host.mod_key("jei_hzn", id) {
        Some((key, modifiers)) => Some((key, modifiers.bits)),
        None => Some((declared.key.to_owned(), declared.modifiers)),
    }
}

/// Whether a press of `key` (without its `key.keyboard.` prefix) with
/// `modifiers` is the mod's binding `id`. Shift, control and alt decide it;
/// super and the lock bits are ignored, since Controls can't bind them.
pub(crate) fn is_pressed(host: &dyn ClientHost, key: &str, modifiers: u32, id: &str) -> bool {
    let Some((bound, wanted)) = binding(host, id) else {
        return false;
    };
    let bound = bound.strip_prefix("key.keyboard.").unwrap_or(&bound);
    if bound == "unknown" || bound != key {
        return false;
    }
    // A binding on a modifier key itself must not ask for that modifier: the
    // game reports shift held while the shift key is pressed.
    let own = match bound {
        "left.shift" | "right.shift" => 1,
        "left.control" | "right.control" => 2,
        "left.alt" | "right.alt" => 4,
        _ => 0,
    };
    (wanted & 7) == (modifiers & 7 & !own)
}

/// The next of JEI's three search modes (`SearchMode`).
fn next_mode(mode: model::Mode) -> model::Mode {
    match mode {
        model::Mode::Enabled => model::Mode::RequirePrefix,
        model::Mode::RequirePrefix => model::Mode::Disabled,
        model::Mode::Disabled => model::Mode::Enabled,
    }
}

pub(crate) fn in_rect(mouse: [f32; 2], rect: Rect) -> bool {
    model::inside((mouse[0], mouse[1]), rect)
}

pub(crate) fn hit(hits: &[(Rect, Target)], mouse: [f32; 2]) -> Option<Target> {
    hits.iter()
        .rev()
        .find(|(rect, _)| in_rect(mouse, *rect))
        .map(|(_, target)| *target)
}

pub(crate) fn read(host: &dyn ClientHost, name: &str) -> String {
    ConfigPath::new(name)
        .ok()
        .and_then(|path| host.data_files().read(&path).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default()
}

fn write(host: &dyn ClientHost, name: &str, bytes: &[u8]) {
    if let Ok(path) = ConfigPath::new(name) {
        if let Err(err) = host.data_files().write(&path, bytes) {
            eprintln!("JEI could not save {name}: {err:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_is_utf8_safe_and_bounded() {
        let mut state = State::default();
        state.insert(&"ä".repeat(140));
        assert_eq!(state.search.chars().count(), 128);
        state.selection = true;
        state.insert("é\n");
        assert_eq!(state.search, "é");
    }

    #[test]
    fn the_configuration_panel_lists_every_setting_once() {
        let state = State::default();
        let rows = state.setting_rows(false);
        assert_eq!(rows.len(), 20);
        assert_eq!(rows[19].0, "Close");
        assert_eq!(rows[18].0, "Keys");
        assert_eq!(rows[17].0, "Hidden ingredients");
        assert_eq!(rows[16].0, "Sort order");
        assert_eq!(rows[15].0, "Reset to defaults");
        assert_eq!(rows[14].0, "Tags in tooltips");
        assert_eq!(rows[8].0, "Hide when not searching");
        assert!(rows[19].1.is_empty(), "the close row has no value");
        assert!(rows[18].1.is_empty(), "the keys row has no value");
        assert!(rows[15].1.is_empty(), "the reset row has no value");
        assert_eq!(rows[16].1, "Creative", "the list starts in creative order");
        assert_eq!(rows[17].1, "0", "no ingredient is hidden by default");
        assert_eq!(rows[14].1, "–", "tags stay out of the tooltip by default");
        for row in &rows[..14] {
            assert!(!row.1.is_empty(), "{} shows no value", row.0);
        }
        // The click handler's indices must be the drawing's indices.
        assert_eq!(rows[7].0, "Background");
        assert_eq!(rows[9].0, "Search tooltips");
        assert_eq!(rows[13].0, "Search creative tabs");
    }

    #[test]
    fn the_wildcard_hide_adds_without_toggling() {
        let mut hidden = model::Hidden::default();
        hidden.insert("minecraft:potion[potion=water]");
        hidden.insert("minecraft:potion[potion=water]");
        assert_eq!(hidden.len(), 1, "the same key is not added twice");
        hidden.insert("minecraft:potion[potion=thick]");
        assert_eq!(hidden.len(), 2);
        assert!(
            !hidden.toggle("minecraft:potion[potion=water]"),
            "the single toggle still takes one away"
        );
        assert_eq!(hidden.len(), 1);
    }

    #[test]
    fn hiding_an_ingredient_toggles_and_clears() {
        let mut hidden = model::Hidden::default();
        assert!(!hidden.contains("minecraft:dirt"));
        assert!(hidden.toggle("minecraft:dirt"));
        assert!(hidden.contains("minecraft:dirt"));
        assert_eq!(hidden.len(), 1);
        assert!(!hidden.toggle("minecraft:dirt"), "a second click shows it");
        assert!(!hidden.contains("minecraft:dirt"));
        hidden.toggle("minecraft:stone");
        hidden.clear();
        assert!(hidden.is_empty());
        // The file round-trips, comments ignored.
        let parsed = model::Hidden::parse("# notes\nminecraft:dirt\n\n");
        assert_eq!(parsed.keys, ["minecraft:dirt"]);
        assert_eq!(
            model::Hidden::parse(&parsed.write()).keys,
            ["minecraft:dirt"]
        );
    }

    #[test]
    fn pausing_the_cycling_freezes_the_clock() {
        let state = State::default();
        assert_ne!(state.now(), 0);
        let mut state = State::default();
        state.cycling_frozen = Some(1_000);
        assert_eq!(state.now(), 1_000);
        assert_eq!(state.now(), 1_000, "a frozen clock does not move");
    }

    #[test]
    fn the_search_history_walks_back_and_forward() {
        let mut state = State::default();
        state.search = "stone".to_owned();
        state.remember_search();
        state.search = "dirt".to_owned();
        state.remember_search();
        state.search.clear();
        state.turn_history(-1);
        assert_eq!(state.search, "stone", "back to the older search");
        state.turn_history(1);
        assert_eq!(state.search, "dirt", "forward again");
        state.turn_history(1);
        assert_eq!(state.search, "dirt", "the newest search holds");
    }

    #[test]
    fn the_panel_shows_the_stored_values() {
        let mut state = State::default();
        state.settings.cheat = true;
        state.background = Background::Grid;
        let rows = state.setting_rows(false);
        assert_eq!(rows[1].1, "✓");
        // Bookmarks default to on, the cheat mode does not.
        assert_eq!(rows[2].1, "✓");
        assert_eq!(rows[7].1, "Grid");
    }

    #[test]
    fn search_modes_cycle_through_all_three() {
        assert_eq!(next_mode(model::Mode::Enabled), model::Mode::RequirePrefix);
        assert_eq!(next_mode(model::Mode::RequirePrefix), model::Mode::Disabled);
        assert_eq!(next_mode(model::Mode::Disabled), model::Mode::Enabled);
    }
}
