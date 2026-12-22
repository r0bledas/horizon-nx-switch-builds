//! AppleSkin for Horizon: a port of AppleSkin (Fabric, Unlicense), following its code.
//!
//! - the saturation, as AppleSkin's golden outlines over the food bar;
//! - the exhaustion, as its dithered strip under the food bar;
//! - what the food in the hand (the off hand when the main one holds nothing edible) would give:
//!   hunger, saturation, and the estimated health, pulsing like AppleSkin's flash;
//! - the same values in a food's tooltip, always or with SHIFT held, as icons or, when the
//!   player asks for it, as two coloured numbers;
//! - the three values on the F3 screen;
//! - the server's exhaustion, saturation and rules, sent to each client (vanilla keeps them to
//!   itself), as AppleSkin does;
//! - a master switch for all of it.
//!
//! The maths, layout and state machines with no game type live in `logic.rs`, which has unit tests
//! (`cargo test`) comparing them with values computed by the original AppleSkin code.
mod icons_data;
mod logic;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use mod_api::client::hud_layout::HeartKind;
use mod_api::text::{TextContent, TextObject, TextStyle};
use mod_api::{
    ClientHost, ClientTickPostEvent, DebugEntry, DebugEntryLinesEvent, DebugGroup, DrawContext,
    ComponentId, Flow, GameRuleValue, GuiDraw, GuiLayerPostEvent, GuiLayerPreEvent, Hand,
    HealthHudEvent, Hooks, Identifier, ItemResource, ItemStack, ItemTooltipEvent, PayloadCodec, PayloadId, PlayerLoggedInEvent,
    PlayerRef, RegisterDebugEntriesEvent, RegisterRuntimeSpritesEvent, RegistrationContext, Registrar,
    RuntimeSprite, ServerHost, ServerTickEvent, SettingChangedEvent, SettingSpec, Tag, Text, TextureAtlas, ToClient,
    VarInt,
};

use crate::logic::{
    argb, can_consume, decode_flags, exhaustion_strip_width, fold_exhaustion, health_icon_range,
    health_increment, hunger_bars, hunger_icon_is_half, hunger_icon_range, needs_send, offsets,
    parse_food, saturation_bars, saturation_cell, saturation_gained, saturation_icon_range,
    saturation_outline_u, sync_flags, up_to_two_decimals, Flash, Food, HudState, Offsets, Track,
    ICON, MAX_EXHAUSTION, MAX_FOOD,
};

// ---------------------------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------------------------

/// The HUD layer that holds the health, armor, food and air rows.
const PLAYER_HEALTH_LAYER: &str = "minecraft:player_health";

/// Vanilla's rows: icons 9 px wide, the food bar's right edge 91 px right of the screen's middle
/// and the health bar's left edge 91 px left of it, both rows' top 39 px above the bottom.
const HALF_WIDTH: f32 = 91.0;
const ABOVE_BOTTOM: f32 = 39.0;

/// AppleSkin's sheet as a GUI sprite of the mod (`textures/icons.png`, 256x256).
const SHEET: &str = "appleskin:gui/icons";

/// Vanilla's HUD sprites, named by path alone.
const FOOD_FULL: &str = "gui/sprites/hud/food_full";
const FOOD_HALF: &str = "gui/sprites/hud/food_half";
const FOOD_EMPTY: &str = "gui/sprites/hud/food_empty";
const FOOD_FULL_HUNGER: &str = "gui/sprites/hud/food_full_hunger";
const FOOD_HALF_HUNGER: &str = "gui/sprites/hud/food_half_hunger";
const FOOD_EMPTY_HUNGER: &str = "gui/sprites/hud/food_empty_hunger";
const HEART_CONTAINER: &str = "gui/sprites/hud/heart/container";
const HEART_FULL: &str = "gui/sprites/hud/heart/full";
const HEART_HALF: &str = "gui/sprites/hud/heart/half";
const HEART_HARDCORE_CONTAINER: &str = "gui/sprites/hud/heart/container_hardcore";
const HEART_HARDCORE_FULL: &str = "gui/sprites/hud/heart/hardcore_full";
const HEART_HARDCORE_HALF: &str = "gui/sprites/hud/heart/hardcore_half";

/// The same food icons as a tooltip's inline sprites name them (the GUI atlas, vanilla's id).
const TIP_FOOD_FULL: &str = "hud/food_full";
const TIP_FOOD_HALF: &str = "hud/food_half";
const TIP_FOOD_FULL_HUNGER: &str = "hud/food_full_hunger";
const TIP_FOOD_HALF_HUNGER: &str = "hud/food_half_hunger";

/// The master switch: with it off, no overlay, tooltip or F3 line is drawn (the estimate keeps running).
const ENABLE_MOD: &str = "enable_mod";
/// The settings' keys: AppleSkin's own options (`appleskin.json5`), in snake case.
const SHOW_FOOD_VALUES_IN_TOOLTIP: &str = "show_food_values_in_tooltip";
const SHOW_FOOD_VALUES_IN_TOOLTIP_ALWAYS: &str = "show_food_values_in_tooltip_always";
/// The tooltip's two lines as numbers instead of icons.
const SHOW_NUMBERS_IN_TOOLTIP: &str = "show_numbers_in_tooltip";
const SHOW_FOOD_VALUES_HUD_OVERLAY: &str = "show_food_values_hud_overlay";
const SHOW_FOOD_VALUES_HUD_OVERLAY_WHEN_OFFHAND: &str = "show_food_values_hud_overlay_when_offhand";
const SHOW_FOOD_HEALTH_HUD_OVERLAY: &str = "show_food_health_hud_overlay";
const SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY: &str = "show_food_exhaustion_hud_underlay";
const SHOW_SATURATION_HUD_OVERLAY: &str = "show_saturation_hud_overlay";
const SHOW_FOOD_DEBUG_INFO: &str = "show_food_debug_info";
const SHOW_VANILLA_ANIMATIONS_OVERLAY: &str = "show_vanilla_animations_overlay";
const MAX_HUD_OVERLAY_FLASH_ALPHA: &str = "max_hud_overlay_flash_alpha";

/// The F3 entry's id: `<mod id>:<path>`.
const DEBUG_ID: &str = "appleskin:food_stats";

/// The channel that carries the server's food state to a client.
const SYNC_ID: &str = "appleskin:food_sync";

/// The settings the player picks (AppleSkin's defaults).
fn settings() -> Vec<SettingSpec> {
    let toggle = |key: &str, default: bool| {
        SettingSpec::toggle(key, format!("appleskin.setting.{key}"), default)
            .tooltip(format!("appleskin.setting.{key}.tooltip"))
    };
    vec![
        toggle(ENABLE_MOD, true),
        toggle(SHOW_FOOD_VALUES_IN_TOOLTIP, true),
        toggle(SHOW_FOOD_VALUES_IN_TOOLTIP_ALWAYS, true),
        toggle(SHOW_NUMBERS_IN_TOOLTIP, false),
        toggle(SHOW_SATURATION_HUD_OVERLAY, true),
        toggle(SHOW_FOOD_VALUES_HUD_OVERLAY, true),
        toggle(SHOW_FOOD_VALUES_HUD_OVERLAY_WHEN_OFFHAND, true),
        toggle(SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY, true),
        toggle(SHOW_FOOD_HEALTH_HUD_OVERLAY, true),
        toggle(SHOW_VANILLA_ANIMATIONS_OVERLAY, true),
        toggle(SHOW_FOOD_DEBUG_INFO, true),
        SettingSpec::range(
            MAX_HUD_OVERLAY_FLASH_ALPHA,
            format!("appleskin.setting.{MAX_HUD_OVERLAY_FLASH_ALPHA}"),
            0.0,
            1.0,
            0.05,
            0.65,
        )
        .tooltip(format!("appleskin.setting.{MAX_HUD_OVERLAY_FLASH_ALPHA}.tooltip")),
    ]
}

/// A survival player: the food bar is drawn for no other (`player.is_creative`, `is_spectator`).
fn survival_player(host: &dyn ClientHost) -> Option<PlayerRef> {
    let player = host.local_player()?;
    if player.is_creative(host).unwrap_or(false) || player.is_spectator(host).unwrap_or(false) {
        return None;
    }
    Some(player)
}

/// The settings read once and kept in the guest: a hook must not read files or cross into the
/// host for every setting on every frame. `setting_changed` clears the cache.
#[derive(Clone, Copy)]
struct Settings {
    enable_mod: bool,
    tooltip: bool,
    tooltip_always: bool,
    numbers: bool,
    hud_values: bool,
    hud_offhand: bool,
    hud_health: bool,
    hud_exhaustion: bool,
    hud_saturation: bool,
    vanilla_animations: bool,
    debug: bool,
    flash_alpha: f32,
}

static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);

fn read_settings(host: &dyn ClientHost) -> Settings {
    let toggle = |key: &str| host.setting_bool(key).unwrap_or(true);
    Settings {
        enable_mod: toggle(ENABLE_MOD),
        tooltip: toggle(SHOW_FOOD_VALUES_IN_TOOLTIP),
        tooltip_always: toggle(SHOW_FOOD_VALUES_IN_TOOLTIP_ALWAYS),
        numbers: toggle(SHOW_NUMBERS_IN_TOOLTIP),
        hud_values: toggle(SHOW_FOOD_VALUES_HUD_OVERLAY),
        hud_offhand: toggle(SHOW_FOOD_VALUES_HUD_OVERLAY_WHEN_OFFHAND),
        hud_health: toggle(SHOW_FOOD_HEALTH_HUD_OVERLAY),
        hud_exhaustion: toggle(SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY),
        hud_saturation: toggle(SHOW_SATURATION_HUD_OVERLAY),
        vanilla_animations: toggle(SHOW_VANILLA_ANIMATIONS_OVERLAY),
        debug: toggle(SHOW_FOOD_DEBUG_INFO),
        flash_alpha: host.setting_f64(MAX_HUD_OVERLAY_FLASH_ALPHA).unwrap_or(0.65) as f32,
    }
}

fn current_settings(host: &dyn ClientHost) -> Settings {
    if let Ok(guard) = SETTINGS.lock() {
        if let Some(s) = *guard {
            return s;
        }
    }
    let s = read_settings(host);
    if let Ok(mut guard) = SETTINGS.lock() {
        *guard = Some(s);
    }
    s
}

fn forget_settings() {
    if let Ok(mut guard) = SETTINGS.lock() {
        *guard = None;
    }
}

/// A toggle's value, on when the game cannot say; every toggle but the master switch is off while
/// the master switch is.
fn on(host: &dyn ClientHost, key: &str) -> bool {
    let s = current_settings(host);
    let value = match key {
        ENABLE_MOD => true,
        SHOW_FOOD_VALUES_IN_TOOLTIP => s.tooltip,
        SHOW_FOOD_VALUES_IN_TOOLTIP_ALWAYS => s.tooltip_always,
        SHOW_NUMBERS_IN_TOOLTIP => s.numbers,
        SHOW_FOOD_VALUES_HUD_OVERLAY => s.hud_values,
        SHOW_FOOD_VALUES_HUD_OVERLAY_WHEN_OFFHAND => s.hud_offhand,
        SHOW_FOOD_HEALTH_HUD_OVERLAY => s.hud_health,
        SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY => s.hud_exhaustion,
        SHOW_SATURATION_HUD_OVERLAY => s.hud_saturation,
        SHOW_VANILLA_ANIMATIONS_OVERLAY => s.vanilla_animations,
        SHOW_FOOD_DEBUG_INFO => s.debug,
        _ => true,
    };
    value && (key == ENABLE_MOD || s.enable_mod)
}

// ---------------------------------------------------------------------------------------------
// The server's food state, sent to the client
// ---------------------------------------------------------------------------------------------

/// What the server tells a client about its player: the exhaustion and the saturation (vanilla
/// sends neither as they move), and two rules the health estimate needs. `flags`: 1 = natural
/// health regeneration is on, 2 = the difficulty is peaceful.
#[derive(PayloadCodec)]
struct FoodSync {
    exhaustion: f32,
    saturation: f32,
    flags: VarInt,
}

static SYNC_TOKEN: OnceLock<ToClient<FoodSync>> = OnceLock::new();

/// Client: what the server last said, None until it does in this world.
#[derive(Clone, Copy)]
struct SyncState {
    exhaustion: f32,
    saturation: f32,
    natural_regeneration: bool,
    peaceful: bool,
}
static SYNC: Mutex<Option<SyncState>> = Mutex::new(None);

/// Server: what each player's client was last told, by uuid.
static LAST_SENT: Mutex<Option<HashMap<u128, (f32, f32, i32)>>> = Mutex::new(None);

fn sync_state() -> Option<SyncState> {
    SYNC.lock().ok().and_then(|s| *s)
}

/// On a server without the mod, what the client works out by itself (see `logic::Track`).
static TRACK: Mutex<Track> = Mutex::new(Track::new());

fn track_state() -> Option<Track> {
    TRACK.lock().ok().map(|t| *t).filter(|t| t.valid)
}

fn forget_track() {
    if let Ok(mut t) = TRACK.lock() {
        t.forget();
    }
}

/// One client tick of the estimate, with the game's own food values of the local player.
fn track_unsynced(level: i32, saturation: f32, count: f32) {
    if let Ok(mut t) = TRACK.lock() {
        t.step(level, saturation, count);
    }
}

// ---------------------------------------------------------------------------------------------
// The HUD's state, read from the game each frame
// ---------------------------------------------------------------------------------------------

static HUD: Mutex<Option<HudState>> = Mutex::new(None);

fn hud_state() -> HudState {
    HUD.lock().ok().and_then(|s| *s).unwrap_or(HudState {
        health: MAX_FOOD as f32,
        max_health: MAX_FOOD as f32,
        ..HudState::default()
    })
}

/// AppleSkin's flash (see `logic::Flash`).
static FLASH: Mutex<Flash> = Mutex::new(Flash::new());

fn tick_flash(max_alpha: f32) {
    if let Ok(mut f) = FLASH.lock() {
        f.tick(max_alpha);
    }
}

fn reset_flash() {
    if let Ok(mut f) = FLASH.lock() {
        f.reset();
    }
}

fn flash_alpha() -> f32 {
    FLASH.lock().map(|f| f.alpha).unwrap_or(0.0)
}

/// The food the player could eat now, read once a tick.
static HELD: Mutex<Option<Food>> = Mutex::new(None);

fn held_food() -> Option<Food> {
    HELD.lock().ok().and_then(|f| *f)
}

/// Whether the client has a world: cleared on leaving it.
static IN_WORLD: AtomicBool = AtomicBool::new(false);

/// The last health estimate, kept while its inputs do not change: the HUD asks every frame, the
/// values change only when the player eats, heals or spends exhaustion.
#[derive(Clone, Copy, PartialEq)]
struct EstimateKey {
    health: u32,
    max_health: u32,
    level: i32,
    saturation: u32,
    exhaustion: u32,
    nutrition: i32,
    food_saturation: u32,
    always: bool,
    rotten: bool,
    regeneration: u32,
    natural_regeneration: bool,
}

static ESTIMATE: Mutex<Option<(EstimateKey, f32)>> = Mutex::new(None);

fn cached_health_increment(
    health: f32,
    max_health: f32,
    level: i32,
    saturation: f32,
    exhaustion: f32,
    held: &Food,
    natural_regeneration: bool,
) -> f32 {
    let key = EstimateKey {
        health: health.to_bits(),
        max_health: max_health.to_bits(),
        level,
        saturation: saturation.to_bits(),
        exhaustion: exhaustion.to_bits(),
        nutrition: held.nutrition,
        food_saturation: held.saturation.to_bits(),
        always: held.always,
        rotten: held.rotten,
        regeneration: held.regeneration.to_bits(),
        natural_regeneration,
    };
    if let Ok(guard) = ESTIMATE.lock() {
        if let Some((last, value)) = *guard {
            if last == key {
                return value;
            }
        }
    }
    let value = health_increment(
        health,
        max_health,
        level,
        saturation,
        exhaustion,
        held,
        natural_regeneration,
    );
    if let Ok(mut guard) = ESTIMATE.lock() {
        *guard = Some((key, value));
    }
    value
}

/// The last icon offsets, kept while their inputs do not change. The tick only matters while the
/// bar shakes, so frames between two ticks reuse the same offsets.
#[derive(Clone, Copy, PartialEq)]
struct OffsetsKey {
    tick: i32,
    health: u32,
    max_health: u32,
    absorption: u32,
    level: i32,
    saturation: u32,
    animate: bool,
}

static OFFSETS: Mutex<Option<(OffsetsKey, Offsets)>> = Mutex::new(None);

fn cached_offsets(hud: &HudState, level: i32, saturation: f32, animate: bool) -> Offsets {
    let shakes = animate && (saturation <= 0.0 || hud.health.ceil() <= 4.0);
    let key = OffsetsKey {
        tick: if shakes { hud.tick } else { 0 },
        health: hud.health.to_bits(),
        max_health: hud.max_health.to_bits(),
        absorption: hud.absorption.to_bits(),
        level,
        saturation: saturation.to_bits(),
        animate,
    };
    if let Ok(guard) = OFFSETS.lock() {
        if let Some((last, value)) = guard.as_ref() {
            if *last == key {
                return value.clone();
            }
        }
    }
    let value = offsets(hud, level, saturation, animate);
    if let Ok(mut guard) = OFFSETS.lock() {
        *guard = Some((key, value.clone()));
    }
    value
}

// ---------------------------------------------------------------------------------------------
// Food values
// ---------------------------------------------------------------------------------------------

/// The food values of `stack`, None when it is not food. `ItemResource::value` is the effective
/// stack value: its own component override, none where it was removed with `!id`, else the item's
/// default from `host.item_default_component` (so a food item added by another mod is read from
/// its `minecraft:food` component too). No extra fallback: it would bring back a removed component
/// and read the item default a second time.
fn food_of(host: &dyn ClientHost, stack: &ItemStack) -> Option<Food> {
    let resource = ItemResource::of(stack);
    let component = |id: &str| -> Option<Tag> {
        let id = ComponentId::new(id)?;
        resource.value(host, &id)
    };
    // Most items are not food: do not read `minecraft:consumable` for them.
    let food = component("minecraft:food")?;
    let consumable = component("minecraft:consumable");
    parse_food(Some(&food), consumable.as_ref())
}

/// The food in `hand`, None for an empty hand or one that holds no food.
fn hand_food(host: &dyn ClientHost, player: PlayerRef, hand: Hand) -> Option<Food> {
    let living = host.living(player.entity())?;
    let stack = living.hand_item(host, hand)?;
    food_of(host, &stack)
}

/// `HeldFoodCache.query`: the main hand's food if it can be eaten, else the off hand's when
/// that is allowed.
fn query_held(host: &dyn ClientHost, level: i32, offhand: bool) -> Option<Food> {
    let player = host.local_player()?;
    let main = hand_food(host, player, Hand::Main).filter(|f| can_consume(level, f));
    if main.is_some() || !offhand {
        return main;
    }
    hand_food(host, player, Hand::Off).filter(|f| can_consume(level, f))
}

// ---------------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------------

/// A 9x9 vanilla sprite at `(x, y)`.
fn vanilla_icon(draw: &mut dyn DrawContext, sprite: &str, x: f32, y: f32, alpha: f32) {
    let _ = draw.sprite(sprite, [0.0, 0.0, ICON, ICON], [x, y, ICON, ICON], Some(argb(alpha)));
}

/// The food bar's right edge and top, on a screen `draw` of the GUI's size.
fn food_bar(draw: &mut dyn DrawContext) -> (f32, f32) {
    let [width, height] = draw.size();
    ((width / 2.0).floor() + HALF_WIDTH, height - ABOVE_BOTTOM)
}

/// The health bar's left edge and top.
fn health_bar(draw: &mut dyn DrawContext) -> (f32, f32) {
    let [width, height] = draw.size();
    ((width / 2.0).floor() - HALF_WIDTH, height - ABOVE_BOTTOM)
}

/// The exhaustion as the bar shows it: the server's when the mod told us, else the client's own
/// estimate (see `Track`), else the game's count folded into a cycle.
fn exhaustion_shown(client_value: f32) -> f32 {
    if let Some(sync) = sync_state()
        && sync.exhaustion.is_finite()
    {
        return sync.exhaustion.max(0.0);
    }
    match track_state() {
        Some(track) if track.exhaustion.is_finite() => track.exhaustion,
        _ => fold_exhaustion(client_value),
    }
}

/// The saturation as the bar shows it: the server's, else the estimate, which follows it down as
/// the exhaustion passes 4 between the packets the game sends. A bad server or estimate value falls
/// back to the game's own saturation rather than hiding the row.
fn saturation_shown(client_value: f32) -> f32 {
    if let Some(sync) = sync_state()
        && sync.saturation.is_finite()
        && sync.saturation >= 0.0
    {
        return sync.saturation;
    }
    match track_state() {
        Some(track) if track.saturation.is_finite() && track.saturation >= 0.0 => track.saturation,
        _ => client_value,
    }
}

/// Whether the values shown are estimates: no mod on the server.
fn estimated() -> bool {
    sync_state().is_none()
}

/// `drawExhaustionOverlay`: the strip behind the food bar, from the right.
fn draw_exhaustion(draw: &mut dyn DrawContext, exhaustion: f32, right: f32, top: f32) {
    let width = exhaustion_strip_width(exhaustion);
    if width <= 0.0 {
        return;
    }
    let _ = draw.sprite(
        SHEET,
        [81.0 - width, 18.0, width, ICON],
        [right - width, top, width, ICON],
        Some(argb(0.75)),
    );
}

/// `drawSaturationOverlay`: AppleSkin's golden outlines, over the icons the saturation covers.
fn draw_saturation(
    draw: &mut dyn DrawContext,
    offsets: &Offsets,
    level: f32,
    gained: f32,
    alpha: f32,
    right: f32,
    top: f32,
) {
    let Some((start, end, modified)) = saturation_icon_range(level, gained) else {
        return;
    };
    for i in start..end.min(offsets.food.len() as i32) {
        if i < 0 {
            continue;
        }
        let (ox, oy) = offsets.food.get(i as usize).copied().unwrap_or((0, 0));
        let u = saturation_outline_u(modified / 2.0 - i as f32);
        let _ = draw.sprite(
            SHEET,
            [u, 0.0, ICON, ICON],
            [right + ox as f32, top + oy as f32, ICON, ICON],
            Some(argb(alpha)),
        );
    }
}

/// `drawHungerOverlay`: the icons the food would fill, their empty slot faint behind.
fn draw_hunger(
    draw: &mut dyn DrawContext,
    offsets: &Offsets,
    restored: i32,
    level: i32,
    alpha: f32,
    rotten: bool,
    right: f32,
    top: f32,
) {
    let Some((start, end, modified)) = hunger_icon_range(level, restored) else {
        return;
    };
    let (empty, half, full) = if rotten {
        (FOOD_EMPTY_HUNGER, FOOD_HALF_HUNGER, FOOD_FULL_HUNGER)
    } else {
        (FOOD_EMPTY, FOOD_HALF, FOOD_FULL)
    };
    for i in start..end.min(offsets.food.len() as i32) {
        if i < 0 {
            continue;
        }
        let (ox, oy) = offsets.food.get(i as usize).copied().unwrap_or((0, 0));
        let (x, y) = (right + ox as f32, top + oy as f32);
        vanilla_icon(draw, empty, x, y, alpha * 0.25);
        let is_half = i * 2 + 1 == modified;
        vanilla_icon(draw, if is_half { half } else { full }, x, y, alpha);
    }
}

/// `drawHealthOverlay`: the hearts the food would heal, their container faint behind.
fn draw_health(
    draw: &mut dyn DrawContext,
    offsets: &Offsets,
    health: f32,
    modified: f32,
    alpha: f32,
    hardcore: bool,
    left: f32,
    top: f32,
) {
    let Some((start, end, fixed)) = health_icon_range(health, modified) else {
        return;
    };
    let (container, half, full) = if hardcore {
        (HEART_HARDCORE_CONTAINER, HEART_HARDCORE_HALF, HEART_HARDCORE_FULL)
    } else {
        (HEART_CONTAINER, HEART_HALF, HEART_FULL)
    };
    for i in start..end.min(offsets.health.len() as i32) {
        if i < 0 {
            continue;
        }
        let (ox, oy) = offsets.health.get(i as usize).copied().unwrap_or((0, 0));
        let (x, y) = (left + ox as f32, top + oy as f32);
        vanilla_icon(draw, container, x, y, alpha * 0.25);
        let is_half = i * 2 + 1 == fixed;
        vanilla_icon(draw, if is_half { half } else { full }, x, y, alpha);
    }
}

// ---------------------------------------------------------------------------------------------
// Tooltip
// ---------------------------------------------------------------------------------------------

/// An inline sprite of the GUI atlas, as one glyph of a tooltip line.
fn inline_sprite(sprite: &str) -> Text {
    Text::new(TextContent::Object(TextObject::Atlas {
        atlas: "minecraft:gui".to_string(),
        sprite: sprite.to_string(),
        fallback: None,
    }))
}

/// A gray note after a row's icons, as AppleSkin writes "x12".
fn note(text: &str) -> Text {
    let mut style = TextStyle::default();
    style.color = Some("#AAAAAA".to_string());
    let mut note = Text::literal(text);
    note.style = style;
    note
}

/// The hunger line's green and the saturation line's gold, as vanilla's tooltip colours them.
const VALUE_GREEN: &str = "#55FF55";
const VALUE_GOLD: &str = "#FFAA00";

/// A translated line with one value, the whole line in `color` (`TextStyle.color`).
fn colored_value_line(key: &str, value: String, color: &str) -> Text {
    let style = || {
        let mut style = TextStyle::default();
        style.color = Some(color.to_string());
        style
    };
    let mut argument = Text::literal(value);
    argument.style = style();
    let mut line = Text::translate(key, vec![argument]);
    line.style = style();
    line
}

fn row(icons: Vec<Text>, note_text: Option<String>) -> Text {
    let mut line = icons
        .into_iter()
        .fold(Text::literal(""), |line, icon| line.append(icon));
    if let Some(text) = note_text {
        line = line.append(note(&format!(" {text}")));
    }
    line
}

/// The hunger row: a drumstick per 2 points, the half one first (AppleSkin draws from the right),
/// or one icon and "x12" past ten.
fn hunger_row(food: &Food) -> Option<Text> {
    let bars = hunger_bars(food.nutrition)?;
    let (full, half) = if food.rotten {
        (TIP_FOOD_FULL_HUNGER, TIP_FOOD_HALF_HUNGER)
    } else {
        (TIP_FOOD_FULL, TIP_FOOD_HALF)
    };
    // Icon `i` (counted from the right) holds points 2i and 2i+1.
    let icons: Vec<Text> = (0..bars.icons)
        .rev()
        .map(|i| {
            let is_half = hunger_icon_is_half(food.nutrition, i, bars.note.is_some());
            inline_sprite(if is_half { half } else { full })
        })
        .collect();
    Some(row(icons, bars.note.map(|n| format!("x{n}"))))
}

/// The saturation row: AppleSkin's 7 px icons (a gold row for a gain, a red one for a loss), the
/// smaller ones for the last, or one icon and "x12" past ten.
fn saturation_row(food: &Food) -> Text {
    let bars = saturation_bars(food.saturation);
    let amount = food.saturation.abs();
    let tag = if food.saturation >= 0.0 { "gain" } else { "loss" };
    let icons: Vec<Text> = (0..bars.icons)
        .rev()
        .map(|i| {
            let cell = saturation_cell(amount, i);
            inline_sprite(&format!("appleskin:gui/saturation_{tag}_{cell}"))
        })
        .collect();
    row(icons, bars.note.map(|n| format!("x{n}")))
}

// ---------------------------------------------------------------------------------------------
// Debug screen
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// The mod
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    /// At start: the settings, and the channel the server's food state travels on.
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for setting in settings() {
            // Only a malformed spec is refused.
            let _ = r.register_setting(setting);
        }

        // Optional, so a peer without the mod still joins.
        let mut payloads = r.payload_handlers();
        let mut view = payloads.registrar("1").optional();
        let token = view.play_to_client_typed::<FoodSync>(PayloadId(SYNC_ID.into()), |value, _| {
            // A broken or foreign payload is ignored; the client's own values stay in use.
            if !value.exhaustion.is_finite() || !value.saturation.is_finite() {
                return Ok(());
            }
            if let Ok(mut state) = SYNC.lock() {
                let (natural_regeneration, peaceful) = decode_flags(value.flags.0);
                *state = Some(SyncState {
                    exhaustion: value.exhaustion,
                    saturation: value.saturation,
                    natural_regeneration,
                    peaceful,
                });
            }
            Ok(())
        });
        let _ = SYNC_TOKEN.set(token);
    }

    /// Before each atlas build: AppleSkin's icons, as GUI sprites of the mod.
    fn register_runtime_sprites(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterRuntimeSpritesEvent<'_>,
    ) {
        let mut add = |path: &str, png: &[u8]| {
            if let Ok(id) = Identifier::parse(&format!("appleskin:gui/{path}")) {
                event.sprites.push(RuntimeSprite {
                    atlas: TextureAtlas::Gui,
                    id,
                    png: png.to_vec(),
                });
            }
        };
        add("icons", icons_data::ICONS_PNG);
        for (path, png) in icons_data::TOOLTIP_SATURATION {
            add(path, png);
        }
    }

    /// The player changed one of this mod's settings: read them again on the next hook.
    fn setting_changed(&self, _: &mut dyn ClientHost, _: &mut SettingChangedEvent<'_>) {
        forget_settings();
    }

    /// At client start: the F3 entry.
    fn register_debug_entries(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterDebugEntriesEvent<'_>,
    ) {
        event.entries.push(DebugEntry {
            id: DEBUG_ID.to_string(),
            group: DebugGroup::Position,
        });
    }

    /// The F3 line: `hunger: 20, sat: 5, exh: 2.29/4`.
    fn debug_entry_lines(&self, host: &dyn ClientHost, event: &mut DebugEntryLinesEvent<'_>) {
        if event.id != DEBUG_ID || !on(host, SHOW_FOOD_DEBUG_INFO) {
            return;
        }
        let Some(player) = host.local_player() else {
            return;
        };
        let Some(food) = player.food(host) else {
            return;
        };
        event.lines.push(format!(
            "hunger: {}, sat: {}{}, exh: {}{:.2}/{}",
            food.level,
            if estimated() { "~" } else { "" },
            up_to_two_decimals(saturation_shown(food.saturation)),
            if estimated() { "~" } else { "" },
            exhaustion_shown(food.exhaustion),
            up_to_two_decimals(MAX_EXHAUSTION),
        ));
    }

    /// The health rows' state, once a frame (`HealthHudEvent` carries what vanilla's HUD reads).
    /// Nothing is drawn here: answering None leaves the rows to the game.
    fn health_hud(
        &self,
        _: &mut dyn ClientHost,
        event: &mut HealthHudEvent<'_>,
    ) -> Option<Vec<GuiDraw>> {
        let inputs = event.inputs;
        if let Ok(mut hud) = HUD.lock() {
            *hud = Some(HudState {
                tick: inputs.tick,
                health: inputs.health,
                max_health: inputs.max_health,
                absorption: inputs.absorption,
                hardcore: inputs.hardcore,
                regeneration: inputs.regeneration,
                harmed: matches!(inputs.kind, HeartKind::Poisoned | HeartKind::Withered),
                vehicle_hearts: inputs.vehicle_hearts,
            });
        }
        None
    }

    /// Once a client tick (`onClientTick`): the held food, and the flash's wave.
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let host: &dyn ClientHost = &*host;
        let food = host.local_player().and_then(|player| player.food(host));
        let Some(food) = food else {
            // Out of a world: the next one starts with nothing from the last.
            if IN_WORLD.swap(false, Ordering::Relaxed) {
                forget_track();
                if let Ok(mut s) = SYNC.lock() {
                    *s = None;
                }
                if let Ok(mut h) = HUD.lock() {
                    *h = None;
                }
                if let Ok(mut h) = HELD.lock() {
                    *h = None;
                }
                reset_flash();
            }
            return;
        };
        IN_WORLD.store(true, Ordering::Relaxed);
        let level = food.level;

        // Without the mod on the server, work the values out from what the game shows.
        if estimated() {
            track_unsynced(food.level, food.saturation, food.exhaustion);
        } else {
            forget_track();
        }

        let s = current_settings(host);
        let held = if s.enable_mod && (s.hud_values || s.hud_saturation || s.hud_health) {
            query_held(host, level, s.hud_offhand)
        } else {
            None
        };
        if let Ok(mut slot) = HELD.lock() {
            *slot = held;
        }
        match held {
            Some(_) => tick_flash(s.flash_alpha),
            None => reset_flash(),
        }
    }

    /// Before the health rows are drawn (`onPreRenderFood`): the exhaustion, under the food icons.
    fn gui_layer_pre(&self, host: &dyn ClientHost, event: &mut GuiLayerPreEvent<'_>) -> Flow {
        if event.layer != PLAYER_HEALTH_LAYER
            || !on(host, SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY)
            || hud_state().vehicle_hearts > 0
        {
            return Flow::Continue;
        }
        let Some(player) = survival_player(host) else {
            return Flow::Continue;
        };
        let Some(food) = player.food(host) else {
            return Flow::Continue;
        };
        let (right, top) = food_bar(&mut *event.draw);
        draw_exhaustion(&mut *event.draw, exhaustion_shown(food.exhaustion), right, top);
        Flow::Continue
    }

    /// After the health rows are drawn (`onRenderFood` and `onRenderHealth`): the saturation, and
    /// what the held food would give, as hunger, saturation and health.
    fn gui_layer_post(&self, host: &dyn ClientHost, event: &mut GuiLayerPostEvent<'_>) {
        if event.layer != PLAYER_HEALTH_LAYER {
            return;
        }
        let s = current_settings(host);
        let show_saturation = s.enable_mod && s.hud_saturation;
        let show_values = s.enable_mod && s.hud_values;
        let show_health = s.enable_mod && s.hud_health;
        if !(show_saturation || show_values || show_health) {
            return;
        }
        let Some(player) = survival_player(host) else {
            return;
        };
        let Some(food) = player.food(host) else {
            return;
        };
        let hud = hud_state();
        let saturation = saturation_shown(food.saturation);
        let exhaustion = exhaustion_shown(food.exhaustion);
        let offsets = cached_offsets(
            &hud,
            food.level,
            saturation,
            s.enable_mod && s.vanilla_animations,
        );
        let held = held_food();
        let flash = flash_alpha();

        // The food bar is not drawn while riding, so neither are its overlays.
        if hud.vehicle_hearts == 0 {
            let (right, top) = food_bar(&mut *event.draw);
            if show_saturation {
                draw_saturation(&mut *event.draw, &offsets, saturation, 0.0, 1.0, right, top);
            }
            if let (true, Some(held)) = (show_values, held) {
                draw_hunger(
                    &mut *event.draw,
                    &offsets,
                    held.nutrition,
                    food.level,
                    flash,
                    held.rotten,
                    right,
                    top,
                );
                if show_saturation {
                    let gained = saturation_gained(food.level, saturation, &held);
                    draw_saturation(&mut *event.draw, &offsets, saturation, gained, flash, right, top);
                }
            }
        }

        // The health the food would heal (`shouldShowEstimatedHealth`).
        let sync = sync_state();
        let peaceful = sync.is_some_and(|s| s.peaceful);
        let natural_regeneration = sync.map_or(true, |s| s.natural_regeneration);
        let Some(held) = held else {
            return;
        };
        if show_health
            && !offsets.health.is_empty()
            && !peaceful
            && food.level < 18
            && !hud.harmed
            && !hud.regeneration
        {
            let increment = cached_health_increment(
                hud.health,
                hud.max_health,
                food.level,
                saturation,
                exhaustion,
                &held,
                natural_regeneration,
            );
            let modified = (hud.health + increment).min(hud.max_health);
            if hud.health < modified {
                let (left, top) = health_bar(&mut *event.draw);
                draw_health(
                    &mut *event.draw,
                    &offsets,
                    hud.health,
                    modified,
                    flash,
                    hud.hardcore,
                    left,
                    top,
                );
            }
        }
    }

    /// A food's tooltip: what it gives, as icons, always or with SHIFT held (`onItemTooltip`).
    fn item_tooltip(&self, host: &dyn ClientHost, event: &mut ItemTooltipEvent<'_>) {
        let s = current_settings(host);
        let always = s.enable_mod && s.tooltip_always;
        let with_shift = s.enable_mod && s.tooltip && host.modifiers().shift();
        if !(always || with_shift) {
            return;
        }
        let Some(food) = food_of(host, event.stack) else {
            return;
        };
        // The same food the icons would show: one that restores nothing gets no line at all.
        if hunger_bars(food.nutrition).is_none() {
            return;
        }
        // The icons, as AppleSkin draws them. The numbers are an addition: they never replace
        // the icons, and with the option off no number is written at all.
        let Some(hunger) = hunger_row(&food) else {
            return;
        };
        event.lines.push((hunger, u32::MAX));
        event.lines.push((saturation_row(&food), u32::MAX));
        if !(s.enable_mod && s.numbers) {
            return;
        }
        // The same values as numbers under the icons: the hunger in green, the saturation in gold.
        event.lines.push((
            colored_value_line(
                "appleskin.tooltip.hunger",
                format!("+{}", food.nutrition),
                VALUE_GREEN,
            ),
            u32::MAX,
        ));
        event.lines.push((
            colored_value_line(
                "appleskin.tooltip.saturation",
                format!("+{}", up_to_two_decimals(food.saturation)),
                VALUE_GOLD,
            ),
            u32::MAX,
        ));
    }

    /// A player joined: tell their client the food state again on the next tick.
    fn player_logged_in(&self, _: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        if let Ok(mut last) = LAST_SENT.lock() {
            if let Some(map) = last.as_mut() {
                map.remove(&event.player);
            }
        }
    }

    /// Each server tick (`SyncHandler.onPlayerUpdate`): send each player's client their exhaustion
    /// and saturation when they moved, and the rules the estimate needs when they changed.
    fn server_tick(&self, host: &mut dyn ServerHost, _: &mut ServerTickEvent<'_>) {
        let Some(token) = SYNC_TOKEN.get() else {
            return;
        };
        let natural_regeneration = match host.game_rule("minecraft:natural_health_regeneration") {
            Ok(GameRuleValue::Bool(on)) => on,
            _ => true,
        };
        for player in host.players().server_players() {
            let Some(food) = player.food(&*host) else {
                continue;
            };
            let peaceful = player
                .level(&*host)
                .and_then(|level| level.difficulty(&*host))
                == Some("peaceful");
            let flags = sync_flags(natural_regeneration, peaceful);

            let uuid = player.uuid();
            let changed = match LAST_SENT.lock() {
                Ok(mut last) => {
                    let map = last.get_or_insert_with(HashMap::new);
                    let moved = needs_send(map.get(&uuid).copied(), food.exhaustion, food.saturation, flags);
                    if moved {
                        map.insert(uuid, (food.exhaustion, food.saturation, flags));
                    }
                    moved
                }
                Err(_) => false,
            };
            if changed {
                // A peer without the mod refuses it; nothing to do then.
                let _ = token.send(
                    host,
                    player,
                    &FoodSync {
                        exhaustion: food.exhaustion,
                        saturation: food.saturation,
                        flags: VarInt(flags),
                    },
                );
            }
        }
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("appleskin", Box::new(Mod::default()))
}

