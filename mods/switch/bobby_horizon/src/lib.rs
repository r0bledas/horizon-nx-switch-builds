//! Bobby Horizon: keeps the chunks a server sent and shows them past its view distance.
//!
//! Two halves meet in [`bridge`]:
//! - game side (src/game_side/bobby.rs plus src/mixins/, built by the launcher into the game):
//!   captures each column leaving the client level with the game's own chunk codec, keeps
//!   the ones within the chosen distance, injects cached ones, and widens the meshing radius;
//! - this crate's hooks: own the options and `host.data_files()`, store captured columns in
//!   region files, and pick which cached columns to inject next.
//!
//! The data-file service is bound to the mod whose hook is running, so every read and write
//! happens inside a hook, never on another thread (`NoCallingMod`).
pub mod bridge;
mod cache;
mod settings;

use cache::{ChunkKey, Entry, RegionCache, RegionKey, Store};
use mod_api::{
    self, ClientChunkLoadEvent, ClientHost, ClientLevelUnloadEvent, ClientTickPostEvent,
    ConfigEntryKind, ConfigFileError, ConfigFiles, ConfigPath, Hooks, Registrar,
    RegistrationContext,
};
use settings::Settings;
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Ticks between region flushes to disk (20 ticks = 1 second).
const FLUSH_EVERY: u64 = 200;
/// Ticks between injection plans.
const PLAN_EVERY: u64 = 10;
/// Most columns read and offered per plan.
const OFFER_PER_PLAN: usize = 16;

/// Hook-side state. A `static` is shared by every `Game` in the process
/// (docs: native-route/6-native-state.md); it is keyed by server and level throughout.
struct HookState {
    cache: RegionCache,
    ticks: u64,
    /// Servers whose old cache was pruned this session.
    pruned: HashSet<String>,
}

static HOOKS: Mutex<Option<HookState>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut HookState) -> R) -> R {
    let mut guard = HOOKS.lock().unwrap_or_else(|e| e.into_inner());
    let state = guard.get_or_insert_with(|| HookState {
        cache: RegionCache::default(),
        ticks: 0,
        pruned: HashSet::new(),
    });
    f(state)
}

/// [`Store`] over the game's data-file service. Only valid while one of this mod's hooks runs.
struct DataFiles(&'static dyn ConfigFiles);

fn path(p: &str) -> Result<ConfigPath, String> {
    if p.is_empty() { Ok(ConfigPath::root()) } else { ConfigPath::new(p).map_err(|e| format!("{p}: {e}")) }
}

impl Store for DataFiles {
    fn read(&self, p: &str) -> Result<Option<Vec<u8>>, String> {
        match self.0.read(&path(p)?) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(ConfigFileError::NotFound) => Ok(None),
            Err(e) => Err(format!("{p}: {e}")),
        }
    }

    fn write(&self, p: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.write(&path(p)?, bytes).map_err(|e| format!("{p}: {e}"))
    }

    fn list(&self, folder: &str, after: Option<&str>, limit: u32) -> Result<Vec<Entry>, String> {
        match self.0.list(&path(folder)?, after, limit) {
            Ok(entries) => Ok(entries
                .into_iter()
                .map(|e| Entry {
                    is_dir: matches!(e.stat.kind, ConfigEntryKind::Folder),
                    len: e.stat.len,
                    modified_millis: e.stat.modified_millis,
                    name: e.name,
                })
                .collect()),
            Err(ConfigFileError::NotFound) => Ok(Vec::new()),
            Err(e) => Err(format!("{folder}: {e}")),
        }
    }
}

fn store(host: &dyn ClientHost) -> DataFiles {
    DataFiles(host.data_files())
}

fn now_millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    /// Declares the options shown on the mod's page in Options > Mods.
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        settings::register(registrar);
    }

    /// The server sent this column: a cached copy put there before is replaced by it.
    fn client_chunk_load(&self, _host: &mut dyn ClientHost, event: &mut ClientChunkLoadEvent<'_>) {
        if let Some(context) = bridge::context() {
            if context.dimension.split('@').next() == Some(event.dimension) {
                bridge::mark_real(&context.dimension, event.chunk);
            }
        }
    }

    /// Leaving a level: everything captured so far reaches the disk.
    fn client_level_unload(&self, host: &mut dyn ClientHost, _: &mut ClientLevelUnloadEvent<'_>) {
        with_state(|state| {
            store_captured(&*host, state);
            if let Err(e) = state.cache.flush(&store(&*host)) {
                eprintln!("bobby_horizon: cannot save the cache: {e}");
            }
        });
    }

    /// The hooks' clock: options to the game side, captured columns to regions, regions to
    /// disk, and the next cached columns to inject.
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let settings = Settings::read(&*host);
        bridge::set_config(bridge::Config { enabled: settings.enabled, distance: settings.distance });
        with_state(|state| {
            state.ticks += 1;
            store_captured(&*host, state);
            let Some(context) = bridge::context() else { return };
            if let Some(max_age) = settings.delete_after {
                if state.pruned.insert(context.server.clone()) {
                    prune(&*host, state, &context.server, max_age.as_millis() as u64);
                }
            }
            if settings.enabled && state.ticks % PLAN_EVERY == 0 {
                plan_injections(&*host, state, &context, settings.distance);
            }
            if state.ticks % FLUSH_EVERY == 0 {
                if let Err(e) = state.cache.flush(&store(&*host)) {
                    eprintln!("bobby_horizon: cannot save the cache: {e}");
                }
                let reach = settings.distance / cache::REGION + 2;
                let center = context.center;
                state.cache.evict(|k: &RegionKey| {
                    k.server == context.server
                        && k.dimension == context.dimension
                        && (k.region[0] - center.0.div_euclid(cache::REGION)).abs() <= reach
                        && (k.region[1] - center.1.div_euclid(cache::REGION)).abs() <= reach
                });
            }
        });
    }
}

/// Puts the columns the game side captured into their regions (in memory until a flush).
fn store_captured(host: &dyn ClientHost, state: &mut HookState) {
    let captured = bridge::take_saved();
    if captured.is_empty() {
        return;
    }
    let files = store(host);
    let now = now_millis();
    for blob in captured {
        let key = ChunkKey { server: blob.server, dimension: blob.dimension, chunk: blob.chunk };
        if let Err(e) = state.cache.save(&files, &key, blob.bytes, now) {
            eprintln!("bobby_horizon: cannot cache {key:?}: {e}");
        }
    }
}

/// Offers the nearest cached columns the level lacks, within the chosen distance.
fn plan_injections(host: &dyn ClientHost, state: &mut HookState, context: &bridge::Context, distance: i32) {
    let room = bridge::inject_room().min(OFFER_PER_PLAN);
    if room == 0 {
        return;
    }
    let level_key = context.dimension.split('@').next().unwrap_or_default();
    let Some(level) = host.level(level_key) else { return };
    let files = store(host);
    let mut offered = 0;
    for chunk in bridge::spiral(context.center, distance) {
        if offered == room {
            break;
        }
        if level.is_loaded(host, [chunk[0] * 16, 0, chunk[1] * 16])
            || bridge::is_pending_or_fake(&context.dimension, chunk)
        {
            continue;
        }
        let key = ChunkKey { server: context.server.clone(), dimension: context.dimension.clone(), chunk };
        match state.cache.load(&files, &key) {
            Ok(Some(bytes)) => {
                bridge::offer_inject(bridge::Blob { server: key.server, dimension: key.dimension, chunk, bytes });
                offered += 1;
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("bobby_horizon: cannot read the cache: {e}");
                return;
            }
        }
    }
}

/// Removes this server's columns not seen for `max_age_millis`, once per session.
fn prune(host: &dyn ClientHost, state: &mut HookState, server: &str, max_age_millis: u64) {
    match state.cache.prune(&store(host), server, max_age_millis, now_millis()) {
        Ok(0) => {}
        Ok(n) => eprintln!("bobby_horizon: removed {n} unused cached chunks of {server}"),
        Err(e) => eprintln!("bobby_horizon: cannot prune {server}: {e}"),
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("bobby_horizon", Box::new(Mod::default()))
}

