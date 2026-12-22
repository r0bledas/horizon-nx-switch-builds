//! Fast Leaf Decay: leaves that lost their tree fall away within a second or two.
//!
//! The game lets a leaf block decay only when it is picked for a random tick, so a felled tree
//! hangs in the air for minutes. This mod watches the leaves and, a few ticks after one changes
//! (a log below it went, or its distance to the nearest log grew), asks the game to give that
//! leaf its random tick right away. The game's own code then decides: a leaf that still has a
//! log within reach, or that a player placed, stays; one that has lost its tree decays with its
//! usual drops (saplings, sticks, apples), sound and effects, and the change it makes wakes its
//! neighbours in turn. The mod removes no block and drops no item itself.
//!
//! Server side only. The state sits behind one lock, never held while the game is called, since
//! the calls it makes (a decaying leaf) come back into `block_changed`.
mod names;
mod queue;

use mod_api::{
    BlockChangedEvent, Host, HostSide, Hooks, LevelHost, LevelRef, LevelTickPostEvent, Registrar,
    RegistrationContext, SettingSpec,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

const MOD_ID: &str = "fastleafdecay";
const ENABLED: &str = "enabled";
const MIN_DELAY: &str = "min_delay";
const MAX_DELAY: &str = "max_delay";

/// How many queued leaves one level may give a random tick per game tick.
const BUDGET: usize = 64;
/// How often (in level ticks, over all levels) the settings are read again.
const SETTINGS_EVERY: u64 = 100;

/// Off until the player switches it on in Options > Mods: it changes how the world behaves.
const DEFAULT_ON: bool = false;

static ON: AtomicBool = AtomicBool::new(DEFAULT_ON);
static MIN: AtomicI64 = AtomicI64::new(4);
static MAX: AtomicI64 = AtomicI64::new(12);
static TICKS: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct State {
    /// The waiting leaves of each level, by the level's id (`minecraft:overworld`).
    levels: HashMap<String, queue::Queue>,
    rng: queue::Rng,
}

struct FastLeafDecay {
    state: Mutex<State>,
}

impl Default for FastLeafDecay {
    fn default() -> Self {
        FastLeafDecay { state: Mutex::new(State { levels: HashMap::new(), rng: queue::Rng::new(0x9E37_79B9_7F4A_7C15) }) }
    }
}

/// A setting's name in Options > Mods. The API takes a translation key; with no language file
/// in this mod the key is shown as it is, so it is the English name itself.
fn label(key: &str) -> &'static str {
    match key {
        ENABLED => "Fast leaf decay",
        MIN_DELAY => "Shortest wait before a leaf falls (ticks)",
        _ => "Longest wait before a leaf falls (ticks)",
    }
}

/// Reads the settings the player may have changed in Options > Mods.
fn refresh_settings(h: &dyn Host) {
    let read = |key: &str| h.setting(MOD_ID, key).map(|s| s.trim().to_ascii_lowercase());
    if let Some(v) = read(ENABLED) {
        match v.as_str() {
            "true" | "on" | "1" => ON.store(true, Ordering::Relaxed),
            "false" | "off" | "0" => ON.store(false, Ordering::Relaxed),
            _ => {}
        }
    }
    for (key, cell) in [(MIN_DELAY, &MIN), (MAX_DELAY, &MAX)] {
        if let Some(n) = read(key).and_then(|v| v.parse::<f64>().ok()).filter(|n| n.is_finite()) {
            cell.store(n.clamp(1.0, 200.0) as i64, Ordering::Relaxed);
        }
    }
}

/// Whether the leaf at `pos` has lost its support and the game would let it decay: not placed by
/// a player (`persistent`), and as far from a log as a leaf can be (`distance` 7).
fn is_decaying_leaf(level: LevelRef, h: &dyn Host, pos: [i32; 3]) -> bool {
    let Some(block) = level.block(h, pos) else {
        return false;
    };
    let is_leaves = names::is_leaves(&block.id(h)) || h.block_in_tag(block, "minecraft:leaves") == Some(true);
    if !is_leaves {
        return false;
    }
    if level.block_property(h, pos, "persistent").as_deref() == Some("true") {
        return false;
    }
    level.block_property(h, pos, "distance").and_then(|d| d.trim().parse::<u8>().ok()) == Some(7)
}

#[mod_api::horizon_mod]
impl Hooks for FastLeafDecay {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let _ = r.register_setting(SettingSpec::toggle(ENABLED, label(ENABLED), DEFAULT_ON));
        let _ = r.register_setting(SettingSpec::range(MIN_DELAY, label(MIN_DELAY), 1.0, 100.0, 1.0, 4.0));
        let _ = r.register_setting(SettingSpec::range(MAX_DELAY, label(MAX_DELAY), 1.0, 100.0, 1.0, 12.0));
    }

    fn block_changed(&self, level: &dyn LevelHost, event: &mut BlockChangedEvent) {
        if !ON.load(Ordering::Relaxed) {
            return;
        }
        let new_is_leaves = level.state_block(event.new).is_some_and(names::is_leaves);
        let log_removed = level.state_block(event.old).is_some_and(names::is_log)
            && !level.state_block(event.new).is_some_and(names::is_log);
        if !new_is_leaves && !log_removed {
            return;
        }
        let dim = event.dimension.key().id().to_owned();
        let at = [event.pos.x, event.pos.y, event.pos.z];
        let (min, max) = (MIN.load(Ordering::Relaxed), MAX.load(Ordering::Relaxed));
        let mut s = lock(&self.state);
        let State { levels, rng } = &mut *s;
        let q = levels.entry(dim).or_default();
        if new_is_leaves {
            // A leaf that changed may have lost its last log: look at it again soon.
            q.push(at, rng.delay(min, max));
        } else {
            // A log went: the leaves around it may have lost their tree.
            for n in queue::neighbours(at) {
                q.push(n, rng.delay(min, max));
            }
        }
    }

    fn level_tick_post(&self, side: HostSide, event: &mut LevelTickPostEvent) {
        let HostSide::Server(host) = side else {
            return;
        };
        let level = event.level;
        let dim = {
            let h: &dyn Host = host;
            if TICKS.fetch_add(1, Ordering::Relaxed) % SETTINGS_EVERY == 0 {
                refresh_settings(h);
            }
            match level.dimension().id(h) {
                Some(dim) => dim,
                None => return,
            }
        };
        let due = {
            let mut s = lock(&self.state);
            let q = s.levels.entry(dim).or_default();
            q.tick();
            if !ON.load(Ordering::Relaxed) {
                q.clear();
                return;
            }
            q.take_due(BUDGET)
        };
        // The lock is free here: a decaying leaf comes back into `block_changed`.
        for pos in due {
            let decays = {
                let h: &dyn Host = host;
                is_decaying_leaf(level, h, pos)
            };
            if decays {
                level.block_random_tick(host, pos);
            }
        }
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("fastleafdecay", Box::new(FastLeafDecay::default()))
}

