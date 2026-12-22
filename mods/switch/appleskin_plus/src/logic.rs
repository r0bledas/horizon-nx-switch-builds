//! The pure part of the AppleSkin port: maths, layout and state machines with no game type, so they run
//! (and are tested) on any computer with `cargo test`. Every function follows the original AppleSkin
//! code (3.0.10) it is named after; the tests compare them with values computed by that original code.
#![allow(dead_code)]

use mod_api::Tag;

/// Vanilla's food and health icons are 9 px.
pub const ICON: f32 = 9.0;
pub const MAX_FOOD: i32 = 20;
/// `FoodHelper.MAX_EXHAUSTION` and `REGEN_EXHAUSTION_INCREMENT`.
pub const MAX_EXHAUSTION: f32 = 4.0;
pub const REGEN_EXHAUSTION_INCREMENT: f32 = 6.0;
/// The exhaustion is sent to a client again once it moves by this much (the saturation on any change).
pub const EXHAUSTION_STEP: f32 = 0.01;
/// The width of the exhaustion strip on AppleSkin's sheet.
pub const STRIP_WIDTH: f32 = 81.0;

// ---------------------------------------------------------------------------------------------
// Food values
// ---------------------------------------------------------------------------------------------

/// What a food item gives when eaten (`FoodProperties` and the effects of its `Consumable`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Food {
    pub nutrition: i32,
    pub saturation: f32,
    /// Can be eaten with a full bar (a golden apple).
    pub always: bool,
    /// Has a harmful effect: AppleSkin draws it with the hunger icons (`FoodHelper.isRotten`).
    pub rotten: bool,
    /// Health its Regeneration effect gives (`getEstimatedHealthIncrement`'s second part).
    pub regeneration: f32,
}

/// The effects `MobEffectCategory.HARMFUL` holds.
pub fn is_harmful(effect: &str) -> bool {
    matches!(
        effect.strip_prefix("minecraft:").unwrap_or(effect),
        "slowness"
            | "mining_fatigue"
            | "instant_damage"
            | "nausea"
            | "blindness"
            | "hunger"
            | "weakness"
            | "poison"
            | "wither"
            | "levitation"
            | "unluck"
            | "bad_luck"
            | "darkness"
            | "wind_charged"
            | "weaving"
            | "oozing"
            | "infested"
            | "raid_omen"
            | "trial_omen"
    )
}

/// Health a Regeneration effect gives: `floor(duration / max(50 >> amplifier, 1))`.
pub fn regeneration_health(duration: f64, amplifier: u32) -> f32 {
    if !duration.is_finite() {
        return 0.0;
    }
    let interval = (50_u32 >> amplifier.min(31)).max(1) as f64;
    let health = (duration / interval).floor();
    if !health.is_finite() {
        return 0.0;
    }
    health.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32
}

/// `FoodHelper.canConsume`: `Player.canEat`.
pub fn can_consume(level: i32, food: &Food) -> bool {
    food.always || level < MAX_FOOD
}

/// A number of an item component, whatever width the item report gave it.
fn number(tag: &Tag) -> Option<f64> {
    Some(match tag {
        Tag::Byte(v) => f64::from(*v),
        Tag::Short(v) => f64::from(*v),
        Tag::Int(v) => f64::from(*v),
        Tag::Long(v) => *v as f64,
        Tag::Float(bits) => f64::from(f32::from_bits(*bits)),
        Tag::Double(bits) => f64::from_bits(*bits),
        _ => return None,
    })
}

/// A string of an item component.
fn string(tag: &Tag) -> Option<String> {
    match tag {
        Tag::String(s) => s.to_string().ok(),
        _ => None,
    }
}

/// The elements of a list component, empty for any other tag.
fn elements(tag: &Tag) -> &[Tag] {
    match tag {
        Tag::List(items) => items,
        _ => &[],
    }
}

/// The food values of an item: its `minecraft:food` component (`nutrition`, `saturation`,
/// `can_always_eat`) and, when present, the harmful effects and Regeneration of its
/// `minecraft:consumable` component (`on_consume_effects`). None for an item without a food
/// component or without a nutrition number.
pub fn parse_food(food: Option<&Tag>, consumable: Option<&Tag>) -> Option<Food> {
    let food = food?;
    let nutrition = number(food.get("nutrition")?)? as i32;
    // A broken (non-finite) saturation is treated as none, not left to poison the maths.
    let saturation = food.get("saturation").and_then(number).unwrap_or(0.0) as f32;
    let saturation = if saturation.is_finite() { saturation } else { 0.0 };
    let always = food
        .get("can_always_eat")
        .and_then(number)
        .is_some_and(|v| v != 0.0);

    // What eating it applies: harmful effects (rotten), and Regeneration's health.
    let mut rotten = false;
    let mut regeneration = 0.0_f32;
    if let Some(consumable) = consumable {
        if let Some(on_consume) = consumable.get("on_consume_effects") {
            for consume_effect in elements(on_consume) {
                let Some(effects) = consume_effect.get("effects") else {
                    continue;
                };
                // The original adds the Regeneration of each consume effect once.
                let mut regeneration_counted = false;
                for effect in elements(effects) {
                    let Some(id) = effect.get("id").and_then(string) else {
                        continue;
                    };
                    rotten |= is_harmful(&id);
                    if id.strip_prefix("minecraft:").unwrap_or(&id) == "regeneration"
                        && !regeneration_counted
                    {
                        let amplifier = effect.get("amplifier").and_then(number).unwrap_or(0.0) as u32;
                        let duration = effect.get("duration").and_then(number).unwrap_or(0.0);
                        regeneration += regeneration_health(duration, amplifier);
                        regeneration_counted = true;
                    }
                }
            }
        }
    }
    Some(Food {
        nutrition,
        saturation,
        always,
        rotten,
        regeneration,
    })
}

// ---------------------------------------------------------------------------------------------
// Health estimate (`FoodHelper.getEstimatedHealthIncrement`)
// ---------------------------------------------------------------------------------------------

/// The health the player would regain from a bar of `food`, `saturation` and `exhaustion`.
pub fn estimated_health(mut food: i32, mut saturation: f32, mut exhaustion: f32) -> f32 {
    if !exhaustion.is_finite() || !saturation.is_finite() {
        return 0.0;
    }
    let mut health = 0.0_f32;
    // The game's loop ends on its own; a bound keeps odd values from spinning.
    // Bounded work: normal values leave in a handful of turns; a pathological tiny saturation
    // must not spin for thousands of turns inside a frame hook.
    for _ in 0..1_000 {
        if food < 18 {
            break;
        }
        if exhaustion > MAX_EXHAUSTION {
            // A normal value replays the game's subtraction exactly. A huge one is paid in
            // bulk, so a bad exhaustion (a command, a mod) cannot spin for billions of turns.
            let steps = ((f64::from(exhaustion) - f64::from(MAX_EXHAUSTION))
                / f64::from(MAX_EXHAUSTION))
                .ceil();
            if steps > 64.0 {
                let steps = steps as u64;
                let sat_steps = if saturation > 0.0 {
                    saturation.ceil().min(u64::MAX as f32) as u64
                } else {
                    0
                };
                if steps <= sat_steps {
                    saturation = (saturation - steps as f32).max(0.0);
                } else {
                    saturation = 0.0;
                    let lost = steps - sat_steps;
                    food = food.saturating_sub(lost.min(i32::MAX as u64) as i32);
                }
                exhaustion = (f64::from(exhaustion)
                    - f64::from(MAX_EXHAUSTION) * steps as f64)
                    .max(0.0) as f32;
                if exhaustion > MAX_EXHAUSTION {
                    exhaustion = MAX_EXHAUSTION;
                }
            } else {
                while exhaustion > MAX_EXHAUSTION {
                    exhaustion -= MAX_EXHAUSTION;
                    if saturation > 0.0 {
                        saturation = (saturation - 1.0).max(0.0);
                    } else {
                        food -= 1;
                    }
                }
            }
        }
        if food >= 20 && saturation > f32::MIN_POSITIVE {
            let limited = saturation.min(REGEN_EXHAUSTION_INCREMENT);
            let next_up = f32::from_bits(MAX_EXHAUSTION.to_bits() + 1);
            let until_above_max = next_up - exhaustion;
            let iterations = ((until_above_max / limited).ceil() as i32).max(1);
            health += limited / REGEN_EXHAUSTION_INCREMENT * iterations as f32;
            exhaustion += limited * iterations as f32;
        } else if food >= 18 {
            health += 1.0;
            exhaustion += REGEN_EXHAUSTION_INCREMENT;
        }
    }
    health
}

/// `getEstimatedHealthIncrement(player, food)`: the health eating `held` would give, `0` for a player
/// who is not hurt.
pub fn health_increment(
    health: f32,
    max_health: f32,
    level: i32,
    saturation: f32,
    exhaustion: f32,
    held: &Food,
    natural_regeneration: bool,
) -> f32 {
    if health >= max_health {
        return 0.0;
    }
    let mut increment = 0.0;
    let new_level = level.saturating_add(held.nutrition).min(MAX_FOOD);
    if new_level >= 18 && natural_regeneration {
        let new_saturation = (saturation + held.saturation).min(new_level as f32);
        increment = estimated_health(new_level, new_saturation, exhaustion);
    }
    increment + held.regeneration
}

// ---------------------------------------------------------------------------------------------
// Which icons an overlay covers
// ---------------------------------------------------------------------------------------------

/// The saturation the held food adds on top of the current one (`HUDOverlayHandler.onRenderFood`).
pub fn saturation_gained(level: i32, saturation: f32, held: &Food) -> f32 {
    if !saturation.is_finite() || !held.saturation.is_finite() {
        return 0.0;
    }
    let new_food = level.saturating_add(held.nutrition);
    let new_saturation = saturation + held.saturation;
    if new_saturation > new_food as f32 {
        (new_food as f32 - saturation).max(0.0)
    } else {
        held.saturation
    }
}

/// `drawHungerOverlay`: the first and one-past-last icon, and the food level after eating.
pub fn hunger_icon_range(level: i32, restored: i32) -> Option<(i32, i32, i32)> {
    if restored <= 0 {
        return None;
    }
    let modified = level.saturating_add(restored).clamp(0, MAX_FOOD);
    let start = (level / 2).max(0);
    let end = (modified as f32 / 2.0).ceil() as i32;
    Some((start, end, modified))
}

/// `drawHealthOverlay`: the first and one-past-last heart, and the ceiling of the health after eating.
pub fn health_icon_range(health: f32, modified: f32) -> Option<(i32, i32, i32)> {
    if !health.is_finite() || !modified.is_finite() || modified <= health {
        return None;
    }
    let fixed = modified.ceil() as i32;
    let start = (health.ceil() as f64 / 2.0).max(0.0).min(i32::MAX as f64) as i32;
    let end = (modified / 2.0).ceil().max(0.0).min(i32::MAX as f32) as i32;
    Some((start, end, fixed))
}

/// `drawSaturationOverlay`: the first and one-past-last icon, and the saturation drawn.
pub fn saturation_icon_range(level: f32, gained: f32) -> Option<(i32, i32, f32)> {
    if !level.is_finite() || !gained.is_finite() {
        return None;
    }
    let total = level + gained;
    if total < 0.0 {
        return None;
    }
    let modified = total.clamp(0.0, 20.0);
    let end = (modified / 2.0).ceil() as i32;
    let start = if gained != 0.0 {
        (level / 2.0).max(0.0).min(i32::MAX as f32) as i32
    } else {
        0
    };
    Some((start, end, modified))
}

/// The `u` of AppleSkin's saturation outline for the share `effective` of an icon: full, three
/// quarters, half or a quarter (always at least the smallest).
pub fn saturation_outline_u(effective: f32) -> f32 {
    if effective >= 1.0 {
        27.0
    } else if effective > 0.5 {
        18.0
    } else if effective > 0.25 {
        9.0
    } else {
        0.0
    }
}

/// `drawExhaustionOverlay`: the width, in pixels of the 81 px strip, the exhaustion fills.
pub fn exhaustion_strip_width(exhaustion: f32) -> f32 {
    if !exhaustion.is_finite() {
        return 0.0;
    }
    let ratio = (exhaustion / MAX_EXHAUSTION).clamp(0.0, 1.0);
    (ratio * STRIP_WIDTH) as i32 as f32
}

/// White with the alpha `alpha` (0 to 1), as a tint.
pub fn argb(alpha: f32) -> u32 {
    if !alpha.is_finite() {
        return 0x00FF_FFFF;
    }
    // `ColorHelper.argbFromRGBA`: `Mth.floor(a * 255.0)`, in double precision.
    (((alpha.clamp(0.0, 1.0) as f64 * 255.0).floor() as u32) << 24) | 0x00FF_FFFF
}

/// The client's own exhaustion count folded into a cycle, when the server has not said.
pub fn fold_exhaustion(client_value: f32) -> f32 {
    if client_value.is_finite() {
        client_value.rem_euclid(MAX_EXHAUSTION)
    } else {
        0.0
    }
}

/// `DecimalFormat("#.##")`: up to two decimals, none when whole.
pub fn up_to_two_decimals(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

// ---------------------------------------------------------------------------------------------
// Icon positions (`OffsetsCache`): vanilla's shake, replayed
// ---------------------------------------------------------------------------------------------

/// Java's `java.util.Random`, which AppleSkin seeds with the HUD's tick as vanilla's HUD does.
pub struct JavaRandom(u64);

impl JavaRandom {
    const MASK: u64 = (1 << 48) - 1;

    pub fn new(seed: i64) -> Self {
        Self((seed as u64 ^ 0x5DEE_CE66D) & Self::MASK)
    }

    pub fn next(&mut self, bits: u32) -> i32 {
        self.0 = self.0.wrapping_mul(0x5DEE_CE66D).wrapping_add(0xB) & Self::MASK;
        (self.0 >> (48 - bits)) as i32
    }

    pub fn next_int(&mut self, bound: i32) -> i32 {
        if bound <= 1 {
            return 0;
        }
        let m = bound - 1;
        let mut u = self.next(31);
        if bound & m == 0 {
            return ((bound as i64 * u as i64) >> 31) as i32;
        }
        loop {
            let r = u % bound;
            if u.wrapping_sub(r).wrapping_add(m) >= 0 {
                return r;
            }
            u = self.next(31);
        }
    }
}

/// What `health_hud` says about the health rows: AppleSkin hooks the HUD's own draw calls and reads
/// the same values.
#[derive(Clone, Copy, Debug, Default)]
pub struct HudState {
    pub tick: i32,
    pub health: f32,
    pub max_health: f32,
    pub absorption: f32,
    pub hardcore: bool,
    pub regeneration: bool,
    /// The health bar is poisoned or withered.
    pub harmed: bool,
    pub vehicle_hearts: i32,
}

/// Where each heart and each food icon sits against its bar's origin, with the shake.
#[derive(Clone, Debug, PartialEq)]
pub struct Offsets {
    pub health: Vec<(i32, i32)>,
    pub food: Vec<(i32, i32)>,
}

pub fn offsets(hud: &HudState, level: i32, saturation: f32, animate: bool) -> Offsets {
    let absorption = hud.absorption.ceil();
    let bars = ((hud.max_health + absorption) / 2.0).ceil() as i32;
    let bars = if (0..=1000).contains(&bars) { bars } else { 0 };
    let rows = (bars as f32 / 10.0).ceil() as i32;
    let row_height = (10 - (rows - 2)).max(3);

    let (mut shake_health, mut shake_food) = (false, false);
    if animate {
        // The divisor is positive and the remainder is taken in 64 bits: no overflow and no
        // `rem_euclid` panic, even for an absurd food level or tick.
        let divisor = i64::from(level) * 3 + 1;
        let divisor = if divisor > 0 { divisor } else { 1 };
        shake_food = saturation.is_finite()
            && saturation <= 0.0
            && i64::from(hud.tick).rem_euclid(divisor) == 0;
        shake_health = hud.health.is_finite() && hud.health.ceil() <= 4.0;
    }
    let mut random = JavaRandom::new(i64::from(hud.tick.wrapping_mul(312_871)));

    let mut health = vec![(0, 0); bars as usize];
    for i in (0..bars).rev() {
        let row = ((i + 1) as f32 / 10.0).ceil() as i32 - 1;
        let mut y = -(row * row_height);
        if shake_health {
            y += random.next_int(2);
        }
        health[i as usize] = (i % 10 * 8, y);
    }
    let mut food = Vec::with_capacity(10);
    for i in 0..10 {
        let mut y = 0;
        if shake_food {
            y += random.next_int(3) - 1;
        }
        food.push((-(i * 8) - 9, y));
    }
    Offsets { health, food }
}

// ---------------------------------------------------------------------------------------------
// Flash
// ---------------------------------------------------------------------------------------------

/// AppleSkin's flash: a wave stepped each client tick, 0 to 1, scaled by the setting.
#[derive(Clone, Copy, Debug)]
pub struct Flash {
    pub unclamped: f32,
    pub direction: f32,
    pub alpha: f32,
}

impl Flash {
    pub const fn new() -> Self {
        Self {
            unclamped: 0.0,
            direction: 1.0,
            alpha: 0.0,
        }
    }

    /// `onClientTick`.
    pub fn tick(&mut self, max_alpha: f32) {
        self.unclamped += self.direction * 0.125;
        if self.unclamped >= 1.5 {
            self.direction = -1.0;
        } else if self.unclamped <= -0.5 {
            self.direction = 1.0;
        }
        self.alpha = self.unclamped.clamp(0.0, 1.0) * max_alpha.clamp(0.0, 1.0);
    }

    /// `resetFlash`: the value and the alpha go back to 0; the wave keeps its direction, as the original's does.
    pub fn reset(&mut self) {
        self.unclamped = 0.0;
        self.alpha = 0.0;
    }
}

// ---------------------------------------------------------------------------------------------
// Estimating the server's values without the mod on the server
// ---------------------------------------------------------------------------------------------

/// On a server without the mod, what the client works out by itself: its count of the exhaustion (the
/// game's own, which only grows here) kept in a cycle and set back to 0 whenever the game shows the
/// server just passed a point, and the saturation moved down as the cycle wraps.
#[derive(Clone, Copy, Debug, Default)]
pub struct Track {
    pub valid: bool,
    pub last_count: f32,
    pub last_food: i32,
    pub last_saturation: f32,
    pub exhaustion: f32,
    pub saturation: f32,
}

impl Track {
    pub const fn new() -> Self {
        Self {
            valid: false,
            last_count: 0.0,
            last_food: 0,
            last_saturation: 0.0,
            exhaustion: 0.0,
            saturation: 0.0,
        }
    }

    pub fn forget(&mut self) {
        self.valid = false;
    }

    /// One client tick, with the game's own food values of the local player.
    pub fn step(&mut self, level: i32, saturation: f32, count: f32) {
        // A broken input drops the estimate; `saturation_shown` then uses the game's value.
        if !saturation.is_finite() || !count.is_finite() {
            self.forget();
            return;
        }
        if !self.valid {
            *self = Self {
                valid: true,
                last_count: count,
                last_food: level,
                last_saturation: saturation,
                exhaustion: 0.0,
                saturation,
            };
            return;
        }

        // What the client counted since the last tick; a smaller count is a fresh one (a respawn).
        let delta = count - self.last_count;
        self.last_count = count;
        if delta > 0.0 {
            let total = self.exhaustion + delta;
            if total.is_finite() {
                // Pay a whole number of cycles at once: a huge jump cannot spin the loop.
                let cycles = (total / MAX_EXHAUSTION).floor();
                if cycles > 0.0 {
                    self.saturation = (self.saturation - cycles).max(0.0);
                    self.exhaustion = total - cycles * MAX_EXHAUSTION;
                    if !(0.0..MAX_EXHAUSTION).contains(&self.exhaustion) {
                        self.exhaustion = total.rem_euclid(MAX_EXHAUSTION);
                    }
                } else {
                    self.exhaustion = total;
                }
            } else {
                self.exhaustion = 0.0;
                self.saturation = 0.0;
            }
        }

        // The game sends the food level and the saturation when the level moves or the saturation
        // reaches 0, and each time the server passed a point with nothing to take from the saturation
        // that is what moves them: so at that tick the exhaustion is just past 0.
        let food_dropped = level < self.last_food;
        let saturation_ran_out =
            saturation <= 0.0 && self.last_saturation > 0.0 && level == self.last_food;
        if food_dropped || saturation_ran_out {
            self.exhaustion = 0.0;
        }

        // A saturation the game sent is exact.
        if saturation != self.last_saturation || level != self.last_food {
            self.saturation = saturation;
        } else if !self.saturation.is_finite() || self.saturation < 0.0 {
            self.saturation = saturation;
        }
        self.last_food = level;
        self.last_saturation = saturation;
    }
}

// ---------------------------------------------------------------------------------------------
// The sync payload
// ---------------------------------------------------------------------------------------------

/// `flags`: 1 = natural health regeneration is on, 2 = the difficulty is peaceful.
pub fn sync_flags(natural_regeneration: bool, peaceful: bool) -> i32 {
    i32::from(natural_regeneration) | (i32::from(peaceful) << 1)
}

/// The inverse of `sync_flags`: `(natural_regeneration, peaceful)`.
pub fn decode_flags(flags: i32) -> (bool, bool) {
    (flags & 1 != 0, flags & 2 != 0)
}

/// Whether the server must send a player's client the food state again: the exhaustion moved by
/// `EXHAUSTION_STEP`, the saturation changed, a rule changed, or it never told this client.
pub fn needs_send(
    last: Option<(f32, f32, i32)>,
    exhaustion: f32,
    saturation: f32,
    flags: i32,
) -> bool {
    match last {
        Some((last_exhaustion, last_saturation, last_flags)) => {
            (last_exhaustion - exhaustion).abs() >= EXHAUSTION_STEP
                || last_saturation != saturation
                || last_flags != flags
        }
        None => true,
    }
}

// ---------------------------------------------------------------------------------------------
// Tooltip numbers (`TooltipOverlayHandler`)
// ---------------------------------------------------------------------------------------------

/// A tooltip row: how many icons, and the "x12" note when the value is too big (or zero) to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bars {
    pub icons: i32,
    pub note: Option<i32>,
}

/// The hunger row, None when the food restores nothing.
pub fn hunger_bars(nutrition: i32) -> Option<Bars> {
    let amount = i64::from(nutrition).unsigned_abs();
    let mut icons = ((amount + 1) / 2).min(i32::MAX as u64) as i32;
    let mut note = None;
    if icons > 10 {
        note = Some(if nutrition < 0 { -icons } else { icons });
        icons = 1;
    }
    if icons <= 0 {
        None
    } else {
        Some(Bars { icons, note })
    }
}

/// Whether hunger icon `i` (counted from the right) is the half one.
pub fn hunger_icon_is_half(nutrition: i32, i: i32, has_note: bool) -> bool {
    !has_note && i64::from(nutrition).abs() - 1 == i64::from(i) * 2
}

/// The saturation row; a zero or oversized saturation is one icon and a note (zero prints `x0`).
pub fn saturation_bars(saturation: f32) -> Bars {
    let amount = saturation.abs();
    let mut icons = (amount / 2.0).ceil() as i32;
    let mut note = None;
    if icons > 10 || icons == 0 {
        note = Some(if saturation < 0.0 { -icons } else { icons });
        icons = 1;
    }
    Bars { icons, note }
}

/// Which of the sheet's five tooltip cells saturation icon `i` (from the right) uses:
/// 0 = a quarter, 1 = half, 2 = three quarters, 3 = full, 4 = empty.
pub fn saturation_cell(amount: f32, i: i32) -> u8 {
    let effective = (amount - (i * 2) as f32) / 2.0;
    if effective >= 1.0 {
        3
    } else if effective > 0.5 {
        2
    } else if effective > 0.25 {
        1
    } else if effective > 0.0 {
        0
    } else {
        4
    }
}

// =============================================================================================
// Tests. `GOLDEN` tables hold values computed by the ORIGINAL AppleSkin 3.0.10 code (its decompiled
// methods, run in Java); the other tests pin down the port's own rules.
// =============================================================================================
#[cfg(test)]
mod tests {
    use super::*;

    fn bits(x: u32) -> f32 {
        f32::from_bits(x)
    }

    // ---- golden tables (generated; do not edit by hand) -----------------------------------
    /// EST
    const EST: &[(i32, u32, u32, u32)] = &[
        (18, 0x00000000, 0x00000000, 0x3F800000),
        (18, 0x00000000, 0x3FC00000, 0x3F800000),
        (18, 0x00000000, 0x4079999A, 0x3F800000),
        (18, 0x00000000, 0x40800000, 0x3F800000),
        (18, 0x00000000, 0x408051EC, 0x00000000),
        (18, 0x00000000, 0x40E00000, 0x00000000),
        (18, 0x00000000, 0x417CCCCD, 0x00000000),
        (18, 0x3F000000, 0x00000000, 0x40000000),
        (18, 0x3F000000, 0x3FC00000, 0x40000000),
        (18, 0x3F000000, 0x4079999A, 0x3F800000),
        (18, 0x3F000000, 0x40800000, 0x3F800000),
        (18, 0x3F000000, 0x408051EC, 0x3F800000),
        (18, 0x3F000000, 0x40E00000, 0x3F800000),
        (18, 0x3F000000, 0x417CCCCD, 0x00000000),
        (18, 0x3F800000, 0x00000000, 0x40000000),
        (18, 0x3F800000, 0x3FC00000, 0x40000000),
        (18, 0x3F800000, 0x4079999A, 0x3F800000),
        (18, 0x3F800000, 0x40800000, 0x3F800000),
        (18, 0x3F800000, 0x408051EC, 0x3F800000),
        (18, 0x3F800000, 0x40E00000, 0x3F800000),
        (18, 0x3F800000, 0x417CCCCD, 0x00000000),
        (18, 0x4019999A, 0x00000000, 0x40400000),
        (18, 0x4019999A, 0x3FC00000, 0x40400000),
        (18, 0x4019999A, 0x4079999A, 0x40400000),
        (18, 0x4019999A, 0x40800000, 0x40400000),
        (18, 0x4019999A, 0x408051EC, 0x40000000),
        (18, 0x4019999A, 0x40E00000, 0x40000000),
        (18, 0x4019999A, 0x417CCCCD, 0x3F800000),
        (18, 0x40A00000, 0x00000000, 0x40A00000),
        (18, 0x40A00000, 0x3FC00000, 0x40800000),
        (18, 0x40A00000, 0x4079999A, 0x40800000),
        (18, 0x40A00000, 0x40800000, 0x40800000),
        (18, 0x40A00000, 0x408051EC, 0x40800000),
        (18, 0x40A00000, 0x40E00000, 0x40400000),
        (18, 0x40A00000, 0x417CCCCD, 0x40000000),
        (18, 0x414CCCCD, 0x00000000, 0x41200000),
        (18, 0x414CCCCD, 0x3FC00000, 0x41200000),
        (18, 0x414CCCCD, 0x4079999A, 0x41100000),
        (18, 0x414CCCCD, 0x40800000, 0x41100000),
        (18, 0x414CCCCD, 0x408051EC, 0x41100000),
        (18, 0x414CCCCD, 0x40E00000, 0x41100000),
        (18, 0x414CCCCD, 0x417CCCCD, 0x40E00000),
        (18, 0x41A00000, 0x00000000, 0x41700000),
        (18, 0x41A00000, 0x3FC00000, 0x41600000),
        (18, 0x41A00000, 0x4079999A, 0x41600000),
        (18, 0x41A00000, 0x40800000, 0x41600000),
        (18, 0x41A00000, 0x408051EC, 0x41600000),
        (18, 0x41A00000, 0x40E00000, 0x41500000),
        (18, 0x41A00000, 0x417CCCCD, 0x41400000),
        (19, 0x00000000, 0x00000000, 0x40000000),
        (19, 0x00000000, 0x3FC00000, 0x40000000),
        (19, 0x00000000, 0x4079999A, 0x3F800000),
        (19, 0x00000000, 0x40800000, 0x3F800000),
        (19, 0x00000000, 0x408051EC, 0x3F800000),
        (19, 0x00000000, 0x40E00000, 0x3F800000),
        (19, 0x00000000, 0x417CCCCD, 0x00000000),
        (19, 0x3F000000, 0x00000000, 0x40400000),
        (19, 0x3F000000, 0x3FC00000, 0x40000000),
        (19, 0x3F000000, 0x4079999A, 0x40000000),
        (19, 0x3F000000, 0x40800000, 0x40000000),
        (19, 0x3F000000, 0x408051EC, 0x40000000),
        (19, 0x3F000000, 0x40E00000, 0x3F800000),
        (19, 0x3F000000, 0x417CCCCD, 0x00000000),
        (19, 0x3F800000, 0x00000000, 0x40400000),
        (19, 0x3F800000, 0x3FC00000, 0x40000000),
        (19, 0x3F800000, 0x4079999A, 0x40000000),
        (19, 0x3F800000, 0x40800000, 0x40000000),
        (19, 0x3F800000, 0x408051EC, 0x40000000),
        (19, 0x3F800000, 0x40E00000, 0x3F800000),
        (19, 0x3F800000, 0x417CCCCD, 0x00000000),
        (19, 0x4019999A, 0x00000000, 0x40800000),
        (19, 0x4019999A, 0x3FC00000, 0x40800000),
        (19, 0x4019999A, 0x4079999A, 0x40400000),
        (19, 0x4019999A, 0x40800000, 0x40400000),
        (19, 0x4019999A, 0x408051EC, 0x40400000),
        (19, 0x4019999A, 0x40E00000, 0x40400000),
        (19, 0x4019999A, 0x417CCCCD, 0x3F800000),
        (19, 0x40A00000, 0x00000000, 0x40A00000),
        (19, 0x40A00000, 0x3FC00000, 0x40A00000),
        (19, 0x40A00000, 0x4079999A, 0x40A00000),
        (19, 0x40A00000, 0x40800000, 0x40A00000),
        (19, 0x40A00000, 0x408051EC, 0x40800000),
        (19, 0x40A00000, 0x40E00000, 0x40800000),
        (19, 0x40A00000, 0x417CCCCD, 0x40400000),
        (19, 0x414CCCCD, 0x00000000, 0x41300000),
        (19, 0x414CCCCD, 0x3FC00000, 0x41200000),
        (19, 0x414CCCCD, 0x4079999A, 0x41200000),
        (19, 0x414CCCCD, 0x40800000, 0x41200000),
        (19, 0x414CCCCD, 0x408051EC, 0x41200000),
        (19, 0x414CCCCD, 0x40E00000, 0x41100000),
        (19, 0x414CCCCD, 0x417CCCCD, 0x41000000),
        (19, 0x41A00000, 0x00000000, 0x41700000),
        (19, 0x41A00000, 0x3FC00000, 0x41700000),
        (19, 0x41A00000, 0x4079999A, 0x41700000),
        (19, 0x41A00000, 0x40800000, 0x41700000),
        (19, 0x41A00000, 0x408051EC, 0x41600000),
        (19, 0x41A00000, 0x40E00000, 0x41600000),
        (19, 0x41A00000, 0x417CCCCD, 0x41500000),
        (20, 0x00000000, 0x00000000, 0x40400000),
        (20, 0x00000000, 0x3FC00000, 0x40000000),
        (20, 0x00000000, 0x4079999A, 0x40000000),
        (20, 0x00000000, 0x40800000, 0x40000000),
        (20, 0x00000000, 0x408051EC, 0x40000000),
        (20, 0x00000000, 0x40E00000, 0x3F800000),
        (20, 0x00000000, 0x417CCCCD, 0x00000000),
        (20, 0x3F000000, 0x00000000, 0x40300000),
        (20, 0x3F000000, 0x3FC00000, 0x40200000),
        (20, 0x3F000000, 0x4079999A, 0x40055556),
        (20, 0x3F000000, 0x40800000, 0x40055556),
        (20, 0x3F000000, 0x408051EC, 0x40000000),
        (20, 0x3F000000, 0x40E00000, 0x40000000),
        (20, 0x3F000000, 0x417CCCCD, 0x3F800000),
        (20, 0x3F800000, 0x00000000, 0x40355556),
        (20, 0x3F800000, 0x3FC00000, 0x40200000),
        (20, 0x3F800000, 0x4079999A, 0x400AAAAA),
        (20, 0x3F800000, 0x40800000, 0x400AAAAA),
        (20, 0x3F800000, 0x408051EC, 0x40000000),
        (20, 0x3F800000, 0x40E00000, 0x40000000),
        (20, 0x3F800000, 0x417CCCCD, 0x3F800000),
        (20, 0x4019999A, 0x00000000, 0x40811112),
        (20, 0x4019999A, 0x3FC00000, 0x40733334),
        (20, 0x4019999A, 0x4079999A, 0x4059999A),
        (20, 0x4019999A, 0x40800000, 0x40555556),
        (20, 0x4019999A, 0x408051EC, 0x40577778),
        (20, 0x4019999A, 0x40E00000, 0x40355556),
        (20, 0x4019999A, 0x417CCCCD, 0x40000000),
        (20, 0x40A00000, 0x00000000, 0x40B00000),
        (20, 0x40A00000, 0x3FC00000, 0x40A55556),
        (20, 0x40A00000, 0x4079999A, 0x409AAAAA),
        (20, 0x40A00000, 0x40800000, 0x409AAAAA),
        (20, 0x40A00000, 0x408051EC, 0x40955556),
        (20, 0x40A00000, 0x40E00000, 0x408AAAAB),
        (20, 0x40A00000, 0x417CCCCD, 0x40355556),
        (20, 0x414CCCCD, 0x00000000, 0x412AAAAB),
        (20, 0x414CCCCD, 0x3FC00000, 0x41280000),
        (20, 0x414CCCCD, 0x4079999A, 0x41208889),
        (20, 0x414CCCCD, 0x40800000, 0x41208889),
        (20, 0x414CCCCD, 0x408051EC, 0x41200000),
        (20, 0x414CCCCD, 0x40E00000, 0x41180000),
        (20, 0x414CCCCD, 0x417CCCCD, 0x41008888),
        (20, 0x41A00000, 0x00000000, 0x41780001),
        (20, 0x41A00000, 0x3FC00000, 0x4172AAAB),
        (20, 0x41A00000, 0x4079999A, 0x416D5555),
        (20, 0x41A00000, 0x40800000, 0x416D5555),
        (20, 0x41A00000, 0x408051EC, 0x416AAAAB),
        (20, 0x41A00000, 0x40E00000, 0x41655556),
        (20, 0x41A00000, 0x417CCCCD, 0x414D5555),
    ];
    /// INC
    const INC: &[(u32, u32, i32, u32, u32, i32, u32, bool, i32, i32, u32)] = &[
        (0x41200000, 0x41A00000, 10, 0x00000000, 0x00000000, 8, 0x414CCCCD, true, 0, -1, 0x41200000),
        (0x41200000, 0x41A00000, 10, 0x00000000, 0x00000000, 4, 0x4019999A, true, 100, 1, 0x40800000),
        (0x41200000, 0x41A00000, 16, 0x40400000, 0x40200000, 5, 0x40C00000, true, 0, -1, 0x40F55556),
        (0x41A00000, 0x41A00000, 10, 0x00000000, 0x00000000, 8, 0x414CCCCD, true, 0, -1, 0x00000000),
        (0x41200000, 0x41A00000, 16, 0x40400000, 0x40200000, 5, 0x40C00000, false, 0, -1, 0x00000000),
        (0x40A00000, 0x41A00000, 17, 0x3F800000, 0x4079999A, 1, 0x3F19999A, true, 0, -1, 0x40000000),
        (0x40A00000, 0x41A00000, 12, 0x00000000, 0x00000000, 4, 0x4019999A, true, 400, 1, 0x41800000),
        (0x40A00000, 0x41A00000, 12, 0x00000000, 0x00000000, 4, 0x4019999A, true, 600, 0, 0x41400000),
        (0x40A00000, 0x41A00000, 12, 0x00000000, 0x00000000, 4, 0x4019999A, true, 600, 7, 0x44160000),
    ];
    /// OFF
    const OFF: &[(i32, u32, u32, u32, i32, u32, bool, &[(i32, i32)], &[(i32, i32)])] = &[
        (0, 0x41A00000, 0x00000000, 0x41A00000, 20, 0x40A00000, true, &[(0, 0), (8, 0), (16, 0), (24, 0), (32, 0), (40, 0), (48, 0), (56, 0), (64, 0), (72, 0)], &[(-9, 0), (-17, 0), (-25, 0), (-33, 0), (-41, 0), (-49, 0), (-57, 0), (-65, 0), (-73, 0), (-81, 0)]),
        (7, 0x41A00000, 0x00000000, 0x40400000, 20, 0x00000000, true, &[(0, 1), (8, 1), (16, 0), (24, 1), (32, 1), (40, 0), (48, 0), (56, 1), (64, 1), (72, 1)], &[(-9, 0), (-17, 0), (-25, 0), (-33, 0), (-41, 0), (-49, 0), (-57, 0), (-65, 0), (-73, 0), (-81, 0)]),
        (61, 0x41A00000, 0x00000000, 0x40400000, 20, 0x00000000, true, &[(0, 0), (8, 0), (16, 1), (24, 0), (32, 0), (40, 0), (48, 1), (56, 0), (64, 0), (72, 1)], &[(-9, 1), (-17, 0), (-25, 0), (-33, -1), (-41, 1), (-49, 1), (-57, -1), (-65, 0), (-73, -1), (-81, 1)]),
        (122, 0x41C00000, 0x40800000, 0x41200000, 10, 0x00000000, true, &[(0, 0), (8, 0), (16, 0), (24, 0), (32, 0), (40, 0), (48, 0), (56, 0), (64, 0), (72, 0), (0, -10), (8, -10), (16, -10), (24, -10)], &[(-9, 0), (-17, 0), (-25, 0), (-33, 0), (-41, 0), (-49, 0), (-57, 0), (-65, 0), (-73, 0), (-81, 0)]),
        (5, 0x42200000, 0x41A00000, 0x42200000, 1, 0x00000000, true, &[(0, 0), (8, 0), (16, 0), (24, 0), (32, 0), (40, 0), (48, 0), (56, 0), (64, 0), (72, 0), (0, -9), (8, -9), (16, -9), (24, -9), (32, -9), (40, -9), (48, -9), (56, -9), (64, -9), (72, -9), (0, -18), (8, -18), (16, -18), (24, -18), (32, -18), (40, -18), (48, -18), (56, -18), (64, -18), (72, -18)], &[(-9, 0), (-17, 0), (-25, 0), (-33, 0), (-41, 0), (-49, 0), (-57, 0), (-65, 0), (-73, 0), (-81, 0)]),
        (9, 0x41A00000, 0x00000000, 0x40800000, 6, 0x00000000, false, &[(0, 0), (8, 0), (16, 0), (24, 0), (32, 0), (40, 0), (48, 0), (56, 0), (64, 0), (72, 0)], &[(-9, 0), (-17, 0), (-25, 0), (-33, 0), (-41, 0), (-49, 0), (-57, 0), (-65, 0), (-73, 0), (-81, 0)]),
        (1000000, 0x41A00000, 0x00000000, 0x40000000, 2, 0x00000000, true, &[(0, 0), (8, 1), (16, 0), (24, 1), (32, 1), (40, 0), (48, 0), (56, 0), (64, 0), (72, 1)], &[(-9, 0), (-17, 0), (-25, 0), (-33, 0), (-41, 0), (-49, 0), (-57, 0), (-65, 0), (-73, 0), (-81, 0)]),
        (2147483647, 0x41A00000, 0x00000000, 0x3F800000, 0, 0x00000000, true, &[(0, 0), (8, 0), (16, 0), (24, 0), (32, 0), (40, 0), (48, 1), (56, 0), (64, 1), (72, 1)], &[(-9, 0), (-17, -1), (-25, -1), (-33, 1), (-41, 1), (-49, 0), (-57, 0), (-65, 1), (-73, 0), (-81, -1)]),
        (33, 0x41A00000, 0x3F000000, 0x40600000, 19, 0x00000000, true, &[(0, 1), (8, 0), (16, 1), (24, 1), (32, 1), (40, 0), (48, 0), (56, 0), (64, 1), (72, 1), (0, -9)], &[(-9, 0), (-17, 0), (-25, 0), (-33, 0), (-41, 0), (-49, 0), (-57, 0), (-65, 0), (-73, 0), (-81, 0)]),
        (400000, 0x42C80000, 0x00000000, 0x40800000, 7, 0x00000000, true, &[(0, 0), (8, 1), (16, 1), (24, 1), (32, 0), (40, 1), (48, 1), (56, 1), (64, 1), (72, 1), (0, -7), (8, -7), (16, -7), (24, -6), (32, -6), (40, -6), (48, -6), (56, -6), (64, -6), (72, -7), (0, -14), (8, -14), (16, -13), (24, -13), (32, -14), (40, -13), (48, -14), (56, -14), (64, -13), (72, -14), (0, -21), (8, -21), (16, -20), (24, -20), (32, -21), (40, -20), (48, -20), (56, -21), (64, -20), (72, -21), (0, -28), (8, -28), (16, -28), (24, -28), (32, -27), (40, -28), (48, -27), (56, -28), (64, -27), (72, -28)], &[(-9, 0), (-17, 0), (-25, 0), (-33, 0), (-41, 0), (-49, 0), (-57, 0), (-65, 0), (-73, 0), (-81, 0)]),
    ];
    /// RND
    const RND: &[(i64, i32, &[i32])] = &[
        (0, 2, &[1, 1, 0, 1, 1, 0, 1, 0, 1, 1, 0, 0]),
        (0, 3, &[0, 1, 1, 2, 2, 2, 2, 0, 0, 2, 2, 2]),
        (0, 10, &[0, 8, 9, 7, 5, 3, 1, 1, 9, 4, 7, 7]),
        (0, 7, &[5, 2, 4, 2, 4, 0, 2, 1, 6, 2, 1, 2]),
        (0, 32, &[23, 26, 7, 19, 20, 9, 17, 3, 19, 25, 10, 8]),
        (0, 1000, &[360, 948, 29, 447, 515, 53, 491, 761, 719, 854, 77, 677]),
        (1, 2, &[1, 0, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0]),
        (1, 3, &[0, 1, 1, 0, 2, 1, 2, 1, 1, 1, 1, 1]),
        (1, 10, &[5, 8, 7, 3, 4, 4, 4, 6, 8, 8, 9, 3]),
        (1, 7, &[4, 4, 1, 0, 6, 6, 0, 1, 3, 6, 5, 5]),
        (1, 32, &[23, 3, 13, 13, 6, 1, 10, 21, 30, 22, 0, 4]),
        (1, 1000, &[985, 588, 847, 313, 254, 904, 434, 606, 978, 748, 569, 473]),
        (12345, 2, &[0, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1]),
        (12345, 3, &[1, 1, 0, 0, 1, 1, 1, 0, 1, 0, 2, 0]),
        (12345, 10, &[1, 0, 1, 8, 5, 4, 5, 2, 1, 9, 7, 2]),
        (12345, 7, &[5, 2, 4, 6, 2, 4, 2, 4, 6, 1, 1, 1]),
        (12345, 32, &[11, 16, 29, 29, 26, 1, 10, 3, 7, 1, 11, 31]),
        (12345, 1000, &[251, 80, 241, 828, 55, 84, 375, 802, 501, 389, 517, 942]),
        (-1, 2, &[0, 0, 0, 1, 1, 1, 0, 0, 1, 0, 1, 0]),
        (-1, 3, &[2, 2, 0, 2, 2, 0, 0, 0, 1, 1, 0, 2]),
        (-1, 10, &[3, 5, 9, 9, 4, 8, 7, 8, 5, 1, 8, 2]),
        (-1, 7, &[3, 6, 4, 6, 6, 4, 6, 2, 3, 6, 5, 5]),
        (-1, 32, &[8, 14, 0, 17, 21, 19, 13, 12, 26, 1, 25, 9]),
        (-1, 1000, &[913, 225, 579, 439, 604, 438, 477, 478, 765, 731, 808, 512]),
        (987654321, 2, &[0, 1, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0]),
        (987654321, 3, &[2, 1, 2, 2, 0, 2, 1, 2, 2, 2, 2, 1]),
        (987654321, 10, &[6, 7, 8, 1, 8, 1, 9, 4, 8, 2, 0, 7]),
        (987654321, 7, &[3, 4, 6, 6, 5, 2, 0, 2, 2, 4, 6, 0]),
        (987654321, 32, &[9, 29, 26, 6, 1, 5, 22, 8, 0, 11, 21, 4]),
        (987654321, 1000, &[536, 927, 658, 121, 148, 801, 889, 714, 218, 182, 260, 577]),
        (-987654321, 2, &[1, 1, 1, 1, 1, 0, 0, 1, 1, 0, 0, 0]),
        (-987654321, 3, &[0, 1, 1, 2, 1, 2, 1, 2, 2, 2, 1, 2]),
        (-987654321, 10, &[2, 4, 6, 0, 0, 1, 2, 0, 8, 6, 6, 8]),
        (-987654321, 7, &[4, 1, 1, 6, 0, 1, 6, 1, 3, 0, 3, 3]),
        (-987654321, 32, &[22, 19, 19, 24, 26, 15, 1, 25, 25, 12, 4, 10]),
        (-987654321, 1000, &[362, 534, 416, 630, 710, 541, 22, 370, 878, 296, 116, 408]),
        (312871, 2, &[1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0]),
        (312871, 3, &[1, 1, 2, 0, 0, 0, 2, 2, 2, 1, 2, 1]),
        (312871, 10, &[0, 7, 0, 5, 1, 0, 4, 1, 2, 2, 9, 2]),
        (312871, 7, &[4, 4, 4, 1, 5, 1, 5, 3, 0, 3, 4, 4]),
        (312871, 32, &[22, 4, 2, 21, 28, 14, 5, 13, 9, 11, 5, 1]),
        (312871, 1000, &[440, 827, 740, 865, 311, 700, 824, 131, 272, 972, 119, 342]),
        (19085131, 2, &[1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0]),
        (19085131, 3, &[1, 2, 2, 1, 1, 0, 2, 2, 0, 2, 2, 1]),
        (19085131, 10, &[4, 9, 5, 9, 6, 4, 6, 6, 6, 0, 5, 6]),
        (19085131, 7, &[3, 2, 5, 6, 5, 2, 4, 5, 3, 5, 3, 4]),
        (19085131, 32, &[29, 6, 12, 26, 11, 9, 2, 24, 3, 5, 2, 6]),
        (19085131, 1000, &[174, 539, 965, 219, 66, 584, 136, 516, 646, 70, 395, 956]),
        (4294967301, 2, &[1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 1, 1]),
        (4294967301, 3, &[1, 2, 0, 0, 0, 1, 2, 2, 1, 2, 2, 1]),
        (4294967301, 10, &[3, 2, 6, 8, 0, 7, 2, 5, 4, 7, 5, 5]),
        (4294967301, 7, &[4, 6, 0, 2, 3, 0, 5, 1, 0, 2, 2, 6]),
        (4294967301, 32, &[26, 4, 10, 7, 23, 9, 7, 6, 1, 27, 29, 30]),
        (4294967301, 1000, &[583, 372, 946, 608, 570, 837, 142, 675, 114, 417, 815, 855]),
    ];
    /// FLASH
    const FLASH: &[(u32, &[u32])] = &[
        (0x3F266666, &[0x3DA66666, 0x3E266666, 0x3E799999, 0x3EA66666, 0x3ED00000, 0x3EF99999, 0x3F119999, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F119999, 0x3EF99999, 0x3ED00000, 0x3EA66666, 0x3E799999, 0x3E266666, 0x3DA66666, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3DA66666, 0x3E266666, 0x3E799999, 0x3EA66666, 0x3ED00000, 0x3EF99999, 0x3F119999, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F119999, 0x3EF99999, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3DA66666, 0x3E266666, 0x3E799999, 0x3EA66666, 0x3ED00000, 0x3EF99999, 0x3F119999, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F266666, 0x3F119999, 0x3EF99999]),
        (0x3F800000, &[0x3E000000, 0x3E800000, 0x3EC00000, 0x3F000000, 0x3F200000, 0x3F400000, 0x3F600000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F600000, 0x3F400000, 0x3F200000, 0x3F000000, 0x3EC00000, 0x3E800000, 0x3E000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3E000000, 0x3E800000, 0x3EC00000, 0x3F000000, 0x3F200000, 0x3F400000, 0x3F600000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F600000, 0x3F400000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3E000000, 0x3E800000, 0x3EC00000, 0x3F000000, 0x3F200000, 0x3F400000, 0x3F600000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F800000, 0x3F600000, 0x3F400000]),
        (0x3E99999A, &[0x3D19999A, 0x3D99999A, 0x3DE66667, 0x3E19999A, 0x3E400000, 0x3E666667, 0x3E866667, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E866667, 0x3E666667, 0x3E400000, 0x3E19999A, 0x3DE66667, 0x3D99999A, 0x3D19999A, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3D19999A, 0x3D99999A, 0x3DE66667, 0x3E19999A, 0x3E400000, 0x3E666667, 0x3E866667, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E866667, 0x3E666667, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3D19999A, 0x3D99999A, 0x3DE66667, 0x3E19999A, 0x3E400000, 0x3E666667, 0x3E866667, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E99999A, 0x3E866667, 0x3E666667]),
    ];
    /// HUNGER
    const HUNGER: &[(i32, i32, i32, i32, i32)] = &[
        (0, 1, 0, 1, 1),
        (0, 2, 0, 1, 2),
        (0, 3, 0, 2, 3),
        (0, 4, 0, 2, 4),
        (0, 6, 0, 3, 6),
        (0, 8, 0, 4, 8),
        (0, 20, 0, 10, 20),
        (0, 25, 0, 10, 20),
        (1, 1, 0, 1, 2),
        (1, 2, 0, 2, 3),
        (1, 3, 0, 2, 4),
        (1, 4, 0, 3, 5),
        (1, 6, 0, 4, 7),
        (1, 8, 0, 5, 9),
        (1, 20, 0, 10, 20),
        (1, 25, 0, 10, 20),
        (2, 1, 1, 2, 3),
        (2, 2, 1, 2, 4),
        (2, 3, 1, 3, 5),
        (2, 4, 1, 3, 6),
        (2, 6, 1, 4, 8),
        (2, 8, 1, 5, 10),
        (2, 20, 1, 10, 20),
        (2, 25, 1, 10, 20),
        (3, 1, 1, 2, 4),
        (3, 2, 1, 3, 5),
        (3, 3, 1, 3, 6),
        (3, 4, 1, 4, 7),
        (3, 6, 1, 5, 9),
        (3, 8, 1, 6, 11),
        (3, 20, 1, 10, 20),
        (3, 25, 1, 10, 20),
        (4, 1, 2, 3, 5),
        (4, 2, 2, 3, 6),
        (4, 3, 2, 4, 7),
        (4, 4, 2, 4, 8),
        (4, 6, 2, 5, 10),
        (4, 8, 2, 6, 12),
        (4, 20, 2, 10, 20),
        (4, 25, 2, 10, 20),
        (5, 1, 2, 3, 6),
        (5, 2, 2, 4, 7),
        (5, 3, 2, 4, 8),
        (5, 4, 2, 5, 9),
        (5, 6, 2, 6, 11),
        (5, 8, 2, 7, 13),
        (5, 20, 2, 10, 20),
        (5, 25, 2, 10, 20),
        (6, 1, 3, 4, 7),
        (6, 2, 3, 4, 8),
        (6, 3, 3, 5, 9),
        (6, 4, 3, 5, 10),
        (6, 6, 3, 6, 12),
        (6, 8, 3, 7, 14),
        (6, 20, 3, 10, 20),
        (6, 25, 3, 10, 20),
        (7, 1, 3, 4, 8),
        (7, 2, 3, 5, 9),
        (7, 3, 3, 5, 10),
        (7, 4, 3, 6, 11),
        (7, 6, 3, 7, 13),
        (7, 8, 3, 8, 15),
        (7, 20, 3, 10, 20),
        (7, 25, 3, 10, 20),
        (8, 1, 4, 5, 9),
        (8, 2, 4, 5, 10),
        (8, 3, 4, 6, 11),
        (8, 4, 4, 6, 12),
        (8, 6, 4, 7, 14),
        (8, 8, 4, 8, 16),
        (8, 20, 4, 10, 20),
        (8, 25, 4, 10, 20),
        (9, 1, 4, 5, 10),
        (9, 2, 4, 6, 11),
        (9, 3, 4, 6, 12),
        (9, 4, 4, 7, 13),
        (9, 6, 4, 8, 15),
        (9, 8, 4, 9, 17),
        (9, 20, 4, 10, 20),
        (9, 25, 4, 10, 20),
        (10, 1, 5, 6, 11),
        (10, 2, 5, 6, 12),
        (10, 3, 5, 7, 13),
        (10, 4, 5, 7, 14),
        (10, 6, 5, 8, 16),
        (10, 8, 5, 9, 18),
        (10, 20, 5, 10, 20),
        (10, 25, 5, 10, 20),
        (11, 1, 5, 6, 12),
        (11, 2, 5, 7, 13),
        (11, 3, 5, 7, 14),
        (11, 4, 5, 8, 15),
        (11, 6, 5, 9, 17),
        (11, 8, 5, 10, 19),
        (11, 20, 5, 10, 20),
        (11, 25, 5, 10, 20),
        (12, 1, 6, 7, 13),
        (12, 2, 6, 7, 14),
        (12, 3, 6, 8, 15),
        (12, 4, 6, 8, 16),
        (12, 6, 6, 9, 18),
        (12, 8, 6, 10, 20),
        (12, 20, 6, 10, 20),
        (12, 25, 6, 10, 20),
        (13, 1, 6, 7, 14),
        (13, 2, 6, 8, 15),
        (13, 3, 6, 8, 16),
        (13, 4, 6, 9, 17),
        (13, 6, 6, 10, 19),
        (13, 8, 6, 10, 20),
        (13, 20, 6, 10, 20),
        (13, 25, 6, 10, 20),
        (14, 1, 7, 8, 15),
        (14, 2, 7, 8, 16),
        (14, 3, 7, 9, 17),
        (14, 4, 7, 9, 18),
        (14, 6, 7, 10, 20),
        (14, 8, 7, 10, 20),
        (14, 20, 7, 10, 20),
        (14, 25, 7, 10, 20),
        (15, 1, 7, 8, 16),
        (15, 2, 7, 9, 17),
        (15, 3, 7, 9, 18),
        (15, 4, 7, 10, 19),
        (15, 6, 7, 10, 20),
        (15, 8, 7, 10, 20),
        (15, 20, 7, 10, 20),
        (15, 25, 7, 10, 20),
        (16, 1, 8, 9, 17),
        (16, 2, 8, 9, 18),
        (16, 3, 8, 10, 19),
        (16, 4, 8, 10, 20),
        (16, 6, 8, 10, 20),
        (16, 8, 8, 10, 20),
        (16, 20, 8, 10, 20),
        (16, 25, 8, 10, 20),
        (17, 1, 8, 9, 18),
        (17, 2, 8, 10, 19),
        (17, 3, 8, 10, 20),
        (17, 4, 8, 10, 20),
        (17, 6, 8, 10, 20),
        (17, 8, 8, 10, 20),
        (17, 20, 8, 10, 20),
        (17, 25, 8, 10, 20),
        (18, 1, 9, 10, 19),
        (18, 2, 9, 10, 20),
        (18, 3, 9, 10, 20),
        (18, 4, 9, 10, 20),
        (18, 6, 9, 10, 20),
        (18, 8, 9, 10, 20),
        (18, 20, 9, 10, 20),
        (18, 25, 9, 10, 20),
        (19, 1, 9, 10, 20),
        (19, 2, 9, 10, 20),
        (19, 3, 9, 10, 20),
        (19, 4, 9, 10, 20),
        (19, 6, 9, 10, 20),
        (19, 8, 9, 10, 20),
        (19, 20, 9, 10, 20),
        (19, 25, 9, 10, 20),
        (20, 1, 10, 10, 20),
        (20, 2, 10, 10, 20),
        (20, 3, 10, 10, 20),
        (20, 4, 10, 10, 20),
        (20, 6, 10, 10, 20),
        (20, 8, 10, 10, 20),
        (20, 20, 10, 10, 20),
        (20, 25, 10, 10, 20),
    ];
    /// HEART
    const HEART: &[(u32, u32, Option<(i32, i32, i32)>)] = &[
        (0x3F000000, 0x3F000000, None),
        (0x3F000000, 0x3F800000, Some((0, 1, 1))),
        (0x3F000000, 0x40000000, Some((0, 1, 2))),
        (0x3F000000, 0x40600000, Some((0, 2, 4))),
        (0x3F000000, 0x40C00000, Some((0, 3, 6))),
        (0x3F000000, 0x41200000, Some((0, 5, 10))),
        (0x3F000000, 0x41680000, Some((0, 8, 15))),
        (0x3F000000, 0x41A00000, Some((0, 10, 20))),
        (0x3F800000, 0x3F000000, None),
        (0x3F800000, 0x3F800000, None),
        (0x3F800000, 0x40000000, Some((0, 1, 2))),
        (0x3F800000, 0x40600000, Some((0, 2, 4))),
        (0x3F800000, 0x40C00000, Some((0, 3, 6))),
        (0x3F800000, 0x41200000, Some((0, 5, 10))),
        (0x3F800000, 0x41680000, Some((0, 8, 15))),
        (0x3F800000, 0x41A00000, Some((0, 10, 20))),
        (0x40600000, 0x3F000000, None),
        (0x40600000, 0x3F800000, None),
        (0x40600000, 0x40000000, None),
        (0x40600000, 0x40600000, None),
        (0x40600000, 0x40C00000, Some((2, 3, 6))),
        (0x40600000, 0x41200000, Some((2, 5, 10))),
        (0x40600000, 0x41680000, Some((2, 8, 15))),
        (0x40600000, 0x41A00000, Some((2, 10, 20))),
        (0x40800000, 0x3F000000, None),
        (0x40800000, 0x3F800000, None),
        (0x40800000, 0x40000000, None),
        (0x40800000, 0x40600000, None),
        (0x40800000, 0x40C00000, Some((2, 3, 6))),
        (0x40800000, 0x41200000, Some((2, 5, 10))),
        (0x40800000, 0x41680000, Some((2, 8, 15))),
        (0x40800000, 0x41A00000, Some((2, 10, 20))),
        (0x41200000, 0x3F000000, None),
        (0x41200000, 0x3F800000, None),
        (0x41200000, 0x40000000, None),
        (0x41200000, 0x40600000, None),
        (0x41200000, 0x40C00000, None),
        (0x41200000, 0x41200000, None),
        (0x41200000, 0x41680000, Some((5, 8, 15))),
        (0x41200000, 0x41A00000, Some((5, 10, 20))),
        (0x419C0000, 0x3F000000, None),
        (0x419C0000, 0x3F800000, None),
        (0x419C0000, 0x40000000, None),
        (0x419C0000, 0x40600000, None),
        (0x419C0000, 0x40C00000, None),
        (0x419C0000, 0x41200000, None),
        (0x419C0000, 0x41680000, None),
        (0x419C0000, 0x41A00000, Some((10, 10, 20))),
    ];
    /// SAT
    const SAT: &[(u32, u32, Option<(i32, i32, u32)>)] = &[
        (0x00000000, 0x00000000, Some((0, 0, 0x00000000))),
        (0x00000000, 0x3ECCCCCD, Some((0, 1, 0x3ECCCCCD))),
        (0x00000000, 0x4019999A, Some((0, 2, 0x4019999A))),
        (0x00000000, 0x40C00000, Some((0, 3, 0x40C00000))),
        (0x00000000, 0x414CCCCD, Some((0, 7, 0x414CCCCD))),
        (0x00000000, 0xBF800000, None),
        (0x00000000, 0xC1F00000, None),
        (0x3F800000, 0x00000000, Some((0, 1, 0x3F800000))),
        (0x3F800000, 0x3ECCCCCD, Some((0, 1, 0x3FB33333))),
        (0x3F800000, 0x4019999A, Some((0, 2, 0x4059999A))),
        (0x3F800000, 0x40C00000, Some((0, 4, 0x40E00000))),
        (0x3F800000, 0x414CCCCD, Some((0, 7, 0x415CCCCD))),
        (0x3F800000, 0xBF800000, Some((0, 0, 0x00000000))),
        (0x3F800000, 0xC1F00000, None),
        (0x40400000, 0x00000000, Some((0, 2, 0x40400000))),
        (0x40400000, 0x3ECCCCCD, Some((1, 2, 0x4059999A))),
        (0x40400000, 0x4019999A, Some((1, 3, 0x40ACCCCD))),
        (0x40400000, 0x40C00000, Some((1, 5, 0x41100000))),
        (0x40400000, 0x414CCCCD, Some((1, 8, 0x417CCCCD))),
        (0x40400000, 0xBF800000, Some((1, 1, 0x40000000))),
        (0x40400000, 0xC1F00000, None),
        (0x40A00000, 0x00000000, Some((0, 3, 0x40A00000))),
        (0x40A00000, 0x3ECCCCCD, Some((2, 3, 0x40ACCCCD))),
        (0x40A00000, 0x4019999A, Some((2, 4, 0x40ECCCCD))),
        (0x40A00000, 0x40C00000, Some((2, 6, 0x41300000))),
        (0x40A00000, 0x414CCCCD, Some((2, 9, 0x418E6666))),
        (0x40A00000, 0xBF800000, Some((2, 2, 0x40800000))),
        (0x40A00000, 0xC1F00000, None),
        (0x41180000, 0x00000000, Some((0, 5, 0x41180000))),
        (0x41180000, 0x3ECCCCCD, Some((4, 5, 0x411E6666))),
        (0x41180000, 0x4019999A, Some((4, 6, 0x413E6666))),
        (0x41180000, 0x40C00000, Some((4, 8, 0x41780000))),
        (0x41180000, 0x414CCCCD, Some((4, 10, 0x41A00000))),
        (0x41180000, 0xBF800000, Some((4, 5, 0x41080000))),
        (0x41180000, 0xC1F00000, None),
        (0x414CCCCD, 0x00000000, Some((0, 7, 0x414CCCCD))),
        (0x414CCCCD, 0x3ECCCCCD, Some((6, 7, 0x41533333))),
        (0x414CCCCD, 0x4019999A, Some((6, 8, 0x41733334))),
        (0x414CCCCD, 0x40C00000, Some((6, 10, 0x41966666))),
        (0x414CCCCD, 0x414CCCCD, Some((6, 10, 0x41A00000))),
        (0x414CCCCD, 0xBF800000, Some((6, 6, 0x413CCCCD))),
        (0x414CCCCD, 0xC1F00000, None),
        (0x41A00000, 0x00000000, Some((0, 10, 0x41A00000))),
        (0x41A00000, 0x3ECCCCCD, Some((10, 10, 0x41A00000))),
        (0x41A00000, 0x4019999A, Some((10, 10, 0x41A00000))),
        (0x41A00000, 0x40C00000, Some((10, 10, 0x41A00000))),
        (0x41A00000, 0x414CCCCD, Some((10, 10, 0x41A00000))),
        (0x41A00000, 0xBF800000, Some((10, 10, 0x41980000))),
        (0x41A00000, 0xC1F00000, None),
    ];
    /// STRIP
    const STRIP: &[(u32, i32)] = &[
        (0x00000000, 0),
        (0x3C23D70A, 0),
        (0x3F800000, 20),
        (0x40128F5C, 46),
        (0x407F5C29, 80),
        (0x40800000, 81),
        (0x40A00000, 81),
        (0xBF800000, 0),
    ];
    /// ARGB
    const ARGB: &[(u32, u32)] = &[
        (0x00000000, 16777215),
        (0x3E800000, 1073741823),
        (0x3E99999A, 1291845631),
        (0x3F266666, 2785017855),
        (0x3F400000, 3221225471),
        (0x3F800000, 4294967295),
        (0x3DFBE76D, 536870911),
    ];

    // ---- compared with the original ---------------------------------------------------------

    #[test]
    fn estimated_health_matches_the_original() {
        for &(food, sat, exh, expected) in EST {
            let got = estimated_health(food, bits(sat), bits(exh));
            assert_eq!(
                got.to_bits(),
                expected,
                "food {food} saturation {} exhaustion {}: got {got}, original {}",
                bits(sat),
                bits(exh),
                bits(expected)
            );
        }
    }

    #[test]
    fn health_increment_matches_the_original() {
        for &(health, max, food, sat, exh, nutrition, food_sat, natural, duration, amplifier, expected) in INC {
            let held = Food {
                nutrition,
                saturation: bits(food_sat),
                always: false,
                rotten: false,
                regeneration: if amplifier >= 0 {
                    regeneration_health(duration as f64, amplifier as u32)
                } else {
                    0.0
                },
            };
            let got = health_increment(bits(health), bits(max), food, bits(sat), bits(exh), &held, natural);
            assert_eq!(got.to_bits(), expected, "got {got}, original {}", bits(expected));
        }
    }

    #[test]
    fn shake_offsets_match_the_original() {
        for &(tick, max, absorption, health, food, sat, animate, want_health, want_food) in OFF {
            let hud = HudState {
                tick,
                health: bits(health),
                max_health: bits(max),
                absorption: bits(absorption),
                ..HudState::default()
            };
            let got = offsets(&hud, food, bits(sat), animate);
            assert_eq!(got.health, want_health, "health offsets at tick {tick}");
            assert_eq!(got.food, want_food, "food offsets at tick {tick}");
        }
    }

    #[test]
    fn java_random_matches_the_original() {
        for &(seed, bound, want) in RND {
            let mut random = JavaRandom::new(seed);
            let got: Vec<i32> = (0..want.len()).map(|_| random.next_int(bound)).collect();
            assert_eq!(got, want, "seed {seed}, bound {bound}");
        }
    }

    #[test]
    fn flash_matches_the_original_including_a_reset_mid_descent() {
        for &(max, want) in FLASH {
            let mut flash = Flash::new();
            for (t, &expected) in want.iter().enumerate() {
                if t == 50 {
                    flash.reset();
                }
                flash.tick(bits(max));
                assert_eq!(flash.alpha.to_bits(), expected, "tick {t}, max {}", bits(max));
            }
        }
    }

    #[test]
    fn hunger_ranges_match_the_original() {
        for &(level, restored, start, end, modified) in HUNGER {
            assert_eq!(hunger_icon_range(level, restored), Some((start, end, modified)), "{level} +{restored}");
        }
        assert_eq!(hunger_icon_range(10, 0), None);
        assert_eq!(hunger_icon_range(10, -3), None);
    }

    #[test]
    fn heart_ranges_match_the_original() {
        for &(health, modified, want) in HEART {
            assert_eq!(health_icon_range(bits(health), bits(modified)), want, "{} -> {}", bits(health), bits(modified));
        }
    }

    #[test]
    fn saturation_ranges_match_the_original() {
        for &(level, gained, want) in SAT {
            let want = want.map(|(s, e, m)| (s, e, bits(m)));
            assert_eq!(saturation_icon_range(bits(level), bits(gained)), want, "{} + {}", bits(level), bits(gained));
        }
    }

    #[test]
    fn exhaustion_strip_width_matches_the_original() {
        for &(exhaustion, width) in STRIP {
            assert_eq!(exhaustion_strip_width(bits(exhaustion)), width as f32, "{}", bits(exhaustion));
        }
    }

    #[test]
    fn tint_matches_the_original_colour_helper() {
        for &(alpha, colour) in ARGB {
            assert_eq!(argb(bits(alpha)), colour, "alpha {}", bits(alpha));
        }
    }

    // ---- the port's own rules --------------------------------------------------------------

    #[test]
    fn a_golden_apples_regeneration_is_four_hearts_a_notch_apple_sixteen() {
        assert_eq!(regeneration_health(100.0, 1), 4.0);
        assert_eq!(regeneration_health(400.0, 1), 16.0);
        assert_eq!(regeneration_health(600.0, 0), 12.0);
        assert_eq!(regeneration_health(600.0, 7), 600.0, "the interval never goes below 1");
        assert_eq!(regeneration_health(0.0, 0), 0.0);
    }

    #[test]
    fn harmful_effects_are_the_ones_that_make_food_rotten() {
        for effect in ["minecraft:hunger", "poison", "minecraft:nausea", "wither", "minecraft:weakness", "blindness"] {
            assert!(is_harmful(effect), "{effect}");
        }
        for effect in ["minecraft:regeneration", "absorption", "speed", "minecraft:saturation", "glowing", ""] {
            assert!(!is_harmful(effect), "{effect}");
        }
    }

    #[test]
    fn only_always_edible_food_can_be_eaten_on_a_full_bar() {
        let steak = Food { nutrition: 8, saturation: 12.8, always: false, rotten: false, regeneration: 0.0 };
        let golden_apple = Food { always: true, ..steak };
        assert!(can_consume(19, &steak));
        assert!(!can_consume(20, &steak));
        assert!(can_consume(20, &golden_apple));
    }

    #[test]
    fn the_saturation_a_food_adds_is_capped_by_the_new_food_level() {
        let apple = Food { nutrition: 4, saturation: 2.4, always: false, rotten: false, regeneration: 0.0 };
        let steak = Food { nutrition: 8, saturation: 12.8, always: false, rotten: false, regeneration: 0.0 };
        assert_eq!(saturation_gained(15, 3.0, &apple), 2.4);
        assert_eq!(saturation_gained(19, 18.0, &steak), 9.0);
        assert_eq!(saturation_gained(20, 20.0, &steak), 8.0);
    }

    #[test]
    fn saturation_outline_thresholds() {
        assert_eq!(saturation_outline_u(2.0), 27.0);
        assert_eq!(saturation_outline_u(1.0), 27.0);
        assert_eq!(saturation_outline_u(0.99), 18.0);
        assert_eq!(saturation_outline_u(0.51), 18.0);
        assert_eq!(saturation_outline_u(0.5), 9.0);
        assert_eq!(saturation_outline_u(0.26), 9.0);
        assert_eq!(saturation_outline_u(0.25), 0.0);
        assert_eq!(saturation_outline_u(0.01), 0.0);
    }

    #[test]
    fn the_client_count_is_folded_into_a_cycle() {
        assert_eq!(fold_exhaustion(0.0), 0.0);
        assert_eq!(fold_exhaustion(3.5), 3.5);
        assert!((fold_exhaustion(15.8) - 3.8).abs() < 1e-5);
        assert_eq!(fold_exhaustion(4.0), 0.0);
        assert!(fold_exhaustion(-0.5) >= 0.0, "never negative");
    }

    #[test]
    fn the_f3_numbers_are_written_like_the_original_decimal_format() {
        assert_eq!(up_to_two_decimals(5.0), "5");
        assert_eq!(up_to_two_decimals(0.0), "0");
        assert_eq!(up_to_two_decimals(4.0), "4");
        assert_eq!(up_to_two_decimals(10.0), "10");
        assert_eq!(up_to_two_decimals(100.0), "100");
        assert_eq!(up_to_two_decimals(0.5), "0.5");
        assert_eq!(up_to_two_decimals(2.29), "2.29");
        assert_eq!(up_to_two_decimals(2.999), "3");
    }

    #[test]
    fn the_sync_flags_round_trip() {
        for natural in [false, true] {
            for peaceful in [false, true] {
                assert_eq!(decode_flags(sync_flags(natural, peaceful)), (natural, peaceful));
            }
        }
        assert_eq!(sync_flags(true, false), 1);
        assert_eq!(sync_flags(false, true), 2);
    }

    #[test]
    fn the_server_sends_only_what_moved() {
        assert!(needs_send(None, 0.0, 5.0, 1), "a client never told");
        assert!(!needs_send(Some((1.0, 5.0, 1)), 1.0, 5.0, 1), "nothing moved");
        assert!(!needs_send(Some((1.0, 5.0, 1)), 1.005, 5.0, 1), "an exhaustion step under 0.01");
        assert!(needs_send(Some((1.0, 5.0, 1)), 1.02, 5.0, 1), "an exhaustion step over 0.01");
        assert!(needs_send(Some((1.0, 5.0, 1)), 1.0, 4.9, 1), "any saturation change");
        assert!(needs_send(Some((1.0, 5.0, 1)), 1.0, 5.0, 3), "a rule changed");
    }

    #[test]
    fn tooltip_hunger_rows() {
        assert_eq!(hunger_bars(0), None);
        assert_eq!(hunger_bars(1), Some(Bars { icons: 1, note: None }));
        assert_eq!(hunger_bars(5), Some(Bars { icons: 3, note: None }));
        assert_eq!(hunger_bars(20), Some(Bars { icons: 10, note: None }));
        assert_eq!(hunger_bars(24), Some(Bars { icons: 1, note: Some(12) }));
        assert_eq!(hunger_bars(-3), Some(Bars { icons: 2, note: None }));
        assert_eq!(hunger_bars(-30), Some(Bars { icons: 1, note: Some(-15) }));
        // 5 points: two full drumsticks and, from the left, one half.
        assert!(!hunger_icon_is_half(5, 0, false));
        assert!(!hunger_icon_is_half(5, 1, false));
        assert!(hunger_icon_is_half(5, 2, false));
        assert!(!hunger_icon_is_half(4, 1, false), "an even value has no half icon");
        assert!(!hunger_icon_is_half(5, 2, true), "no half icon next to a note");
    }

    #[test]
    fn tooltip_saturation_rows() {
        assert_eq!(saturation_bars(0.0), Bars { icons: 1, note: Some(0) }, "zero prints x0");
        assert_eq!(saturation_bars(0.4), Bars { icons: 1, note: None });
        assert_eq!(saturation_bars(5.5), Bars { icons: 3, note: None });
        assert_eq!(saturation_bars(20.0), Bars { icons: 10, note: None });
        assert_eq!(saturation_bars(21.0), Bars { icons: 1, note: Some(11) });
        assert_eq!(saturation_bars(-30.0), Bars { icons: 1, note: Some(-15) });
        // 5.0 saturation: full, full, half, then empty.
        assert_eq!(saturation_cell(5.0, 0), 3);
        assert_eq!(saturation_cell(5.0, 1), 3);
        assert_eq!(saturation_cell(5.0, 2), 1);
        assert_eq!(saturation_cell(5.0, 3), 4);
        assert_eq!(saturation_cell(0.4, 0), 0, "a quarter");
        assert_eq!(saturation_cell(1.5, 0), 2, "three quarters");
    }

    // ---- the client-side estimate ------------------------------------------------------

    #[test]
    fn the_estimate_starts_at_zero_with_the_games_saturation() {
        let mut track = Track::new();
        track.step(20, 5.0, 12.0);
        assert!(track.valid);
        assert_eq!(track.exhaustion, 0.0, "the saved value is unknown at the start");
        assert_eq!(track.saturation, 5.0);
    }

    #[test]
    fn the_estimate_counts_the_clients_exhaustion_and_wraps_at_four() {
        let mut track = Track::new();
        track.step(20, 5.0, 0.0);
        for tick in 1..=3 {
            track.step(20, 5.0, tick as f32);
        }
        assert_eq!(track.exhaustion, 3.0);
        assert_eq!(track.saturation, 5.0);
        track.step(20, 5.0, 4.5);
        assert!((track.exhaustion - 0.5).abs() < 1e-6, "folded: {}", track.exhaustion);
        assert_eq!(track.saturation, 4.0, "the server took one saturation point");
    }

    #[test]
    fn a_food_point_lost_proves_the_exhaustion_just_passed_four() {
        let mut track = Track::new();
        track.step(20, 0.0, 0.0);
        track.step(20, 0.0, 2.7);
        assert!((track.exhaustion - 2.7).abs() < 1e-6);
        track.step(19, 0.0, 2.8);
        assert_eq!(track.exhaustion, 0.0, "back to the start of the cycle");
    }

    #[test]
    fn the_saturation_running_out_also_resets_the_cycle() {
        let mut track = Track::new();
        track.step(20, 1.0, 0.0);
        track.step(20, 1.0, 3.2);
        track.step(20, 0.0, 3.3);
        assert_eq!(track.exhaustion, 0.0);
        assert_eq!(track.saturation, 0.0);
    }

    #[test]
    fn a_saturation_the_game_sends_is_taken_as_exact() {
        let mut track = Track::new();
        track.step(15, 2.0, 0.0);
        track.step(15, 2.0, 1.0);
        track.step(20, 11.2, 1.0);
        assert_eq!(track.saturation, 11.2, "after eating");
    }

    #[test]
    fn a_smaller_client_count_is_a_fresh_one_not_a_negative_step() {
        let mut track = Track::new();
        track.step(20, 5.0, 0.0);
        track.step(20, 5.0, 2.0);
        track.step(20, 5.0, 0.0);
        assert_eq!(track.exhaustion, 2.0, "the drop is ignored");
        track.step(20, 5.0, 0.5);
        assert_eq!(track.exhaustion, 2.5, "counting resumes from the new base");
    }

    #[test]
    fn leaving_the_world_forgets_the_estimate() {
        let mut track = Track::new();
        track.step(20, 5.0, 0.0);
        track.forget();
        assert!(!track.valid);
        track.step(10, 1.0, 7.0);
        assert!(track.valid);
        assert_eq!((track.last_food, track.saturation, track.exhaustion), (10, 1.0, 0.0));
    }

    // ---- sanity of the layout ------------------------------------------------------------

    #[test]
    fn a_standing_player_has_twenty_hearts_in_one_row_and_a_still_food_bar() {
        let hud = HudState { tick: 3, health: 20.0, max_health: 20.0, ..HudState::default() };
        let got = offsets(&hud, 20, 5.0, true);
        assert_eq!(got.health.len(), 10);
        assert_eq!(got.health[0], (0, 0));
        assert_eq!(got.health[9], (72, 0));
        assert_eq!(got.food[0], (-9, 0));
        assert_eq!(got.food[9], (-81, 0));
    }

    #[test]
    fn extra_rows_of_hearts_stack_upward_with_a_shrinking_row_height() {
        let hud = HudState { tick: 1, health: 20.0, max_health: 40.0, absorption: 20.0, ..HudState::default() };
        let got = offsets(&hud, 20, 5.0, true);
        assert_eq!(got.health.len(), 30);
        assert_eq!(got.health[10], (0, -9), "second row, row height 9 for three rows");
        assert_eq!(got.health[20], (0, -18));
    }

    #[test]
    fn a_huge_max_health_gives_no_bars_like_the_original() {
        let hud = HudState { tick: 1, health: 20.0, max_health: 5000.0, ..HudState::default() };
        assert!(offsets(&hud, 20, 5.0, true).health.is_empty());
    }

    // ---- food components of vanilla and modded items --------------------------------------

    #[test]
    fn a_vanilla_food_reads_its_nutrition_and_saturation() {
        // A plain apple: the `minecraft:food` component of vanilla's item report.
        let food = Tag::compound([
            ("nutrition", Tag::Int(4)),
            ("saturation", Tag::Double(f64::to_bits(2.4))),
            ("can_always_eat", Tag::Byte(0)),
        ]);
        assert_eq!(
            parse_food(Some(&food), None),
            Some(Food { nutrition: 4, saturation: 2.4, always: false, rotten: false, regeneration: 0.0 })
        );
    }

    #[test]
    fn a_modded_food_reads_its_own_modified_nutrition_and_saturation() {
        // A food another mod added or changed: 8 hunger and 12.8 saturation, always edible.
        let food = Tag::compound([
            ("nutrition", Tag::Int(8)),
            ("saturation", Tag::Float(12.8_f32.to_bits())),
            ("can_always_eat", Tag::Byte(1)),
        ]);
        let got = parse_food(Some(&food), None).expect("a food component with nutrition is food");
        assert_eq!((got.nutrition, got.saturation, got.always), (8, 12.8, true));
        // The values are those of the component, not the vanilla item's defaults.
        assert_ne!(got.nutrition, 4);
        assert_ne!(got.saturation, 2.4);
    }

    #[test]
    fn an_item_without_a_food_component_is_not_food() {
        // A non-food item has no `minecraft:food` component at all.
        assert_eq!(parse_food(None, None), None);
        // And a component that is not the food shape is refused too.
        let not_food = Tag::compound([("nutrition", Tag::String("four".into()))]);
        assert_eq!(parse_food(Some(&not_food), None), None);
    }

    #[test]
    fn absent_or_incomplete_food_data_gives_nothing() {
        // Missing component data, an empty compound and a food tag without nutrition.
        assert_eq!(parse_food(None, Some(&Tag::compound(Vec::<(&str, Tag)>::new()))), None);
        let empty = Tag::compound(Vec::<(&str, Tag)>::new());
        assert_eq!(parse_food(Some(&empty), None), None);
        let no_nutrition = Tag::compound([("saturation", Tag::Double(f64::to_bits(2.4)))]);
        assert_eq!(parse_food(Some(&no_nutrition), None), None);
    }

    #[test]
    fn saturation_zero_draws_nothing_and_keeps_the_x0_tooltip_row() {
        assert_eq!(saturation_bars(0.0), Bars { icons: 1, note: Some(0) });
        assert_eq!(saturation_icon_range(0.0, 0.0), Some((0, 0, 0.0)));
        // A food with no saturation still uses the row path (one icon and x0 above).
        assert_eq!(saturation_cell(0.0, 0), 4);
    }

    #[test]
    fn a_very_high_or_broken_saturation_stays_bounded() {
        // Very high: the overlay caps at ten icons, the tooltip at one icon and a note.
        assert_eq!(saturation_icon_range(0.0, 1_000_000.0), Some((0, 10, 20.0)));
        assert_eq!(saturation_icon_range(5.0, 1_000_000.0), Some((2, 10, 20.0)));
        assert_eq!(saturation_icon_range(f32::MAX, f32::MAX).map(|r| r.1), Some(10));
        let bars = saturation_bars(1_000_000.0);
        assert_eq!((bars.icons, bars.note), (1, Some(500_000)));
        let bars = saturation_bars(f32::MAX);
        assert_eq!(bars.icons, 1);
        assert!(bars.note.is_some());
        // Non-finite values draw no overlay and a non-finite component reads as none.
        assert_eq!(saturation_icon_range(f32::NAN, 0.0), None);
        assert_eq!(saturation_icon_range(0.0, f32::INFINITY), None);
        assert_eq!(saturation_bars(f32::NAN).icons, 1);
        let bad = Tag::compound([
            ("nutrition", Tag::Int(4)),
            ("saturation", Tag::Double(f64::to_bits(f64::NAN))),
        ]);
        let got = parse_food(Some(&bad), None).expect("nutrition is still present");
        assert_eq!(got.saturation, 0.0);
        // The preview gain stays finite and non-negative.
        let held = Food {
            nutrition: 4,
            saturation: 2.4,
            always: false,
            rotten: false,
            regeneration: 0.0,
        };
        assert_eq!(saturation_gained(i32::MAX, 5.0, &held), 2.4);
        assert_eq!(saturation_gained(20, f32::NAN, &held), 0.0);
    }

    #[test]
    fn a_huge_exhaustion_or_food_level_does_not_spin_or_panic() {
        // A bad exhaustion must finish at once and stay finite.
        let health = estimated_health(20, 5.0, 1e30);
        assert!(health.is_finite());
        assert_eq!(health, 0.0, "a huge exhaustion drains the food before healing");
        assert_eq!(estimated_health(20, 5.0, f32::NAN), 0.0);
        assert_eq!(estimated_health(20, f32::NAN, 0.0), 0.0);
        // The ordinary estimation still matches the golden table.
        let golden = EST
            .iter()
            .find(|(food, sat, exh, _)| {
                *food == 20
                    && *sat == 5.0_f32.to_bits()
                    && *exh == 4.0_f32.to_bits()
            })
            .expect("golden entry");
        assert_eq!(estimated_health(20, 5.0, 4.0).to_bits(), golden.3);
        // Saturating nutrition does not overflow in the previews.
        let held = Food {
            nutrition: i32::MAX,
            saturation: 2.4,
            always: true,
            rotten: false,
            regeneration: 0.0,
        };
        assert!(health_increment(10.0, 20.0, 20, 5.0, 0.0, &held, true).is_finite());
        assert_eq!(hunger_icon_range(20, i32::MAX), Some((10, 10, 20)));
        assert_eq!(hunger_icon_range(i32::MIN, i32::MAX), Some((0, 0, 0)));
    }

    #[test]
    fn extreme_offsets_and_random_bounds_do_not_divide_by_zero_or_overflow() {
        // 1431655765 * 3 + 1 wraps to zero in 32-bit arithmetic.
        for level in [1431655765, i32::MIN, i32::MAX, -1, 0, 20] {
            for tick in [-1, i32::MIN, 0, i32::MAX] {
                let hud = HudState {
                    tick,
                    health: 2.0,
                    max_health: 20.0,
                    ..HudState::default()
                };
                let got = offsets(&hud, level, 0.0, true);
                assert_eq!(got.food.len(), 10);
            }
        }
        let hud = HudState { tick: -1, health: f32::NAN, max_health: f32::NAN, ..HudState::default() };
        assert!(offsets(&hud, 20, 0.0, true).health.is_empty());
        let mut random = JavaRandom::new(1);
        assert_eq!(random.next_int(0), 0);
        assert_eq!(random.next_int(1), 0);
    }

    #[test]
    fn the_estimate_ignores_a_broken_saturation_or_count() {
        let mut track = Track::new();
        track.step(20, 5.0, 0.0);
        assert!(track.valid);
        track.step(20, f32::NAN, 1.0);
        assert!(!track.valid);
        track.step(20, 5.0, 0.0);
        assert!(track.valid);
        track.step(20, 5.0, f32::INFINITY);
        assert!(!track.valid);
        // A huge count jump pays its cycles in bulk instead of looping.
        track.step(20, 5.0, 0.0);
        track.step(20, 5.0, 1e30);
        assert_eq!(track.saturation, 0.0);
        assert!((0.0..MAX_EXHAUSTION).contains(&track.exhaustion));
        assert_eq!(fold_exhaustion(f32::NAN), 0.0);
        assert_eq!(exhaustion_strip_width(f32::NAN), 0.0);
        assert_eq!(exhaustion_strip_width(f32::INFINITY), 0.0);
    }

    #[test]
    fn hunger_bars_handles_the_smallest_and_largest_nutrition() {
        let min = hunger_bars(i32::MIN).expect("an extreme value still makes one icon");
        assert_eq!(min.icons, 1);
        assert!(min.note.is_some());
        let max = hunger_bars(i32::MAX).expect("an extreme value still makes one icon");
        assert_eq!((max.icons, max.note), (1, Some(1_073_741_824)));
        assert_eq!(hunger_bars(0), None);
        assert_eq!(hunger_bars(-1).map(|b| b.icons), Some(1));
        assert!(!hunger_icon_is_half(i32::MIN, 0, false));
        assert!(!hunger_icon_is_half(4, 1, false));
        assert!(hunger_icon_is_half(3, 1, false));
    }

    #[test]
    fn the_flash_never_exceeds_its_maximum_and_starts_dark() {
        let mut flash = Flash::new();
        assert_eq!(flash.alpha, 0.0);
        let mut peak = 0.0_f32;
        for _ in 0..200 {
            flash.tick(0.65);
            assert!((0.0..=0.65).contains(&flash.alpha));
            peak = peak.max(flash.alpha);
        }
        assert!((peak - 0.65).abs() < 1e-6, "reaches the maximum: {peak}");
        let mut off = Flash::new();
        for _ in 0..40 {
            off.tick(0.0);
            assert_eq!(off.alpha, 0.0, "a zero maximum hides the flash");
        }
    }
}
