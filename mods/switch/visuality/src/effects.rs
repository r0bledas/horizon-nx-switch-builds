//! The effects, one function for each of the original's mixins and events.
use crate::bridge::{self, Worn};
use crate::config::Lists;
use crate::game_reads::{
    BlockKind, Here, block_kind, item_matches, state_string, without_properties,
};
use crate::motion::{RING_FRAMES, Ring, Rng, hit_count, hit_height, light_factor, shade};
use crate::particles::{CHARGE, SOUL};
use mod_api::LightLayer;
use mod_api::{
    BlockState, CameraType, ClientHost, EntityRef, EquipmentSlot, Hand, Heightmap, HostBlockStates,
    ItemStack, ParticleKey, ParticleOptions, RenderPipelineRef, Tag,
};
use std::collections::HashMap;

/// `ClientLevel.animateTick`: this many random blocks within each of the two ranges.
const SAMPLES: u32 = 667;
const RANGES: [i32; 2] = [16, 32];
/// Down, up, north, south, west, east: the neighbour offset of each face.
const FACES: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
const MAX_RINGS: usize = 512;
const DEFAULT_WATER: u32 = 0x3F76E4;
const HIT_COOLDOWN: u32 = 10;
/// How far below a hit entity the floor is looked for.
const FLOOR_SEARCH: i32 = 8;
/// `instanceof Zombie`: whose babies don't sparkle.
const ZOMBIES: [&str; 5] = [
    "minecraft:zombie",
    "minecraft:husk",
    "minecraft:drowned",
    "minecraft:zombie_villager",
    "minecraft:zombified_piglin",
];

#[derive(Clone, Copy)]
pub struct Settings {
    pub charge: bool,
    pub sparkle: bool,
    pub soul: bool,
    pub water_circles: bool,
    pub water_colored: bool,
    pub water_density: i32,
    pub water_radius: i32,
    pub hit_particles: bool,
    pub shiny_armor: bool,
    pub shiny_blocks: bool,
}

#[derive(Default)]
pub struct State {
    pub rng: Rng,
    pub lists: Option<Lists>,
    pub blocks: HashMap<BlockState, BlockKind>,
    pub items: HashMap<String, bool>,
    pub keys: HashMap<&'static str, ParticleKey>,
    pub rings: Vec<Ring>,
    pub pipelines: [Option<RenderPipelineRef>; RING_FRAMES],
    /// Ticks until each hit entity throws particles again.
    pub hit_cooldowns: HashMap<u32, u32>,
}

impl State {
    /// A seed the provider draws the rest of the particle's randomness from.
    fn seed(&mut self) -> f64 {
        f64::from(self.rng.int(i32::MAX))
    }

    fn spawn(&mut self, host: &mut dyn ClientHost, name: &str, at: [f64; 3], floor: f64) {
        let Some(&key) = self.keys.get(name) else {
            return;
        };
        let seed = self.seed();
        host.add_particle(&ParticleOptions::simple(key), at, [seed, floor, 0.0]);
    }

    /// `SparkleParticle`: full-bright, so it goes through the game-side controller.
    fn sparkle(&mut self, at: [f64; 3]) {
        let lifetime = 5 + self.rng.int(4);
        let size = self.rng.quad_size(1.1);
        bridge::queue_sparkle(at, lifetime, size);
    }

    /// The original's `Block.animateTick` and `AmethystClusterBlock.animateTick`, over our
    /// own samples of the blocks around the player.
    pub fn display_ticks(&mut self, host: &mut dyn ClientHost, here: &Here, on: Settings) {
        if !(on.shiny_blocks || on.soul || on.sparkle) {
            return;
        }
        let Some(lists) = self.lists.take() else {
            return;
        };
        let level = here.level;
        let center = here.position.map(|c| c.floor() as i32);
        for _ in 0..SAMPLES {
            for range in RANGES {
                let pos: [i32; 3] = std::array::from_fn(|axis| {
                    center[axis] + self.rng.int(range) - self.rng.int(range)
                });
                let Some(block) = level.block_state(&*host, pos) else {
                    continue;
                };
                let kind = block_kind(&*host, &lists, &mut self.blocks, level, pos, block);
                if !kind.any() {
                    continue;
                }
                let [x, y, z] = pos.map(f64::from);
                if kind.amethyst_cluster && on.sparkle && self.rng.float() > 0.5 {
                    let at = [
                        x + self.rng.float(),
                        y + self.rng.float(),
                        z + self.rng.float(),
                    ];
                    self.sparkle(at);
                }
                let neighbour = |face: [i32; 3]| [0, 1, 2].map(|a| pos[a] + face[a]);
                if kind.soul_base
                    && on.soul
                    && state_string(&*host, level, neighbour([0, 1, 0]))
                        .is_some_and(|s| s == "minecraft:air")
                    && self.rng.float() > 0.995
                {
                    let at = [x + self.rng.float(), y + 1.1, z + self.rng.float()];
                    self.spawn(host, SOUL, at, 0.0);
                }
                if kind.shiny && on.shiny_blocks {
                    for face in FACES {
                        let solid = level
                            .block_state(&*host, neighbour(face))
                            .and_then(|next| host.block_states().is_solid_render(next))
                            .unwrap_or(true);
                        if solid || self.rng.float() <= 0.8 {
                            continue;
                        }
                        let at = std::array::from_fn(|axis| {
                            let along = if face[axis] == 0 {
                                self.rng.float()
                            } else {
                                0.5 + 0.5625 * f64::from(face[axis])
                            };
                            f64::from(pos[axis]) + along
                        });
                        self.sparkle(at);
                    }
                }
            }
        }
        self.lists = Some(lists);
    }

    /// The original's `Entity.spawnSprintParticle` injection, for the calls the mixin heard.
    pub fn sprint_souls(&mut self, host: &mut dyn ClientHost, here: &Here, on: Settings) {
        for feet in bridge::with(|s| std::mem::take(&mut s.sprints)) {
            if !on.soul {
                continue;
            }
            // `getOnPosLegacy`: 0.2 below the feet.
            let below = [feet[0], feet[1] - 0.2, feet[2]].map(|c| c.floor() as i32);
            let Some(block) = here.level.block_state(&*host, below) else {
                continue;
            };
            let Some(lists) = self.lists.as_ref() else {
                continue;
            };
            let kind = block_kind(&*host, lists, &mut self.blocks, here.level, below, block);
            if kind.soul_base && self.rng.int(5) == 0 {
                self.spawn(host, SOUL, [feet[0], feet[1] + 0.1, feet[2]], 0.0);
            }
        }
    }

    /// The original's `Creeper.tick` injection.
    pub fn charged_creepers(&mut self, host: &mut dyn ClientHost, on: Settings) {
        if !on.charge {
            return;
        }
        let charged: Vec<u32> = bridge::with(|s| s.charged.iter().copied().collect());
        for id in charged {
            let Some(at) = host.entity(id).and_then(|e| e.position(&*host)) else {
                continue;
            };
            if self.rng.int(20) != 0 {
                continue;
            }
            let x = self.rng.float() * 2.0 - 1.0;
            let y = self.rng.float();
            let z = self.rng.float() * 2.0 - 1.0;
            self.spawn(host, CHARGE, [at[0] + x, at[1] + y + 1.0, at[2] + z], 0.0);
        }
    }

    /// The original's `LivingEntity.tick` injection: others as the mixin saw them, and this
    /// player through the API, outside first person.
    pub fn shiny_armor(&mut self, host: &mut dyn ClientHost, here: &Here, on: Settings) {
        if !on.shiny_armor {
            return;
        }
        let mut wearers = bridge::with(|s| s.worn.clone());
        if host.camera_type() != CameraType::FirstPerson
            && let Some(living) = host.living(here.player.entity())
        {
            let worn = [
                EquipmentSlot::Feet,
                EquipmentSlot::Legs,
                EquipmentSlot::Chest,
                EquipmentSlot::Head,
            ]
            .map(|slot| {
                let stack = living.equipment(&*host, slot)?;
                Some(stack.item().id(&*host).to_string())
            });
            wearers.push((here.player.entity().id(), worn, false));
        }
        for wearer in wearers {
            self.armor_sparkle(host, wearer);
        }
    }

    fn armor_sparkle(&mut self, host: &mut dyn ClientHost, (id, worn, baby): Worn) {
        let Some(lists) = self.lists.as_ref() else {
            return;
        };
        let shiny = worn.map(|item| {
            item.is_some_and(|item| {
                item_matches(&*host, &lists.shiny_armor, &mut self.items, &item)
            })
        });
        if !shiny.contains(&true) {
            return;
        }
        let Some(entity) = host.entity(id) else {
            return;
        };
        if baby {
            let kind = entity
                .kind(&*host)
                .map(|k| k.id(&*host))
                .unwrap_or_default();
            if ZOMBIES.contains(&kind.as_str()) {
                return;
            }
        }
        let head = if entity.is_shift_key_down(&*host) == Some(true) {
            1.65
        } else {
            1.85
        };
        let heights: Vec<f64> = shiny
            .iter()
            .zip([0.25, 0.65, 1.1, head])
            .filter_map(|(shiny, height)| shiny.then_some(height))
            .collect();
        let height = heights[self.rng.int(heights.len() as i32) as usize];
        if self.rng.int(20 - heights.len() as i32 * 2) != 0 {
            return;
        }
        let Some(at) = entity.position(&*host) else {
            return;
        };
        let x = self.rng.float() - 0.5;
        let y = (self.rng.float() * 2.0 - 1.0) / 5.0;
        let z = self.rng.float() - 0.5;
        self.sparkle([at[0] + x, at[1] + y + height, at[2] + z]);
    }

    /// The original's `LivingEntity.hurtClient` override. Vanilla calls it from the local
    /// player's own attack, which the client runs too.
    pub fn hit(&mut self, host: &mut dyn ClientHost, here: &Here, victim: EntityRef) {
        let id = victim.id();
        if self.hit_cooldowns.contains_key(&id) {
            return;
        }
        let Some(kind) = victim.kind(&*host).map(|k| k.id(&*host)) else {
            return;
        };
        let wanted: Vec<String> = match self.lists.as_ref() {
            Some(lists) => lists
                .hit_particles
                .iter()
                .filter(|(entity, _)| *entity == kind)
                .map(|(_, particle)| particle.clone())
                .collect(),
            None => return,
        };
        if wanted.is_empty() {
            return;
        }
        let (Some(at), Some([min, max])) = (victim.position(&*host), victim.bounding_box(&*host))
        else {
            return;
        };
        let weapon = host
            .living(here.player.entity())
            .and_then(|living| living.hand_item(&*host, Hand::Main))
            .and_then(|stack| attack_damage(&*host, &stack));
        let floor = floor_below(host, here, [at[0], min[1], at[2]]);
        self.hit_cooldowns.insert(id, HIT_COOLDOWN);
        for mut particle in wanted {
            if particle == "visuality:feather" && kind == "minecraft:chicken" {
                particle = match bridge::with(|s| s.chickens.get(&id).cloned()).as_deref() {
                    Some("minecraft:cold") => "visuality:cold_feather".to_owned(),
                    Some("minecraft:warm") => "visuality:warm_feather".to_owned(),
                    _ => particle,
                };
            }
            for _ in 0..hit_count(weapon, &mut self.rng) {
                let y = at[1] + hit_height(max[1] - min[1], &mut self.rng);
                self.spawn(host, &particle, [at[0], y, at[2]], floor);
            }
        }
    }

    /// The original's `CirclesOnWaterEvent`.
    pub fn rain(&mut self, host: &dyn ClientHost, here: &Here, on: Settings) {
        if !on.water_circles
            || on.water_density <= 0
            || on.water_radius <= 0
            || bridge::minimal()
            || here.dimension != "minecraft:overworld"
        {
            return;
        }
        let level = here.level;
        if !level.weather(host).is_some_and(|(rain, _)| rain > 0.2) {
            return;
        }
        let underwater = here.player.entity().eye_fluid(host).flatten();
        if underwater.is_some_and(|fluid| fluid.ends_with("water")) {
            return;
        }
        let block = here.position.map(|c| c.floor() as i32);
        // `Biome.getPrecipitationAt` is rain, and the biome is warm enough for it.
        let rains = level
            .client_biome(host, block)
            .and_then(|biome| level.biome_properties(host, &biome))
            .is_some_and(|p| p.has_precipitation && p.temperature >= 0.15);
        if !rains {
            return;
        }
        let attempts = self.rng.int(on.water_density) + on.water_density / 2 + 1;
        let columns: Vec<(i32, i32)> = (0..attempts)
            .map(|_| {
                let dx = self.rng.int(on.water_radius) - on.water_radius / 2;
                let dz = self.rng.int(on.water_radius) - on.water_radius / 2;
                (here.position[0] as i32 + dx, here.position[2] as i32 + dz)
            })
            .collect();
        let Ok(heights) = host.client_surface_heights(&columns, Heightmap::MotionBlocking) else {
            return;
        };
        for (&(x, z), height) in columns.iter().zip(heights) {
            let Some(y) = height else {
                continue;
            };
            if self.rings.len() >= MAX_RINGS {
                break;
            }
            // A full amount of water: a source, or falling water.
            let full = state_string(host, level, [x, y - 1, z]).is_some_and(|s| {
                without_properties(&s) == "minecraft:water"
                    && (s.ends_with("[level=0]") || s.ends_with("[level=8]"))
            });
            if !full || state_string(host, level, [x, y, z]).is_none_or(|s| s != "minecraft:air") {
                continue;
            }
            let center = [
                f64::from(x) + self.rng.float(),
                f64::from(y) + 0.05,
                f64::from(z) + self.rng.float(),
            ];
            let color = if on.water_colored {
                level
                    .client_biome(host, [x, y, z])
                    .and_then(|biome| level.biome_effects(host, &biome))
                    .map_or(DEFAULT_WATER, |effects| effects.water & 0xFF_FFFF)
            } else {
                0xFF_FFFF
            };
            let air = [x, y, z];
            let light = light_factor(
                level.brightness(host, LightLayer::Block, air).unwrap_or(0),
                level.brightness(host, LightLayer::Sky, air).unwrap_or(15),
                level.get_sky_darken(host).unwrap_or(0),
            );
            let lifetime = 5 + self.rng.int(3);
            let scale = 2.0 + self.rng.int(11) as f32 / 10.0;
            self.rings.push(Ring {
                center,
                half: f64::from(self.rng.quad_size(scale)),
                age: 0,
                lifetime,
                color: shade(color, light),
            });
        }
    }
}

/// The floor under `feet`, which a falling particle can't find itself.
fn floor_below(host: &dyn ClientHost, here: &Here, feet: [f64; 3]) -> f64 {
    let top = feet[1].floor() as i32;
    (0..=FLOOR_SEARCH)
        .find_map(|down| {
            let pos = [feet[0].floor() as i32, top - down, feet[2].floor() as i32];
            let height = here.level.block_floor_height(host, pos)?;
            height.is_finite().then(|| f64::from(pos[1]) + height)
        })
        .unwrap_or_else(|| f64::from(top - FLOOR_SEARCH))
}

const MODIFIERS: &str = "minecraft:attribute_modifiers";

/// The amount of the weapon's last attack damage modifier, from the stack's own component
/// or else its item's default one.
fn attack_damage(host: &dyn ClientHost, stack: &ItemStack) -> Option<f64> {
    let own = stack
        .components()
        .and_then(|c| c.as_nbt().get(&MODIFIERS.into()).cloned());
    let component = match own {
        Some(tag) => tag,
        None => host.item_default_component(stack.item(), MODIFIERS)?,
    };
    let list = match component {
        Tag::List(list) => list,
        Tag::Compound(mut c) => match c.remove(&"modifiers".into()) {
            Some(Tag::List(list)) => list,
            _ => return None,
        },
        _ => return None,
    };
    list.iter()
        .filter_map(|modifier| {
            let Tag::Compound(modifier) = modifier else {
                return None;
            };
            let Some(Tag::String(attribute)) = modifier.get(&"type".into()) else {
                return None;
            };
            if *attribute != "minecraft:attack_damage".into() {
                return None;
            }
            match modifier.get(&"amount".into()) {
                Some(Tag::Double(bits)) => Some(f64::from_bits(*bits)),
                _ => None,
            }
        })
        .last()
}
