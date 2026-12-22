//! What the mixins and the mod's hooks hand each other. The mixins run inside the game, so
//! they can only reach the mod through its public functions.
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A bound on every queue, for ticks that run while nothing drains it.
const QUEUE: usize = 512;

/// What a mob or another player wears: its id, the item ids on its feet, legs, chest and
/// head, and whether it is a baby.
pub type Worn = (u32, [Option<String>; 4], bool);

#[derive(Default)]
pub(crate) struct Shared {
    pub worn: Vec<Worn>,
    pub charged: HashSet<u32>,
    /// Chickens whose variant the server sent: the variant's id.
    pub chickens: HashMap<u32, String>,
    pub sprints: Vec<[f64; 3]>,
    /// Position, lifetime and size.
    pub sparkles: Vec<([f64; 3], i32, f32)>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static MINIMAL: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, Option<Shared>> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn with<T>(f: impl FnOnce(&mut Shared) -> T) -> T {
    f(lock().get_or_insert_with(Shared::default))
}

pub fn creeper_powered(id: u32, powered: bool) {
    with(|s| {
        if powered {
            s.charged.insert(id);
        } else {
            s.charged.remove(&id);
        }
    });
}

pub fn chicken_variant(id: u32, variant: &str) {
    with(|s| s.chickens.insert(id, variant.to_owned()));
}

/// One `Entity.spawnSprintParticle` call, at the runner's feet.
pub fn sprint_particle(feet: [f64; 3]) {
    with(|s| {
        if s.sprints.len() < QUEUE {
            s.sprints.push(feet);
        }
    });
}

/// The armored entities near the camera this tick.
pub fn worn_armor(worn: Vec<Worn>) {
    with(|s| s.worn = worn);
}

/// Whether the Particles setting is Minimal.
pub fn particle_setting(minimal: bool) {
    MINIMAL.store(minimal, Ordering::Relaxed);
}

pub(crate) fn minimal() -> bool {
    MINIMAL.load(Ordering::Relaxed)
}

pub(crate) fn queue_sparkle(at: [f64; 3], lifetime: i32, size: f32) {
    with(|s| {
        if s.sparkles.len() < QUEUE {
            s.sparkles.push((at, lifetime, size));
        }
    });
}

pub fn take_sparkles() -> Vec<([f64; 3], i32, f32)> {
    with(|s| std::mem::take(&mut s.sparkles))
}

/// Entity ids belong to one level.
pub(crate) fn clear() {
    *lock() = None;
}
