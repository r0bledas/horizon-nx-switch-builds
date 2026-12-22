//! Visuality for Horizon: a port of PinkGoosik's Visuality (MIT) to a native mod, with its
//! own code. This file wires the hooks; `effects` holds the original's rules.

pub mod bridge;
mod config;
mod effects;
mod game_reads;
mod motion;
mod particles;

pub use bridge::take_sparkles;

use effects::{Settings, State};
use mod_api::{
    ClientAttackTargetEvent, ClientHost, ClientLevelUnloadEvent, ClientResourcesReloadedEvent,
    ClientSetupEvent, ClientTickPostEvent, ConfigFileError, ConfigPath, Flow, Hooks, Identifier,
    PipelineBlend, PipelineQuad, PipelineTexture, RegisterParticleProvidersEvent,
    RegisterRenderPipelinesEvent, Registrar, RegistrationContext, RenderLevelStage,
    RenderLevelStageEvent, RenderPipeline, SettingSpec, WorldDepth,
};
use motion::{RING_FRAMES, fade};
use std::sync::{Mutex, MutexGuard, PoisonError};

const SWITCHES: [&str; 8] = [
    "charge",
    "sparkle",
    "soul",
    "water_circles",
    "water_colored",
    "hit_particles",
    "shiny_armor",
    "shiny_blocks",
];
/// `(key, minimum, maximum, default)`.
const NUMBERS: [(&str, f64, f64, f64); 2] = [
    ("water_density", 0.0, 64.0, 10.0),
    ("water_radius", 0.0, 64.0, 16.0),
];

#[derive(Default)]
struct Mod {
    state: Mutex<State>,
}

fn settings(host: &dyn ClientHost) -> Settings {
    let on = |key| host.setting_bool(key).unwrap_or(true);
    let number = |at: usize| {
        let (key, _, _, default) = NUMBERS[at];
        host.setting_f64(key).unwrap_or(default) as i32
    };
    Settings {
        charge: on("charge"),
        sparkle: on("sparkle"),
        soul: on("soul"),
        water_circles: on("water_circles"),
        water_colored: on("water_colored"),
        water_density: number(0),
        water_radius: number(1),
        hit_particles: on("hit_particles"),
        shiny_armor: on("shiny_armor"),
        shiny_blocks: on("shiny_blocks"),
    }
}

/// The lists file's text, writing the defaults the first time. A file that can't be read is
/// left alone and the defaults are used.
fn lists_text(host: &dyn ClientHost) -> String {
    let Ok(path) = ConfigPath::new(config::FILE) else {
        return config::DEFAULT_FILE.to_owned();
    };
    match host.data_files().read(&path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            if matches!(error, ConfigFileError::NotFound) {
                // Failing to write only means there is no file to edit.
                let _ = host
                    .data_files()
                    .write(&path, config::DEFAULT_FILE.as_bytes());
            }
            config::DEFAULT_FILE.to_owned()
        }
    }
}

fn ring_pipeline_id(frame: usize) -> Option<Identifier> {
    Identifier::parse(&format!("visuality:water_circle_{frame}")).ok()
}

impl Mod {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn resolve_pipelines(&self, host: &dyn ClientHost) {
        let mut state = self.lock();
        for (frame, slot) in state.pipelines.iter_mut().enumerate() {
            *slot = ring_pipeline_id(frame)
                .and_then(|id| host.render_assets().render_pipeline(&id).ok());
        }
    }

    /// Drop everything read from the lists, the tags or the level.
    fn forget(&self) {
        let mut state = self.lock();
        state.lists = None;
        state.blocks.clear();
        state.items.clear();
        state.rings.clear();
        state.hit_cooldowns.clear();
    }
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for key in SWITCHES {
            let label = format!("visuality.setting.{key}");
            let _ = r.register_setting(SettingSpec::toggle(key, label, true));
        }
        for (key, min, max, default) in NUMBERS {
            let label = format!("visuality.setting.{key}");
            let _ = r.register_setting(SettingSpec::range(key, label, min, max, 1.0, default));
        }
        let mut state = self.lock();
        let names = particles::FALLING
            .map(|(name, _)| name)
            .into_iter()
            .chain([particles::SOUL, particles::CHARGE]);
        for name in names {
            let key = r.particle_key(name);
            state.keys.insert(name, key);
        }
    }

    fn register_particle_providers(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterParticleProvidersEvent<'_>,
    ) {
        particles::register(event.providers);
    }

    fn register_render_pipelines(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterRenderPipelinesEvent<'_>,
    ) {
        let Ok(shader) = Identifier::parse("visuality:water_circle") else {
            return;
        };
        for frame in 0..RING_FRAMES {
            let sprite = Identifier::parse(&format!("visuality:block/water_circle_{frame}"));
            let (Some(id), Ok(sprite)) = (ring_pipeline_id(frame), sprite) else {
                continue;
            };
            // Optional: a missing sprite must not stop the game from starting.
            event.pipelines.push(
                RenderPipeline::new(
                    id,
                    shader.clone(),
                    PipelineBlend::Translucent,
                    WorldDepth::Tested,
                )
                .textured(PipelineTexture::Sprite(sprite))
                .optional(),
            );
        }
    }

    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        self.resolve_pipelines(&*host);
    }

    fn client_resources_reloaded(
        &self,
        host: &mut dyn ClientHost,
        _: &mut ClientResourcesReloadedEvent,
    ) {
        self.resolve_pipelines(&*host);
        self.forget();
    }

    fn client_level_unload(&self, _: &mut dyn ClientHost, _: &mut ClientLevelUnloadEvent<'_>) {
        self.forget();
        bridge::clear();
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        if host.is_paused() {
            return;
        }
        let Some(here) = game_reads::here(&*host) else {
            return;
        };
        let on = settings(&*host);
        let mut state = self.lock();
        if state.lists.is_none() {
            state.lists = Some(config::parse(&lists_text(&*host)));
            state.blocks.clear();
            state.items.clear();
        }
        for ring in &mut state.rings {
            ring.age += 1;
        }
        state.rings.retain(|ring| ring.age <= ring.lifetime);
        state.hit_cooldowns.retain(|_, ticks| {
            *ticks -= 1;
            *ticks > 0
        });
        state.display_ticks(host, &here, on);
        state.sprint_souls(host, &here, on);
        state.charged_creepers(host, on);
        state.shiny_armor(host, &here, on);
        state.rain(&*host, &here, on);
    }

    fn client_attack_target(
        &self,
        host: &mut dyn ClientHost,
        event: &mut ClientAttackTargetEvent<'_>,
    ) -> Flow {
        if settings(&*host).hit_particles
            && let Some(here) = game_reads::here(&*host)
        {
            let mut state = self.lock();
            for &target in event.targets.iter() {
                state.hit(host, &here, target);
            }
        }
        Flow::Continue
    }

    fn render_level_stage(&self, _: &dyn ClientHost, event: &mut RenderLevelStageEvent<'_>) {
        if event.stage != RenderLevelStage::AfterTranslucentBlocks {
            return;
        }
        let state = self.lock();
        let mut batches: [Vec<PipelineQuad>; RING_FRAMES] = Default::default();
        for ring in &state.rings {
            let alpha = (fade(ring.age, ring.lifetime) * 255.0) as u32;
            batches[ring.frame()].push(PipelineQuad::new(
                ring.corners(),
                [[0.0, 0.0], [0.0, 0.999], [0.999, 0.999], [0.999, 0.0]],
                (alpha << 24) | ring.color,
            ));
        }
        for (pipeline, quads) in state.pipelines.iter().zip(&batches) {
            if let Some(pipeline) = pipeline
                && !quads.is_empty()
            {
                // A full view refuses the batch; the circles are only decoration.
                let _ = event.draw.pipeline_quads(*pipeline, quads);
            }
        }
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("visuality", Box::new(Mod::default()))
}

