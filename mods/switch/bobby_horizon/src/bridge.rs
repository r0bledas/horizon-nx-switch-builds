//! The meeting point of the mod's two halves, plain std only:
//! - the game side (src/game_side/bobby.rs, a `[[native.module]]` called from the mixins),
//!   which runs inside game functions and owns the game's chunks but cannot use `mod_api`;
//! - the hooks in lib.rs, which own settings and `data_files()` but cannot touch chunks.
//!
//! Both run on the client's game thread; the mutex only makes the statics safe.
//! Columns cross as zlib-compressed chunk NBT blobs.
use std::collections::{BTreeSet, VecDeque};
use std::sync::Mutex;

/// Most columns waiting to be injected at once: bounds memory, and the hooks refill it.
pub const INJECT_QUEUE_MAX: usize = 64;
/// Most columns the game side injects per frame: each one remeshes it and its neighbours.
pub const INJECT_PER_FRAME: usize = 4;

/// What the options say, as the game side needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    /// Chunks around the player kept and filled from the cache (Chebyshev radius).
    pub distance: i32,
}

/// Where the player is, as the game side sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    /// The server's address as typed (`mc.example.net:25565`).
    pub server: String,
    /// The level key and the server's hashed seed: `minecraft:overworld@-123`, so two worlds
    /// behind one proxy address keep apart (as Bobby keys by seed).
    pub dimension: String,
    /// The server's chunk centre (`SetChunkCacheCenter`).
    pub center: (i32, i32),
}

/// A column crossing between the halves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob {
    /// The server it came from: captured columns may reach the hooks after the context is gone.
    pub server: String,
    pub dimension: String,
    pub chunk: [i32; 2],
    pub bytes: Vec<u8>,
}

struct State {
    config: Config,
    context: Option<Context>,
    /// Captured by the game side, for the hooks to store.
    saved: Vec<Blob>,
    /// Loaded by the hooks, for the game side to inject.
    inject: VecDeque<Blob>,
    /// Columns put in from the cache, not sent by the server: never saved back (they are
    /// not news) until the server sends the real one.
    fake: BTreeSet<(String, [i32; 2])>,
}

static STATE: Mutex<State> = Mutex::new(State {
    config: Config { enabled: false, distance: 0 },
    context: None,
    saved: Vec::new(),
    inject: VecDeque::new(),
    fake: BTreeSet::new(),
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- hooks side

pub fn set_config(config: Config) {
    state().config = config;
}

pub fn context() -> Option<Context> {
    state().context.clone()
}

/// Columns captured since the last call.
pub fn take_saved() -> Vec<Blob> {
    std::mem::take(&mut state().saved)
}

/// Whether more columns may be offered, and how many.
pub fn inject_room() -> usize {
    INJECT_QUEUE_MAX.saturating_sub(state().inject.len())
}

/// Whether a column is waiting to be injected or was injected and not replaced since.
pub fn is_pending_or_fake(dimension: &str, chunk: [i32; 2]) -> bool {
    let s = state();
    s.fake.contains(&(dimension.to_owned(), chunk))
        || s.inject.iter().any(|b| b.dimension == dimension && b.chunk == chunk)
}

pub fn offer_inject(blob: Blob) {
    let mut s = state();
    if s.inject.len() < INJECT_QUEUE_MAX {
        s.inject.push_back(blob);
    }
}

/// The server sent this column: it is real again.
pub fn mark_real(dimension: &str, chunk: [i32; 2]) {
    state().fake.remove(&(dimension.to_owned(), chunk));
}

// ---------------------------------------------------------------- game side

pub fn config() -> Config {
    state().config
}

/// Updates the context; cheap when nothing changed (called every frame).
pub fn update_context(server: &str, level: &str, hashed_seed: i64, center: (i32, i32)) {
    let mut s = state();
    let dimension_matches = |d: &str| {
        d.strip_prefix(level)
            .and_then(|rest| rest.strip_prefix('@'))
            .is_some_and(|seed| seed == hashed_seed.to_string())
    };
    match &mut s.context {
        Some(c) if c.server == server && dimension_matches(&c.dimension) => c.center = center,
        slot => {
            *slot = Some(Context {
                server: server.to_owned(),
                dimension: format!("{level}@{hashed_seed}"),
                center,
            });
        }
    }
}

pub fn clear_context() {
    let mut s = state();
    s.context = None;
    s.inject.clear();
    s.fake.clear();
}

pub fn push_saved(blob: Blob) {
    state().saved.push(blob);
}

/// Up to `max` columns to inject.
pub fn take_inject(max: usize) -> Vec<Blob> {
    let mut s = state();
    let n = max.min(s.inject.len());
    s.inject.drain(..n).collect()
}

pub fn mark_fake(dimension: &str, chunk: [i32; 2]) {
    state().fake.insert((dimension.to_owned(), chunk));
}

pub fn is_fake(dimension: &str, chunk: [i32; 2]) -> bool {
    state().fake.contains(&(dimension.to_owned(), chunk))
}

/// The level is going: none of its columns stay, real or fake.
pub fn forget_fakes(dimension: &str) {
    let mut s = state();
    s.fake.retain(|(d, _)| d != dimension);
    s.inject.retain(|b| b.dimension != dimension);
}

/// Chebyshev distance from `center`, the shape vanilla's view distance uses.
pub fn chunk_distance(center: (i32, i32), chunk: [i32; 2]) -> i32 {
    (chunk[0] - center.0).abs().max((chunk[1] - center.1).abs())
}

/// Columns within `radius` of `center`, nearest rings first.
pub fn spiral(center: (i32, i32), radius: i32) -> impl Iterator<Item = [i32; 2]> {
    (0..=radius.max(0)).flat_map(move |r| {
        let ring: Vec<[i32; 2]> = if r == 0 {
            vec![[center.0, center.1]]
        } else {
            let (x0, z0, x1, z1) = (center.0 - r, center.1 - r, center.0 + r, center.1 + r);
            let mut v = Vec::with_capacity(8 * r as usize);
            for x in x0..=x1 {
                v.push([x, z0]);
                v.push([x, z1]);
            }
            for z in z0 + 1..z1 {
                v.push([x0, z]);
                v.push([x1, z]);
            }
            v
        };
        ring.into_iter()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The state is a process-wide static: one test exercises it end to end.
    #[test]
    fn halves_exchange_columns() {
        clear_context();
        update_context("mc.example.net:25565", "minecraft:overworld", -7, (3, 4));
        let c = context().unwrap();
        assert_eq!(c.dimension, "minecraft:overworld@-7");
        update_context("mc.example.net:25565", "minecraft:overworld", -7, (5, 4));
        assert_eq!(context().unwrap().center, (5, 4));
        update_context("mc.example.net:25565", "minecraft:the_nether", -7, (0, 0));
        assert_eq!(context().unwrap().dimension, "minecraft:the_nether@-7");

        let d = "minecraft:overworld@-7";
        push_saved(Blob { server: "s".into(), dimension: d.into(), chunk: [1, 2], bytes: vec![1] });
        assert_eq!(take_saved().len(), 1);
        assert!(take_saved().is_empty());

        for x in 0..(INJECT_QUEUE_MAX as i32 + 3) {
            offer_inject(Blob { server: "s".into(), dimension: d.into(), chunk: [x, 0], bytes: vec![] });
        }
        assert_eq!(inject_room(), 0);
        assert!(is_pending_or_fake(d, [2, 0]));
        let taken = take_inject(INJECT_PER_FRAME);
        assert_eq!(taken.len(), INJECT_PER_FRAME);
        mark_fake(d, taken[0].chunk);
        assert!(is_fake(d, [0, 0]));
        mark_real(d, [0, 0]);
        assert!(!is_fake(d, [0, 0]));
        mark_fake(d, [9, 9]);
        forget_fakes(d);
        assert!(!is_fake(d, [9, 9]));
        assert_eq!(inject_room(), INJECT_QUEUE_MAX);
        clear_context();
        assert!(context().is_none());
    }

    #[test]
    fn spiral_covers_square_nearest_first() {
        let cells: Vec<_> = spiral((10, -3), 2).collect();
        assert_eq!(cells.len(), 25);
        assert_eq!(cells[0], [10, -3]);
        let mut sorted = cells.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 25, "no cell twice");
        let d: Vec<_> = cells.iter().map(|&c| chunk_distance((10, -3), c)).collect();
        assert!(d.windows(2).all(|w| w[0] <= w[1]), "rings in order");
    }
}
