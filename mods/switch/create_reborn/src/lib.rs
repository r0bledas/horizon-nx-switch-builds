//! Create Reborn — the one `impl Hooks` at the crate root.
//!
//! Slice 1 kinetic core: a creative motor seeds rotation, shafts carry it
//! straight along their `axis`, and a cogwheel meshing beside another cogwheel
//! reverses it. The rules live in [`runtime`] (pure, unit-tested); this module
//! is only the glue:
//!
//! | Hook | When it runs | What the glue does |
//! |---|---|---|
//! | [`Hooks::block_changed`] | a block state was committed | seeds a re-solve from the changed position when one of our blocks changes |
//! | [`Hooks::level_tick_post`] | after a level's tick pass, that level in place | re-solves each tracked motor's network from live block states and writes the speed class into each block's `speed` property |
//! | [`Hooks::server_tick`] | start of a running server tick | drops all state when the world epoch changes |
//! | [`Hooks::player_command`] | a player typed `/crb speed …` | re-solves the queried block's network and replies with the exact state and RPM |
//!
//! Reads happen through the level in place (never a bare position), and writes
//! go through `set_block_property`, which leaves the block entity alone. The
//! solved speed is recomputed from the world every tick pass — slice 1 keeps
//! no saved compound of its own (recorded deviation in `notes.md`).
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard};

use mod_api::{
    self, BlockChangedEvent, Command, Flow, Hooks, HostSide, LevelHost, LevelKey, LevelRef,
    LevelTickPostEvent, PlayerCommandEvent, RegisterCommandsEvent, Registrar, RegistrationContext,
    ServerHost, ServerTickEvent, ServerTickPhase, Text, WorldEpoch,
};

pub mod runtime;

use runtime::{Axis, Kind, Node};

const SHAFT: &str = "create_reborn:shaft";
const COGWHEEL: &str = "create_reborn:cogwheel";
const MOTOR: &str = "create_reborn:creative_motor";
/// Largest network one solve walks. Slice-1 networks are a handful of blocks;
/// the cap keeps a stray motor in a huge build from stalling a tick pass.
const MAX_NODES: usize = 512;

#[derive(Default)]
struct Core {
    epoch: Option<WorldEpoch>,
    /// Kinetic positions that changed and owe a re-solve at the next pass.
    /// Seeding from the changed block (not only from motors) is what drains a
    /// network that lost its motor — or never had one — back to `stop`.
    dirty: HashSet<(LevelKey, [i32; 3])>,
}

#[derive(Default)]
struct Mod {
    core: Mutex<Core>,
}

impl Mod {
    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().expect("create_reborn state lock poisoned")
    }
}

/// One kinetic block read from a state string: its id, node, and speed class.
struct Live {
    name: String,
    node: Node,
    speed: String,
}

fn parse_state(text: &str) -> Option<Live> {
    let (name, props) = text.split_once('[').unwrap_or((text, ""));
    let props = props.strip_suffix(']').unwrap_or(props);
    let get = |key: &str| -> String {
        props
            .split(',')
            .find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                (k == key).then(|| v.to_owned())
            })
            .unwrap_or_default()
    };
    let speed = get("speed");
    let node = match name {
        SHAFT | COGWHEEL => {
            let axis = match get("axis").as_str() {
                "x" => Axis::X,
                "y" => Axis::Y,
                _ => Axis::Z,
            };
            Node {
                pos: [0, 0, 0],
                kind: if name == SHAFT {
                    Kind::Shaft
                } else {
                    Kind::Cogwheel
                },
                axis,
            }
        }
        MOTOR => {
            let axis = match get("facing").as_str() {
                "east" | "west" => Axis::X,
                "up" | "down" => Axis::Y,
                _ => Axis::Z,
            };
            Node {
                pos: [0, 0, 0],
                kind: Kind::Motor,
                axis,
            }
        }
        _ => return None,
    };
    Some(Live {
        name: name.to_owned(),
        node,
        speed,
    })
}

fn read_live(host: &dyn ServerHost, level: LevelRef, pos: [i32; 3]) -> Option<Live> {
    let state = level.block_state(host, pos)?;
    let text = host.block_state_string(state)?;
    parse_state(&text).map(|mut live| {
        live.node.pos = pos;
        live
    })
}

const DIRS: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

/// Collects the kinetic network touching `seed` from the level in place. The
/// seed itself may already be gone (a cut shaft): its immediate neighbours are
/// still read, so both subnetworks it used to join get re-solved — the motor
/// side keeps its speed, the orphaned side drains to `stop`. Air beyond the
/// seed is never walked through.
fn collect_network(host: &dyn ServerHost, level: LevelRef, seed: [i32; 3]) -> Vec<Live> {
    let mut seen: HashMap<[i32; 3], Live> = HashMap::new();
    let mut visited: HashSet<[i32; 3]> = HashSet::new();
    let mut queue: VecDeque<[i32; 3]> = VecDeque::new();
    visited.insert(seed);
    queue.push_back(seed);
    if let Some(live) = read_live(host, level, seed) {
        seen.insert(seed, live);
    }
    while let Some(pos) = queue.pop_front() {
        if seen.len() >= MAX_NODES {
            break;
        }
        for dir in DIRS {
            let at = [pos[0] + dir[0], pos[1] + dir[1], pos[2] + dir[2]];
            if visited.contains(&at) {
                continue;
            }
            visited.insert(at);
            if let Some(live) = read_live(host, level, at) {
                seen.insert(at, live);
                queue.push_back(at);
            }
        }
    }
    let mut lives: Vec<Live> = seen.into_values().collect();
    lives.sort_by_key(|live| live.node.pos);
    lives
}

/// Solves a collected network and writes each block's speed class back,
/// returning the solved RPM per position.
fn solve_and_write(host: &mut dyn ServerHost, lives: &[Live]) -> HashMap<[i32; 3], i64> {
    let nodes: Vec<Node> = lives.iter().map(|live| live.node).collect();
    let speeds = runtime::solve(&nodes);
    let mut by_pos = HashMap::new();
    for (live, rpm) in lives.iter().zip(speeds.iter()) {
        let class = runtime::speed_class(*rpm);
        if live.speed != class {
            host.set_block_property(live.node.pos, "speed", class);
        }
        by_pos.insert(live.node.pos, *rpm);
    }
    by_pos
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, _r: &mut dyn Registrar, _context: &RegistrationContext) {}

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::new(
            "crb speed <x:integer> <y:integer> <z:integer>",
        ));
    }

    /// A committed block change: seed a re-solve at the next pass from this
    /// position. Other blocks' changes are ignored.
    fn block_changed(&self, level: &dyn LevelHost, event: &mut BlockChangedEvent) {
        let new_name = level.state_block(event.new).unwrap_or_default();
        let old_name = level.state_block(event.old).unwrap_or_default();
        let ours = [SHAFT, COGWHEEL, MOTOR];
        if !ours.contains(&new_name) && !ours.contains(&old_name) {
            return;
        }
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let dimension = event.dimension.key();
        self.core().dirty.insert((dimension, pos));
    }

    /// Start of a running server tick: a new world epoch drops every tracked
    /// motor from the closed world.
    fn server_tick(&self, _host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        let ServerTickPhase::ServerTickStart {
            world_running: true,
        } = event.phase
        else {
            return;
        };
        let epoch = event.context.epoch;
        let mut core = self.core();
        if core.epoch != Some(epoch) {
            core.epoch = Some(epoch);
            core.dirty.clear();
        }
    }

    /// After this level's tick pass, with the level in place: re-solve every
    /// tracked motor network in it and write the speed classes.
    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        let HostSide::Server(host) = host else {
            return;
        };
        let Some(dimension_id) = event.level.dimension().id(&*host) else {
            return;
        };
        let Ok(dimension) = LevelKey::parse(&dimension_id) else {
            return;
        };
        let seeds: Vec<[i32; 3]> = {
            let mut core = self.core();
            let taken: Vec<[i32; 3]> = core
                .dirty
                .iter()
                .filter(|(dim, _)| dim == &dimension)
                .map(|(_, pos)| *pos)
                .collect();
            for pos in &taken {
                core.dirty.remove(&(dimension, *pos));
            }
            taken
        };
        if seeds.is_empty() {
            return;
        }
        for seed in seeds {
            // Our own speed writes re-enter block_changed and seed one settle
            // pass, which then writes nothing (every class already matches)
            // and the loop ends. A seed whose block is gone solves nothing.
            let lives = collect_network(&*host, event.level, seed);
            if !lives.is_empty() {
                solve_and_write(&mut *host, &lives);
            }
        }
    }

    /// `/crb speed <x> <y> <z>`: the exact solved readout for one position in
    /// the acting player's level. An unknown or non-kinetic block is refused
    /// by name, never answered with a guessed speed.
    fn player_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerCommandEvent<'_>,
    ) -> Flow {
        let words: Vec<&str> = event.command.split_whitespace().collect();
        let ["crb", "speed", x, y, z] = words.as_slice() else {
            return Flow::Continue;
        };
        let (Ok(x), Ok(y), Ok(z)) = (x.parse::<i32>(), y.parse::<i32>(), z.parse::<i32>()) else {
            event.replies.push(Text::literal("crb speed needs x y z"));
            return Flow::Cancel;
        };
        let pos = [x, y, z];
        let Some(player) = host.player(event.player) else {
            return Flow::Cancel;
        };
        let Some(level) = player.level(&*host) else {
            return Flow::Cancel;
        };
        let Some(live) = read_live(&*host, level, pos) else {
            event.replies.push(Text::literal(format!(
                "crb_speed refused: no kinetic block at {x} {y} {z}"
            )));
            return Flow::Cancel;
        };
        let lives = collect_network(&*host, level, pos);
        let nodes: Vec<Node> = lives.iter().map(|l| l.node).collect();
        let speeds = runtime::solve(&nodes);
        let rpm = lives
            .iter()
            .zip(speeds.iter())
            .find(|(l, _)| l.node.pos == pos)
            .map(|(_, s)| *s)
            .unwrap_or(0);
        event.replies.push(Text::literal(format!(
            "crb_speed {} at {x} {y} {z} rpm={rpm} class={}",
            live.name,
            runtime::speed_class(rpm)
        )));
        Flow::Cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shaft_state_parses_axis_and_speed() {
        let live = parse_state("create_reborn:shaft[axis=x,speed=fwd]").expect("kinetic");
        assert_eq!(live.name, SHAFT);
        assert_eq!(live.node.kind, Kind::Shaft);
        assert_eq!(live.node.axis, Axis::X);
        assert_eq!(live.speed, "fwd");
    }

    #[test]
    fn a_motor_state_derives_axis_from_facing() {
        let live =
            parse_state("create_reborn:creative_motor[facing=west,speed=stop,triggered=false]")
                .expect("kinetic");
        assert_eq!(live.node.kind, Kind::Motor);
        assert_eq!(live.node.axis, Axis::X);
    }

    #[test]
    fn a_vanilla_state_is_not_kinetic() {
        assert!(parse_state("minecraft:stone").is_none());
        assert!(parse_state("minecraft:oak_log[axis=y]").is_none());
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("create_reborn", Box::new(Mod::default()))
}

