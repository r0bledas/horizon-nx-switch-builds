use mod_api::{ClientHost, ConfigPath, DrawContext, ScreenView};

use crate::catalog::Catalog;
use crate::model::{self, Bookmarks, Category, Lookup, Rect, Screen, Settings, Stack};
use crate::ui::{Background, Region, State, Target, hit, in_rect, read};

const CELL: f32 = 18.0;
const MARGIN: f32 = 6.0;
/// The settings panel's rows are tighter than a plain button: 19 rows have to
/// fit the panel, and their click rectangles must not overlap.
const SETTING_ROW: f32 = 16.0;
const ROW: f32 = 20.0;
const WHITE: u32 = 0xffff_ffff;

impl State {
    pub fn draw(
        &mut self,
        host: &dyn ClientHost,
        screen: &ScreenView<'_>,
        draw: &mut dyn DrawContext,
    ) {
        self.hits.clear();
        self.areas.clear();
        self.mouse = screen.mouse;
        if !self.loaded {
            let settings = read(host, "settings.txt");
            let value = |key: &str| {
                settings
                    .lines()
                    .filter_map(|line| line.split_once('='))
                    .find(|(k, _)| *k == key)
                    .map(|(_, value)| value.to_owned())
            };
            self.settings = Settings::read(value);
            self.background = Background::parse(value("background").as_deref().unwrap_or(""));
            self.bookmarks = Bookmarks::parse(&read(host, "bookmarks.txt"));
            self.hidden = model::Hidden::parse(&read(host, "hidden.txt"));
            self.loaded = true;
        }
        if !self.settings.overlay {
            return;
        }
        if self.catalog.is_none() {
            self.catalog = Some(Catalog::load(host));
            self.stale_filter = true;
        }
        let Some(catalog) = self.catalog.as_ref() else {
            return;
        };
        if self.stale_filter {
            // JEI's "Hide ingredients when not searching": an empty search shows
            // no list at all.
            self.filtered =
                if self.settings.hide_when_not_searching && self.search.trim().is_empty() {
                    Vec::new()
                } else {
                    catalog.ids(
                        &self.search,
                        &self.settings.modes(),
                        &self.hidden,
                        self.settings.sort,
                    )
                };
            self.stale_filter = false;
        }

        let [w, h] = draw.size();
        // What a station screen reports, for the notes: the menu id is not
        // filled for every station, and the title is the other way to name it.
        if screen.slots > 36 {
            let title = screen
                .title
                .and_then(|title| host.text_string(title).ok())
                .unwrap_or_default();
            let text = format!(
                "id={} menu={:?} title={:?} slots={}\n",
                screen.id, screen.menu, title, screen.slots
            );
            if let Ok(path) = ConfigPath::new("station-screen.txt") {
                let previous = host
                    .data_files()
                    .read(&path)
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok());
                if previous.as_deref() != Some(text.as_str()) {
                    let _ = host.data_files().write(&path, text.as_bytes());
                }
            }
        }
        let [left, _, width, _] = screen.rect;
        let right = left + width;
        let mouse = screen.mouse;
        let exclusions = host.screen_exclusion();
        if let Some(grid) = Grid::new(
            [right, MARGIN, w - right, h - MARGIN - ROW],
            true,
            &exclusions,
        ) {
            let row = [grid.area[0], h - MARGIN - ROW, grid.area[2], ROW];
            let search = [row[0], row[1], (row[2] - ROW).max(0.0), ROW];
            let config = [row[0] + search[2], row[1], ROW, ROW];
            if search[2] > 0.0 {
                self.hits.push((search, Target::Search));
                panel_sprite(draw, "search_background_v2", search);
                let color = if self.filtered.is_empty() {
                    0xffff_5555
                } else {
                    WHITE
                };
                let clip = [
                    search[0] + 3.0,
                    search[1],
                    (search[2] - 6.0).max(0.0),
                    search[3],
                ];
                if draw.push_clip(clip).is_ok() {
                    let width = draw.text_width(&self.search);
                    let at = [
                        clip[0] + 1.0 - (width - clip[2] + 3.0).max(0.0),
                        search[1] + 6.0,
                    ];
                    if self.searching && self.selection {
                        draw.fill([at[0], at[1] - 1.0, width, 10.0], 0xff40_5088);
                    }
                    draw.text(&self.search, at, color, true);
                    if self.searching && !self.selection {
                        draw.fill([at[0] + width, at[1], 1.0, 9.0], WHITE);
                    }
                    let _ = draw.pop_clip();
                }
            }
            self.hits.push((config, Target::Config));
            button(draw, config, "", mouse);
            let icon = if self.settings.cheat {
                "icons/config_button_cheat"
            } else {
                "icons/config_button"
            };
            if !draw.sprite(
                &sprite_name(icon),
                [0.0, 0.0, 16.0, 16.0],
                [config[0] + 2.0, config[1] + 2.0, 16.0, 16.0],
                None,
            ) {
                center(draw, "⚙", config, WHITE);
            }
            let list = &self.filtered;
            self.list_page = self
                .list_page
                .min(model::pages(list.len(), grid.cells.len()) - 1);
            grid.draw(
                draw,
                mouse,
                catalog,
                list,
                self.list_page,
                Region::List,
                self.background,
                &mut self.hits,
            );
            self.areas
                .push((grid.area, Region::List, grid.cells.len(), list.len()));
        }

        if self.settings.bookmarks && !self.bookmarks.keys.is_empty() {
            let room = if self.history_open {
                h / 2.0 - MARGIN
            } else {
                h - MARGIN - ROW
            };
            if let Some(grid) = Grid::new([0.0, MARGIN, left, room], false, &exclusions) {
                let ids: Vec<_> = self
                    .bookmarks
                    .keys
                    .iter()
                    .filter_map(|k| catalog.by_key(k))
                    .collect();
                self.bookmark_page = self
                    .bookmark_page
                    .min(model::pages(ids.len(), grid.cells.len()) - 1);
                grid.draw(
                    draw,
                    mouse,
                    catalog,
                    &ids,
                    self.bookmark_page,
                    Region::Bookmarks,
                    self.background,
                    &mut self.hits,
                );
                self.areas
                    .push((grid.area, Region::Bookmarks, grid.cells.len(), ids.len()));
            }
        }

        if self.history_open && !self.lookup_history.is_empty() {
            let top = if self.settings.bookmarks && !self.bookmarks.keys.is_empty() {
                h / 2.0
            } else {
                MARGIN
            };
            if let Some(grid) = Grid::new(
                [0.0, top, left, h - top - ROW - 2.0 * MARGIN],
                false,
                &exclusions,
            ) {
                let ids: Vec<_> = self
                    .lookup_history
                    .iter()
                    .filter_map(|k| catalog.by_key(k))
                    .collect();
                self.lookup_page = self
                    .lookup_page
                    .min(model::pages(ids.len(), grid.cells.len()) - 1);
                grid.draw(
                    draw,
                    mouse,
                    catalog,
                    &ids,
                    self.lookup_page,
                    Region::History,
                    self.background,
                    &mut self.hits,
                );
                self.areas
                    .push((grid.area, Region::History, grid.cells.len(), ids.len()));
            }
        }

        if left >= 46.0 && h > ROW + MARGIN {
            for (index, (name, enabled, target)) in [
                ("bookmark", self.settings.bookmarks, Target::Bookmarks),
                ("history", self.history_open, Target::History),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = [MARGIN + index as f32 * 22.0, h - ROW - MARGIN, ROW, ROW];
                button(draw, rect, "", mouse);
                let state = if enabled { "enabled" } else { "disabled" };
                let _ = icon(
                    draw,
                    &format!("icons/{name}_button_{state}"),
                    [16.0, 16.0],
                    rect,
                );
                self.hits.push((rect, target));
            }
        }

        if self.recipes.is_open() && w >= 138.0 && h >= 105.0 {
            let panel_w = w.min(198.0).floor();
            let panel_h = (h - 58.0).clamp(82.0, 300.0).min(h - 26.0).floor();
            let panel = [
                ((w - panel_w) / 2.0).floor(),
                ((h - panel_h) / 2.0).floor(),
                panel_w,
                panel_h,
            ];
            let clock = self.now();
            let per = draw_recipes(
                host,
                draw,
                screen,
                catalog,
                &mut self.recipes,
                panel,
                &mut self.hits,
                clock,
            );
            self.areas
                .push((panel, Region::Recipes, per, self.recipes.recipes().len()));
        }

        if self.config_open {
            let panel = [(w - 340.0) / 2.0, (h - 221.0) / 2.0, 340.0, 221.0];
            self.hits.clear();
            self.hits.push((panel, Target::Panel));
            panel_sprite(draw, "gui_background_v2", panel);
            if self.keys_page {
                // The mod's own key list (JEI's keys page): every binding, with
                // the key the player chose; binding stays in Options > Controls.
                let panel = [(w - 400.0) / 2.0, (h - 221.0) / 2.0, 400.0, 221.0];
                self.hits.clear();
                self.hits.push((panel, Target::Panel));
                panel_sprite(draw, "gui_background_v2", panel);
                text_center(
                    draw,
                    &translated(host, "jei.keys", "Keys (bind them in Options > Controls)"),
                    [panel[0], panel[1] + 4.0, panel[2], ROW],
                    0xff40_4040,
                    false,
                );
                let mut line = 0usize;
                for key in model::KEYS.iter() {
                    let Some((bound, modifiers)) = crate::ui::binding(host, key.id) else {
                        continue;
                    };
                    let bound = bound.strip_prefix("key.keyboard.").unwrap_or(&bound);
                    let bound = bound.strip_prefix("key.mouse.").unwrap_or(bound);
                    if bound == "unknown" {
                        continue;
                    }
                    let (column, row) = if line < 9 {
                        (0.0, line)
                    } else {
                        (1.0, line - 9)
                    };
                    line += 1;
                    let label = translated(host, key.label, key.id);
                    let short: String = label.chars().take(15).collect();
                    let cell = [
                        panel[0] + 6.0 + column * 198.0,
                        panel[1] + 26.0 + row as f32 * 21.0,
                        188.0,
                        ROW,
                    ];
                    draw.text(&short, [cell[0] + 2.0, cell[1] + 4.0], 0xff40_4040, false);
                    let binding = format!("{}{}", modifier_prefix(modifiers), key_name(bound));
                    let x = cell[0] + cell[2] - draw.text_width(&binding) - 2.0;
                    draw.text(&binding, [x, cell[1] + 4.0], 0xff20_6090, false);
                }
                let back = [panel[0] + 6.0, panel[1] + panel[3] - 24.0, 188.0, ROW];
                button(draw, back, "Back", mouse);
                self.hits.push((back, Target::Setting(99)));
                return;
            }
            text_center(
                draw,
                &translated(host, "jei.config", "JEI Configuration"),
                [panel[0], panel[1] + 4.0, panel[2], ROW],
                0xff40_4040,
                false,
            );
            let german = host
                .client_session()
                .client_language()
                .is_some_and(|lang| lang.starts_with("de"));
            // The panel's own search box, as JEI's config has one.
            let field = [panel[0] + 8.0, panel[1] + 20.0, panel[2] - 16.0, ROW];
            panel_sprite(draw, "search_background_v2", field);
            let shown = if self.config_filter.is_empty() && !self.config_filtering {
                translated(host, "jei.config.search", "Search the settings")
            } else {
                self.config_filter.clone()
            };
            draw.text(&shown, [field[0] + 3.0, field[1] + 4.0], 0xff40_4040, false);
            self.hits.push((field, Target::ConfigFilter));
            // Two columns: nine switches and the background on the left, the
            // search modes, reset, hidden and Close on the right; the filter
            // hides rows and compacts what stays.
            let filter = self.config_filter.to_lowercase();
            let mut hovered: Option<&'static str> = None;
            let mut shown_rows = 0usize;
            for (index, (label, value)) in self.setting_rows(german).iter().enumerate() {
                if !filter.is_empty()
                    && !label.to_lowercase().contains(&filter)
                    && !value.to_lowercase().contains(&filter)
                {
                    continue;
                }
                let (column, line) = if shown_rows < 10 {
                    (0.0, shown_rows)
                } else {
                    (1.0, shown_rows - 10)
                };
                shown_rows += 1;
                let row = [
                    panel[0] + 8.0 + column * 170.0,
                    panel[1] + 42.0 + line as f32 * 17.0,
                    158.0,
                    SETTING_ROW,
                ];
                let text = if value.is_empty() {
                    label.clone()
                } else {
                    format!("{label}  {value}")
                };
                button(draw, row, &text, mouse);
                self.hits.push((row, Target::Setting(index)));
                if in_rect(mouse, row) {
                    // JEI's per-option help, along the panel's foot.
                    hovered = Some(State::setting_help(index, german));
                }
            }
            if let Some(help) = hovered {
                // JEI's per-option help takes the title's line while the mouse
                // rests on a row: the panel's foot is the last row's own place.
                draw.fill(
                    [panel[0] + 2.0, panel[1] + 2.0, panel[2] - 4.0, ROW + 2.0],
                    0xffc6_c6c6,
                );
                text_center(
                    draw,
                    help,
                    [panel[0], panel[1] + 4.0, panel[2], ROW],
                    0xff40_4040,
                    false,
                );
            }
        }

        if let Some(Target::Item(id)) = hit(&self.hits, mouse) {
            if let Some(entry) = catalog.entries.get(id as usize) {
                let _ = draw.gui_tooltip(
                    &entry.tooltip_lines(host, self.settings.mod_name, self.settings.tooltip_tags),
                    mouse,
                );
            }
        }
        if let Some((status, at)) = &self.status {
            if at.elapsed().as_secs() < 4 {
                center(draw, status, [0.0, h - 18.0, w, 14.0], 0xffff_5555);
            }
        }
    }
}

fn translated(host: &dyn ClientHost, key: &str, fallback: &str) -> String {
    host.translate(key)
        .filter(|text| text != key)
        .unwrap_or_else(|| fallback.to_owned())
}

fn sprite_name(name: &str) -> String {
    format!("jei_hzn:gui/sprites/{name}")
}

fn panel_sprite(draw: &mut dyn DrawContext, name: &str, rect: Rect) {
    draw.gui_nine_slice(&sprite_name(name), rect, WHITE);
}

fn icon(draw: &mut dyn DrawContext, name: &str, size: [f32; 2], [x, y, w, h]: Rect) -> bool {
    let [iw, ih] = size;
    draw.sprite(
        &sprite_name(name),
        [0.0, 0.0, iw, ih],
        [
            (x + (w - iw) / 2.0).floor(),
            (y + (h - ih) / 2.0).floor(),
            iw,
            ih,
        ],
        None,
    )
}

fn center(draw: &mut dyn DrawContext, text: &str, [x, y, w, h]: Rect, color: u32) {
    text_center(draw, text, [x, y, w, h], color, true);
}

fn text_center(
    draw: &mut dyn DrawContext,
    text: &str,
    [x, y, w, h]: Rect,
    color: u32,
    shadow: bool,
) {
    draw.text(
        text,
        [
            (x + (w - draw.text_width(text)) / 2.0).floor(),
            (y + (h - 8.0) / 2.0).floor(),
        ],
        color,
        shadow,
    );
}

fn button(draw: &mut dyn DrawContext, rect: Rect, text: &str, mouse: [f32; 2]) {
    let name = if in_rect(mouse, rect) {
        "button_highlight_v2"
    } else {
        "button_enabled_v2"
    };
    panel_sprite(draw, name, rect);
    if !text.is_empty() {
        center(draw, text, rect, WHITE);
    }
}

struct Grid {
    area: Rect,
    cells: Vec<Rect>,
}

impl Grid {
    fn new([x, y, w, h]: Rect, right: bool, exclusions: &[Rect]) -> Option<Self> {
        let w = w - 2.0 * MARGIN;
        let cols = (w / CELL).floor().min(9.0) as usize;
        let rows = ((h - ROW - MARGIN) / CELL).floor().min(16.0) as usize;
        if cols == 0 || rows == 0 {
            return None;
        }
        let width = cols as f32 * CELL;
        let x = x + MARGIN + if right { w - width } else { 0.0 };
        let area = [x, y, width, ROW + rows as f32 * CELL];
        let mut cells = Vec::with_capacity(cols * rows);
        for row in 0..rows {
            for col in 0..cols {
                let cell = [
                    x + col as f32 * CELL,
                    y + ROW + row as f32 * CELL,
                    CELL,
                    CELL,
                ];
                if !exclusions.iter().any(|r| {
                    cell[0] < r[0] + r[2]
                        && r[0] < cell[0] + cell[2]
                        && cell[1] < r[1] + r[3]
                        && r[1] < cell[1] + cell[3]
                }) {
                    cells.push(cell);
                }
            }
        }
        (!cells.is_empty()).then_some(Self { area, cells })
    }

    fn draw(
        &self,
        draw: &mut dyn DrawContext,
        mouse: [f32; 2],
        catalog: &Catalog,
        items: &[u32],
        page: usize,
        region: Region,
        background: Background,
        hits: &mut Vec<(Rect, Target)>,
    ) {
        let [x, y, w, _] = self.area;
        hits.push((self.area, Target::Panel));
        self.draw_background(draw, region, background);
        if w >= 36.0 {
            page_row(
                draw,
                mouse,
                [x, y, w, ROW],
                page,
                model::pages(items.len(), self.cells.len()),
                hits,
                region,
            );
        }
        for (&cell, &id) in self
            .cells
            .iter()
            .zip(items.iter().skip(page * self.cells.len()))
        {
            draw_item(draw, mouse, catalog, cell, Stack::one(id), hits);
        }
    }

    fn draw_background(&self, draw: &mut dyn DrawContext, region: Region, background: Background) {
        let [x, y, w, h] = self.area;
        let (frame, slot) = if matches!(region, Region::Bookmarks | Region::History) {
            (
                "bookmark_list_background_v2",
                "bookmark_list_slot_background_v2",
            )
        } else {
            (
                "ingredient_list_background_v2",
                "ingredient_list_slot_background_v2",
            )
        };
        let bounds = [x - 4.0, y - 4.0, w + 8.0, h + 8.0];
        match background {
            Background::None => {}
            Background::Border => {
                let [x, y, w, h] = bounds;
                for edge in [
                    [x, y, w, 4.0],
                    [x, y + h - 4.0, w, 4.0],
                    [x, y + 4.0, 4.0, h - 8.0],
                    [x + w - 4.0, y + 4.0, 4.0, h - 8.0],
                ] {
                    if draw.push_clip(edge).is_ok() {
                        panel_sprite(draw, frame, bounds);
                        let _ = draw.pop_clip();
                    }
                }
            }
            Background::Panel => {
                panel_sprite(draw, frame, bounds);
                panel_sprite(draw, slot, [x, y + ROW, w, h - ROW]);
            }
            Background::Grid => {
                panel_sprite(draw, frame, bounds);
                for &cell in &self.cells {
                    panel_sprite(draw, slot, cell);
                }
            }
        }
    }
}

fn page_row(
    draw: &mut dyn DrawContext,
    mouse: [f32; 2],
    rect: Rect,
    page: usize,
    pages: usize,
    hits: &mut Vec<(Rect, Target)>,
    region: Region,
) {
    let [x, y, w, h] = rect;
    draw.fill(
        [x + h - 2.0, y + 1.0, (w - 2.0 * h + 4.0).max(0.0), h - 2.0],
        0x3000_0000,
    );
    center(draw, &format!("{}/{}", page + 1, pages), rect, WHITE);
    for (dx, arrow, delta) in [
        (0.0, "icons/arrow_previous_v2", -1),
        (w - h + 2.0, "icons/arrow_next_v2", 1),
    ] {
        let button_rect = [x + dx, y + 1.0, h - 2.0, h - 2.0];
        if pages > 1 {
            button(draw, button_rect, "", mouse);
        } else {
            panel_sprite(draw, "button_disabled_v2", button_rect);
        }
        let _ = icon(draw, arrow, [9.0, 7.0], button_rect);
        hits.push((button_rect, Target::Page(region, delta)));
    }
}

fn draw_item(
    draw: &mut dyn DrawContext,
    mouse: [f32; 2],
    catalog: &Catalog,
    rect: Rect,
    stack: Stack,
    hits: &mut Vec<(Rect, Target)>,
) {
    let Some(entry) = catalog.entries.get(stack.id as usize) else {
        return;
    };
    let [x, y, w, h] = rect;
    if in_rect(mouse, rect) {
        draw.fill(rect, 0x70ff_ffff);
    }
    let mut item = entry.stack.clone();
    if stack.damage != 0 {
        item.set_damage(stack.damage);
    }
    let _ = draw.item_stack(&item, [x + 1.0, y + 1.0], w.min(h) - 2.0);
    if stack.count > 1 {
        let value = stack.count.to_string();
        draw.text(
            &value,
            [x + w - draw.text_width(&value) - 1.0, y + h - 9.0],
            WHITE,
            true,
        );
    }
    hits.push((rect, Target::Item(stack.id)));
}

fn draw_recipes(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    view: &ScreenView<'_>,
    catalog: &Catalog,
    screen: &mut Screen,
    panel: Rect,
    hits: &mut Vec<(Rect, Target)>,
    now: u64,
) -> usize {
    let mouse = view.mouse;
    let [x, y, w, h] = panel;
    hits.push((panel, Target::Panel));
    panel_sprite(draw, "gui_background_v2", panel);
    let Some(category) = screen.category() else {
        return 1;
    };
    // Which tabs the open lookup found: a plugin's machine category only shows
    // where the index lists its recipes.
    if let Ok(path) = ConfigPath::new("tabs.txt") {
        let text: String = screen
            .tabs
            .iter()
            .map(|(category, list)| format!("{category:?} recipes={}\n", list.len()))
            .collect();
        let _ = host.data_files().write(&path, text.as_bytes());
    }
    let from = screen.tab.saturating_sub(3);
    for (slot, (index, (tab, _))) in screen
        .tabs
        .iter()
        .enumerate()
        .skip(from)
        .take((w / 24.0) as usize)
        .enumerate()
    {
        let rect = [x + slot as f32 * 24.0, y - 22.0, 24.0, 24.0];
        let selected = index == screen.tab;
        let _ = draw.sprite(
            &sprite_name(if selected {
                "tab_selected"
            } else {
                "tab_unselected"
            }),
            [0.0, 0.0, 24.0, 24.0],
            rect,
            None,
        );
        if let Some(entry) = catalog
            .index
            .catalysts(*tab)
            .first()
            .and_then(|id| catalog.entries.get(*id as usize))
        {
            let _ = draw.item_stack(&entry.stack, [rect[0] + 3.0, rect[1] + 1.0], 16.0);
        }
        hits.push((rect, Target::Tab(index)));
    }
    let title = match category {
        Category::Machine(index) => catalog
            .machines
            .get(index)
            .map(|machine| translated(host, &machine.title, &machine.title))
            .unwrap_or_default(),
        _ => category_name(host, category),
    };
    let headline = [x + 19.0, y + 4.0, w - 38.0, 13.0];
    draw.fill(headline, 0x3000_0000);
    center(draw, &title, headline, WHITE);
    hits.push((headline, Target::All));
    for (dx, arrow, delta) in [
        (MARGIN, "icons/arrow_previous_v2", -1),
        (w - MARGIN - 13.0, "icons/arrow_next_v2", 1),
    ] {
        let rect = [x + dx, y + 4.0, 13.0, 13.0];
        if screen.tabs.len() > 1 {
            button(draw, rect, "", mouse);
            hits.push((rect, Target::TurnTab(delta)));
        } else {
            panel_sprite(draw, "button_disabled_v2", rect);
        }
        let _ = icon(draw, arrow, [9.0, 7.0], rect);
    }
    let grid = category == Category::Crafting;
    let row_h = match category {
        Category::Crafting => 66.0,
        Category::Brewing => 73.0,
        Category::Anvil => 49.0,
        Category::Grindstone => 64.0,
        Category::Stonecutting => 46.0,
        Category::Smithing => 40.0,
        _ => 44.0,
    };
    let per = ((h - 40.0) / row_h).floor().max(1.0) as usize;
    let pages = model::pages(screen.recipes().len(), per);
    screen.page = screen.page.min(pages - 1);
    page_row(
        draw,
        mouse,
        [x + MARGIN, y + 18.0, w - 2.0 * MARGIN, 15.0],
        screen.page,
        pages,
        hits,
        Region::Recipes,
    );

    let catalysts = catalog.index.catalysts(category);
    if x >= 23.0 && !catalysts.is_empty() {
        let panel = [
            x - 23.0,
            y + 3.0,
            26.0,
            (catalysts.len().min(6) as f32) * CELL + 8.0,
        ];
        panel_sprite(draw, "catalyst_tab_v2", panel);
        hits.push((panel, Target::Panel));
        for (i, &id) in catalysts.iter().take(6).enumerate() {
            let slot = [panel[0] + 4.0, panel[1] + 4.0 + i as f32 * CELL, CELL, CELL];
            panel_sprite(draw, "recipe_catalyst_slot_background_v2", slot);
            draw_item(draw, mouse, catalog, slot, Stack::one(id), hits);
        }
    }

    for (row, &index) in screen
        .recipes()
        .iter()
        .skip(screen.page * per)
        .take(per)
        .enumerate()
    {
        let recipe = &catalog.index.recipes[index];
        let body_w = match category {
            Category::Crafting => 124.0,
            Category::Brewing => 122.0,
            Category::Anvil => 133.0,
            Category::Grindstone => 81.0,
            Category::Stonecutting => 90.0,
            Category::Smithing => 116.0,
            _ => (recipe.inputs.len().clamp(1, 5) as f32 * CELL + 65.0).max(90.0),
        };
        let body = [
            x + ((w - body_w) / 2.0).floor(),
            y + 35.0 + row as f32 * row_h,
            body_w,
            row_h - 4.0,
        ];
        panel_sprite(draw, "single_recipe_background_v2", body);
        hits.push((body, Target::Body(index)));
        // The transfer button sits on every recipe body, whichever station draws
        // it: the category branches below all end in `continue`. The recipe's own
        // category decides its station, not the tab's.
        let station = recipe.category.unwrap_or(category);
        let transferable = match station {
            Category::Machine(index) => {
                view.menu.is_some()
                    && catalog
                        .machines
                        .get(index)
                        .is_some_and(|machine| machine.transfer_menu.as_deref() == view.menu)
            }
            _ => supports_transfer(host, catalog, view, station),
        };
        if view.id == "inventory" && !recipe.id.is_empty() && transferable {
            let transfer = [
                body[0] + body[2] + 2.0,
                body[1] + body[3] - 15.0,
                13.0,
                13.0,
            ];
            button(draw, transfer, "", mouse);
            let _ = icon(draw, "icons/recipe_transfer", [7.0, 7.0], transfer);
            hits.push((transfer, Target::Transfer(index)));
        }
        if category == Category::Brewing {
            draw_brewing(
                host,
                draw,
                mouse,
                catalog,
                recipe,
                body,
                screen.lookup.and_then(Lookup::focus),
                now,
                hits,
            );
            continue;
        }
        if matches!(category, Category::Anvil | Category::Grindstone) {
            draw_equipment_recipe(
                host,
                draw,
                mouse,
                catalog,
                recipe,
                body,
                screen.lookup.and_then(Lookup::focus),
                now,
                hits,
            );
            continue;
        }
        if matches!(category, Category::Stonecutting | Category::Smithing) {
            draw_station_recipe(
                draw,
                mouse,
                catalog,
                recipe,
                body,
                screen.lookup.and_then(Lookup::focus),
                now,
                hits,
            );
            continue;
        }
        let cols = if grid {
            3
        } else {
            recipe.inputs.len().clamp(1, 5)
        };
        if grid {
            for slot in 0..9 {
                let rect = [
                    body[0] + 4.0 + (slot % 3) as f32 * CELL,
                    body[1] + 4.0 + (slot / 3) as f32 * CELL,
                    CELL,
                    CELL,
                ];
                let _ = icon(draw, "slot", [18.0, 18.0], rect);
            }
        }
        let focus = recipe.focus_link(screen.lookup.and_then(Lookup::focus));
        let outputs_x = body[0] + body[2] - 27.0;
        let middle_y = body[1] + (body[3] - CELL) / 2.0;
        let _ = icon(
            draw,
            "recipe_arrow",
            [22.0, 16.0],
            [outputs_x - 26.0, middle_y, 22.0, CELL],
        );
        for (output, slots) in [(false, &recipe.inputs), (true, &recipe.outputs)] {
            for (slot, choices) in slots
                .iter()
                .take(if output {
                    2
                } else if grid {
                    9
                } else {
                    5
                })
                .enumerate()
            {
                let position = if grid
                    && !output
                    && !recipe.shapeless
                    && recipe.width > 0
                    && recipe.height > 0
                {
                    model::crafting_index(slot, recipe.width, recipe.height)
                } else {
                    slot
                };
                let (sx, sy) = if output {
                    (outputs_x + slot as f32 * CELL, middle_y)
                } else {
                    (
                        body[0] + 4.0 + (position % cols) as f32 * CELL,
                        if grid {
                            body[1] + 4.0 + (position / cols) as f32 * CELL
                        } else {
                            middle_y
                        },
                    )
                };
                let rect = [sx, sy, CELL, CELL];
                if output && grid {
                    let _ = icon(draw, "output_slot", [26.0, 26.0], rect);
                } else if !grid {
                    let _ = icon(draw, "slot", [18.0, 18.0], rect);
                }
                let linked = (output && focus.output) || (!output && focus.inputs.contains(&slot));
                let choice = if linked && !focus.indexes.is_empty() {
                    focus.indexes[model::cycle(focus.indexes.len(), now, 0)]
                } else {
                    model::cycle(choices.len(), now, slot)
                };
                if let Some(&stack) = choices.get(choice) {
                    draw_item(draw, mouse, catalog, rect, stack, hits);
                }
            }
        }

        if recipe.ticks > 0 && !grid {
            let duration = if recipe.item_ticks > 0 {
                model::smelt_count(false, recipe.ticks, recipe.item_ticks)
            } else {
                model::cooking_time(false, recipe.ticks)
            };
            draw.text(
                &duration,
                [body[0] + 4.0, body[1] + body[3] - 11.0],
                0xffaa_aaaa,
                true,
            );
        }
        if recipe.chance > 0.0 {
            draw.text(
                &model::compost_chance(false, recipe.chance),
                [body[0] + 26.0, middle_y + 6.0],
                0xffaa_aaaa,
                true,
            );
        }
    }
    per
}

fn draw_station_recipe(
    draw: &mut dyn DrawContext,
    mouse: [f32; 2],
    catalog: &Catalog,
    recipe: &model::Recipe,
    [left, top, _, _]: Rect,
    focus: Option<u32>,
    now: u64,
    hits: &mut Vec<(Rect, Target)>,
) {
    let stonecutting = recipe.category() == Category::Stonecutting;
    let (inputs, dy, arrow, result): (&[f32], _, _, _) = if stonecutting {
        (&[1.0], 9.0, 26.0, 61.0)
    } else {
        (&[1.0, 19.0, 37.0], 6.0, 61.0, 91.0)
    };
    let (x, y) = (left + 4.0, top + 4.0 + dy);
    let mut link = recipe.focus_link(focus);
    if link.indexes.is_empty() {
        let base = focus.map(|id| catalog.index.base_ingredient(id));
        if base != focus {
            link = recipe.focus_link(base);
        }
    }
    let _ = icon(
        draw,
        "recipe_arrow",
        [22.0, 16.0],
        [x + arrow, y, 22.0, CELL],
    );
    for (slot, &dx) in inputs.iter().enumerate() {
        let rect = [x + dx, y, CELL, CELL];
        let _ = icon(draw, "slot", [18.0, 18.0], rect);
        let choices = &recipe.inputs[slot];
        let index = if link.inputs.contains(&slot) {
            link.index(choices.len(), now)
        } else {
            focus
                .and_then(|focus| choices.iter().position(|stack| stack.id == focus))
                .unwrap_or_else(|| model::cycle(choices.len(), now, slot))
        };
        if let Some(&stack) = choices.get(index) {
            draw_item(draw, mouse, catalog, rect, stack, hits);
        }
    }
    let rect = [x + result, y, CELL, CELL];
    if stonecutting {
        let _ = icon(draw, "output_slot", [26.0, 26.0], rect);
    } else {
        let _ = icon(draw, "slot", [18.0, 18.0], rect);
    }
    let outputs = &recipe.outputs[0];
    if let Some(&stack) = outputs.get(link.index(outputs.len(), now)) {
        draw_item(draw, mouse, catalog, rect, stack, hits);
    }
}

fn draw_equipment_recipe(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    mouse: [f32; 2],
    catalog: &Catalog,
    recipe: &model::Recipe,
    [left, top, width, _]: Rect,
    focus: Option<u32>,
    now: u64,
    hits: &mut Vec<(Rect, Target)>,
) {
    let (x, y) = (left + 4.0, top + 4.0);
    let anvil = recipe.category() == Category::Anvil;
    let (spots, arrow) = if anvil {
        ([(0.0, 0.0), (49.0, 0.0), (107.0, 0.0)], (76.0, 1.0))
    } else {
        ([(0.0, 0.0), (0.0, 23.0), (51.0, 12.0)], (20.0, 12.0))
    };
    let link = recipe.focus_link(focus);
    let mut shown_output = 0;
    for (index, (dx, dy)) in spots.into_iter().enumerate() {
        let output = index == 2;
        let rect = [x + dx, y + dy, CELL, CELL];
        if output && !anvil {
            let _ = icon(draw, "output_slot", [26.0, 26.0], rect);
        } else {
            let _ = icon(draw, "slot", [18.0, 18.0], rect);
        }
        let slots = if output {
            &recipe.outputs
        } else {
            &recipe.inputs
        };
        let Some(stacks) = slots.get(if output { 0 } else { index }) else {
            continue;
        };
        let linked = if output {
            link.output
        } else {
            link.inputs.contains(&index)
        };
        let index = if linked {
            link.index(stacks.len(), now)
        } else {
            focus
                .and_then(|id| stacks.iter().position(|stack| stack.id == id))
                .unwrap_or_else(|| model::cycle(stacks.len(), now, 0))
        };
        if let Some(&stack) = stacks.get(index) {
            draw_item(draw, mouse, catalog, rect, stack, hits);
            if output {
                shown_output = index;
            }
        }
    }
    let _ = icon(
        draw,
        "recipe_arrow",
        [22.0, 16.0],
        [x + arrow.0, y + arrow.1, 22.0, 16.0],
    );
    if anvil {
        let _ = icon(
            draw,
            "recipe_plus_sign",
            [13.0, 13.0],
            [x + 27.0, y + 2.0, 13.0, 13.0],
        );
        let cost = recipe
            .costs
            .get(shown_output)
            .copied()
            .unwrap_or(recipe.cost);
        if cost > 0 {
            let affordable = host.local_player().and_then(|player| {
                let backend = mod_api::backend_of(host)?;
                if backend.player_is_creative(player)? {
                    Some(true)
                } else {
                    Some(cost < 40 && backend.player_experience(player)?.level >= cost as i32)
                }
            });
            let color = match affordable {
                Some(true) => 0xff80_ff20,
                Some(false) => 0xffff_6060,
                None => 0xff55_5555,
            };
            let label = translated(host, "container.repair.cost", "Enchantment Cost: %s")
                .replace("%1$s", &cost.to_string())
                .replace("%s", &cost.to_string());
            draw.text(
                &label,
                [left + width - 7.0 - draw.text_width(&label), y + 27.0],
                color,
                true,
            );
        }
    } else if recipe.cost > 0 {
        let label = translated(
            host,
            "gui.jei.category.grindstone.experience",
            "%s to %s XP",
        );
        let values = [
            recipe.cost.to_string(),
            recipe.cost.saturating_mul(2).to_string(),
        ];
        let label = label
            .replace("%1$s", &values[0])
            .replace("%2$s", &values[1])
            .replacen("%s", &values[0], 1)
            .replacen("%s", &values[1], 1);
        draw.text(
            &label,
            [left + width - 5.0 - draw.text_width(&label), y + 43.0],
            0xff55_5555,
            true,
        );
    }
}

fn draw_brewing(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    mouse: [f32; 2],
    catalog: &Catalog,
    recipe: &model::Recipe,
    [left, top, _, _]: Rect,
    focus: Option<u32>,
    now: u64,
    hits: &mut Vec<(Rect, Target)>,
) {
    let (x, y) = (left + 4.0, top + 4.0);
    for (sprite, dx, dy, w, h) in [
        ("brewing_stand_background_v2", 0.0, 1.0, 64.0, 60.0),
        ("brewing_stand_blaze_heat", 5.0, 30.0, 18.0, 4.0),
    ] {
        let _ = icon(draw, sprite, [w, h], [x + dx, y + dy, w, h]);
    }
    let arrow_height = (now % 20_000 / 50) as f32 * 27.0 / 400.0;
    if arrow_height >= 1.0 {
        let _ = draw.sprite(
            &sprite_name("brewing_stand_arrow"),
            [0.0, 0.0, 7.0, arrow_height],
            [x + 43.0, y + 3.0, 7.0, arrow_height],
            None,
        );
    }
    const BUBBLES: [f32; 7] = [28.0, 23.0, 18.0, 13.0, 9.0, 5.0, 0.0];
    let bubbles = BUBBLES[(now / 100 % BUBBLES.len() as u64) as usize];
    if bubbles > 0.0 {
        let offset = 28.0 - bubbles;
        let _ = draw.sprite(
            &sprite_name("brewing_stand_bubbles"),
            [0.0, offset, 11.0, bubbles],
            [x + 9.0, y + 1.0 + offset, 11.0, bubbles],
            None,
        );
    }

    let choice = |stacks: &[Stack]| {
        let active = focus.and_then(|id| stacks.iter().find(|stack| stack.id == id));
        active
            .or_else(|| stacks.get(model::cycle(stacks.len(), now, 0)))
            .copied()
    };
    if let Some(input) = recipe.inputs.first().and_then(|slot| choice(slot)) {
        for (dx, dy) in [(1.0, 37.0), (24.0, 44.0), (47.0, 37.0)] {
            draw_item(
                draw,
                mouse,
                catalog,
                [x + dx - 1.0, y + dy - 1.0, CELL, CELL],
                input,
                hits,
            );
        }
    }
    if let Some(reagent) = recipe.inputs.get(1).and_then(|slot| choice(slot)) {
        draw_item(
            draw,
            mouse,
            catalog,
            [x + 23.0, y + 2.0, CELL, CELL],
            reagent,
            hits,
        );
    }
    let result = [x + 80.0, y + 2.0, CELL, CELL];
    let _ = icon(draw, "slot", [18.0, 18.0], result);
    if let Some(output) = recipe.outputs.first().and_then(|slot| choice(slot)) {
        draw_item(draw, mouse, catalog, result, output, hits);
    }
    let step = if recipe.steps == u32::MAX {
        "?".to_owned()
    } else {
        recipe.steps.to_string()
    };
    let steps = translated(host, "gui.jei.category.brewing.steps", "Steps: %s")
        .replace("%1$s", &step)
        .replace("%s", &step);
    draw.text(&steps, [x + 70.0, y + 28.0], 0xff55_5555, false);
}

fn supports_transfer(
    host: &dyn ClientHost,
    catalog: &Catalog,
    view: &ScreenView<'_>,
    category: Category,
) -> bool {
    use Category::*;
    match category {
        Crafting => matches!(
            view.menu,
            None | Some("minecraft:crafting" | "minecraft:crafter_3x3")
        ),
        // Every other station moves the recipe's items into its own screen.
        Campfire | Compostable | Machine(_) => false,
        // The menu's id names the station where the screen reports one; a screen
        // that reports none (the stonecutter here) is matched by its title,
        // which is the station's own name in the player's language.
        _ => {
            (view.menu.is_some() && view.menu == model::station_menu(category))
                || station_title_matches(host, catalog, view, category)
        }
    }
}

/// Whether the open screen's title names the category's station, so a station
/// screen without a menu id still finds its transfer button.
fn station_title_matches(
    host: &dyn ClientHost,
    catalog: &Catalog,
    view: &ScreenView<'_>,
    category: Category,
) -> bool {
    let Some(title) = view.title else {
        return false;
    };
    let Ok(title) = host.text_string(title) else {
        return false;
    };
    category.catalysts().iter().any(|id| {
        let Some(entry) = catalog
            .by_key(id)
            .and_then(|id| catalog.entries.get(id as usize))
        else {
            return false;
        };
        host.hover_name(&entry.stack) == title
    })
}

fn category_name(host: &dyn ClientHost, category: Category) -> String {
    use Category::*;
    if category == Anvil {
        return translated(host, "block.minecraft.anvil", "Anvil");
    }
    if category == Smithing {
        return translated(host, "block.minecraft.smithing_table", "Smithing Table");
    }
    let key = match category {
        Crafting => "craftingTable",
        Stonecutting => "stoneCutter",
        Smelting => "smelting",
        Smoking => "smoking",
        Blasting => "blasting",
        SmeltingFuel => "smelting_fuel",
        SmokingFuel => "smoking_fuel",
        BlastingFuel => "blasting_fuel",
        Campfire => "campfire",
        Brewing => "brewing",
        Anvil => "anvil",
        Grindstone => "grindstone",
        Smithing => "smithing",
        Compostable => "compostable",
        Machine(_) => return String::new(),
    };
    translated(
        host,
        &format!("gui.jei.category.{key}"),
        model::category_title(false, category),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_excludes_collisions_and_refuses_tiny_space() {
        let grid = Grid::new([0., 0., 66., 70.], true, &[[6., 20., 18., 18.]]).unwrap();
        assert_eq!(grid.cells.len(), 5);
        assert!(Grid::new([0., 0., 23., 70.], true, &[]).is_none());
    }
}

/// The key's name as the Controls page shows it (`left.shift` → `Left Shift`).
fn key_name(bound: &str) -> String {
    match bound {
        "left" => return "Left Mouse".to_owned(),
        "right" => return "Right Mouse".to_owned(),
        "middle" => return "Middle Mouse".to_owned(),
        _ => {}
    }
    bound
        .split('.')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The modifiers a binding asks for, as the Controls page writes them.
fn modifier_prefix(modifiers: u32) -> &'static str {
    match (modifiers & 1 != 0, modifiers & 2 != 0, modifiers & 4 != 0) {
        (true, true, true) => "Shift+Ctrl+Alt+",
        (true, true, false) => "Shift+Ctrl+",
        (true, false, true) => "Shift+Alt+",
        (false, true, true) => "Ctrl+Alt+",
        (true, false, false) => "Shift+",
        (false, true, false) => "Ctrl+",
        (false, false, true) => "Alt+",
        _ => "",
    }
}
