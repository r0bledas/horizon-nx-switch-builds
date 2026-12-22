//! Falling Leaves — slice 1: falling-leaf particles shed by leaf blocks.
//!
//! One flat SDK package (mod API 0.2), client-behaviour mod in a `both`
//! package so integrated single-player runs both halves. The pure rules
//! (which leaves, what chance, burst counts, spawn points) live in
//! [`runtime`]; this file is the glue: the client's ambient display-tick
//! picks (`block_animate_tick`), a leaf block part for the server decay
//! burst (`random_tick` at distance 7), the break burst (`break_block`), the
//! particle provider that drifts and fades each leaf, a submission counter
//! incremented where each route's spawn call is accepted, and the
//! `/fallingleaves spawned` readout command (a harness aid upstream does not
//! have; it exposes the counter parsed).
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use mod_api::{
    self, BlockAnimateTickEvent, BlockPart, BreakBlockEvent, ClientHost, Command, Flow, Hooks,
    LevelWriteHost, ModParticle, ParticleKey, ParticleOptions, ParticleProvider, RandomSource,
    RandomTickEvent, RegisterCommandsEvent, Registrar, RegistrationContext, RunModCommandEvent,
    ServerHost, Text,
};

pub mod runtime;

use runtime::{LeafKind, LeafState};

/// The two custom particle types, resolved once at registration.
struct Keys {
    regular: ParticleKey,
    conifer: ParticleKey,
}

static KEYS: OnceLock<Keys> = OnceLock::new();
/// Particles our three routes have submitted since launch (accepted calls).
static SPAWNED: AtomicU64 = AtomicU64::new(0);

const SPAWNED_USAGE: &str = "fallingleaves spawned";
const SPAWNED_LEVEL: u8 = 2;
const LEAVES_TAG: &str = "minecraft:leaves";

fn keys() -> Option<&'static Keys> {
    KEYS.get()
}

fn options_for(kind: LeafKind) -> Option<ParticleOptions> {
    let keys = keys()?;
    let key = match kind {
        LeafKind::Regular => keys.regular,
        LeafKind::Conifer => keys.conifer,
        LeafKind::None => return None,
    };
    Some(ParticleOptions::simple(key))
}

/// The kind for a server-side leaf, by the vanilla conifer rule (spruce);
/// the tag, not this, decides leaf-ness on the server paths.
fn server_kind(name: &str) -> LeafKind {
    if runtime::leaf_kind(name) == LeafKind::Conifer {
        LeafKind::Conifer
    } else {
        LeafKind::Regular
    }
}

/// Parse a canonical state string the host gives for a block state.
fn leaf_state(text: Option<String>) -> Option<LeafState> {
    text.as_deref().map(runtime::parse_leaf_state)
}

/// Draw `trials` booleans from a legacy random by float rolls.
fn binomial_from(trials: u32, mut draw: impl FnMut() -> bool) -> u32 {
    let draws: Vec<bool> = (0..trials).map(|_| draw()).collect();
    runtime::binomial_count(trials, &draws)
}

/// Provider motion: upstream's fall — gravity gathers speed (`yd -= 0.04 *
/// gravity`, gravity 0.08..0.12 per leaf, so about 0.004 a tick) with a
/// gentle sway, one sprite step every 10 ticks cycling the set, and a fade
/// over the last 16 ticks of the 200-tick life. Per-particle speed rides in
/// `velocity[1]`, seeded by the declared behaviour at spawn.
struct FallingLeaf;

impl ParticleProvider for FallingLeaf {
    fn tick(&self, particle: &mut ModParticle) {
        let age = particle.age;
        particle.velocity[1] = (particle.velocity[1] - 0.004).max(-0.06);
        let sway = (f64::from(age) * 0.11).sin() * 0.0015;
        particle.previous = particle.position;
        particle.position[0] += particle.velocity[0] + sway;
        particle.position[1] += particle.velocity[1];
        particle.position[2] += particle.velocity[2] + sway * 0.7;
        particle.frame = (age.div_euclid(10) as u32) % 5;
        let fade_start = runtime::LEAF_LIFESPAN - 16;
        if age >= fade_start {
            let left = (runtime::LEAF_LIFESPAN - age).max(0) as f32;
            particle.rgba[3] = (left / 16.0).clamp(0.0, 1.0);
        }
    }
}

/// The decay-burst part, attached to every block in `#minecraft:leaves`.
struct LeafPart;

#[mod_api::horizon_part]
impl BlockPart for LeafPart {
    /// Upstream hangs the decay burst on `LeavesBlock.randomTick` removing
    /// the block; this hook is asked just before that tick, so a leaf the
    /// rules say is about to decay (distance 7, not persistent) sheds its
    /// binomial burst (default 9 trials, spawned inside the block) and the
    /// vanilla tick then proceeds. The part is attached by tag, so the
    /// host's level writes are the send route (no LevelRef needed).
    fn random_tick(&self, level: &mut dyn LevelWriteHost, event: &mut RandomTickEvent) -> Flow {
        let Some(text) = level.state_string(event.state) else {
            return Flow::Continue;
        };
        let leaf = runtime::parse_leaf_state(&text);
        if !runtime::decay_burst(leaf.distance, leaf.persistent) {
            return Flow::Continue;
        }
        let Some(options) = options_for(server_kind(&leaf.name)) else {
            return Flow::Continue;
        };
        let pos = event.pos;
        let at = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        let mut seed = (pos.x as u64).wrapping_mul(0x9E37_79B9)
            ^ (pos.y as u64).wrapping_mul(0x85EB_CA6B)
            ^ (pos.z as u64).wrapping_mul(0xC2B2_AE35);
        let count = binomial_from(runtime::MAX_DECAY_LEAVES, || {
            // xorshift64*: deterministic per position, no host random needed.
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            (seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 63) == 0
        });
        if count > 0
            && level.send_particles(
                &options,
                Some(event.state),
                at,
                [0.4, 0.0, 0.4],
                0.0,
                i32::try_from(count).unwrap_or(0),
            )
        {
            SPAWNED.fetch_add(u64::from(count), Ordering::Relaxed);
        }
        Flow::Continue
    }
}

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, registrar: &mut dyn Registrar, _context: &RegistrationContext) {
        let _ = KEYS.set(Keys {
            regular: registrar.particle_key("fallingleaves:falling_leaf"),
            conifer: registrar.particle_key("fallingleaves:falling_leaf_conifer"),
        });
        registrar.block_part_tag(LEAVES_TAG, LeafPart);
    }

    /// The falling motion for both custom types (one provider instance each).
    fn register_particle_providers(
        &self,
        _context: &RegistrationContext,
        event: &mut mod_api::RegisterParticleProvidersEvent<'_>,
    ) {
        event
            .providers
            .register("fallingleaves:falling_leaf".into(), Arc::new(FallingLeaf));
        event.providers.register(
            "fallingleaves:falling_leaf_conifer".into(),
            Arc::new(FallingLeaf),
        );
    }

    /// Ambient shed: the client picked this block for a display tick. Fast
    /// exit for non-leaves (asked up to ~1,334 times a tick); the persistent
    /// gate and the chance come from the pure rules. The room check is the
    /// recorded approximation: no client block read exists at this pin, so
    /// the block below's collision boxes stand in for upstream's
    /// leaf-below + free-column test.
    fn block_animate_tick(&self, host: &mut dyn ClientHost, event: &mut BlockAnimateTickEvent<'_>) {
        let id = event.state.block().id(&*host);
        let kind = runtime::leaf_kind(&id);
        if kind == LeafKind::None || spawn_chance_is_zero(kind) {
            return;
        }
        let persistent =
            leaf_state(host.block_state_string(event.state)).is_some_and(|leaf| leaf.persistent);
        let roll = event.random.next_float();
        if !runtime::should_spawn(kind, persistent, roll) {
            return;
        }
        let pos = event.pos;
        let rx = f64::from(event.random.next_float());
        let rz = f64::from(event.random.next_float());
        let below = [pos[0], pos[1] - 1, pos[2]];
        let boxes = host.block_collision(below);
        let spawn_y = f64::from(pos[1]) - 0.1;
        let blocked = boxes
            .iter()
            .any(|b| b[4] > spawn_y - 0.5 && b[1] < spawn_y + 0.1);
        if blocked {
            return;
        }
        let at = runtime::spawn_position(pos, rx, rz, true);
        if let Some(options) = options_for(kind)
            && host.add_particle(&options, at, [0.0, 0.0, 0.0])
        {
            SPAWNED.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Break burst: a player breaking a leaf sheds the upstream hit burst
    /// (binomial over 3 trials) before the block goes. Non-leaves exit on
    /// the tag read.
    fn break_block(&self, host: &mut dyn ServerHost, event: &mut BreakBlockEvent<'_>) -> Flow {
        let name = event.state.block().id(&*host);
        let is_leaf = host
            .block_key(&name)
            .and_then(|key| host.block_in_tag(key, LEAVES_TAG))
            .unwrap_or(false);
        if !is_leaf {
            return Flow::Continue;
        }
        if let Some(options) = options_for(server_kind(&name)) {
            let pos = event.pos;
            let at = [
                f64::from(pos[0]) + 0.5,
                f64::from(pos[1]) + 0.5,
                f64::from(pos[2]) + 0.5,
            ];
            if let Some(level) = host.level(host.dimension()) {
                let count = 1 + binomial_from(runtime::BREAK_TRIALS, || {
                    // No host random copy is held across the hook; a float
                    // from the level's random would do, but the burst only
                    // needs a fair coin: reuse the position-seeded stream.
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    (pos, SPAWNED.load(Ordering::Relaxed)).hash(&mut hasher);
                    (hasher.finish() & 1) == 0
                });
                if level.send_particles(
                    host,
                    &options,
                    Some(event.state),
                    at,
                    [0.4, 0.0, 0.4],
                    0.0,
                    i32::try_from(count).unwrap_or(0),
                ) {
                    SPAWNED.fetch_add(u64::from(count), Ordering::Relaxed);
                }
            }
        }
        Flow::Continue
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event
            .commands
            .push(Command::op(SPAWNED_USAGE, SPAWNED_LEVEL));
    }

    /// `/fallingleaves spawned`: the parsed client-visible spawn count.
    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        let literals: Vec<&str> = event.command.literals.iter().map(String::as_str).collect();
        if literals.as_slice() != ["fallingleaves", "spawned"] {
            return Flow::Continue;
        }
        let count = SPAWNED.load(Ordering::Relaxed);
        let _ = host
            .commands()
            .feedback(Text::literal(format!("fallingleaves spawned={count}")));
        Flow::Cancel
    }
}

fn spawn_chance_is_zero(kind: LeafKind) -> bool {
    runtime::spawn_chance(kind) == 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readout_is_operator_only() {
        assert_eq!(SPAWNED_LEVEL, 2);
    }

    #[test]
    fn conifer_default_is_fast_exited() {
        assert!(spawn_chance_is_zero(LeafKind::Conifer));
        assert!(!spawn_chance_is_zero(LeafKind::Regular));
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("fallingleaves", Box::new(Mod::default()))
}

