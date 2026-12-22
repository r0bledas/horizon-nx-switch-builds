//! The mod's particle types and what moves them. `ModParticle::velocity` arrives as the
//! spawn call passed it, `[seed, floor height, 0]`: the only way to hand a provider anything
//! about the world.
use crate::motion::{
    Body, Falling, Rng, TURNS, fade, fall_tick, frame_by_age, soul_tick, soul_velocity,
};
use mod_api::{ModParticle, ParticleProvider, ParticleProviders};
use std::sync::Arc;

pub const FALLING: [(&str, Falling); 6] = [
    ("visuality:bone", Falling::Solid),
    ("visuality:wither_bone", Falling::Solid),
    ("visuality:emerald", Falling::Solid),
    ("visuality:feather", Falling::Feather),
    ("visuality:cold_feather", Falling::Feather),
    ("visuality:warm_feather", Falling::Feather),
];
pub const SOUL: &str = "visuality:soul";
pub const CHARGE: &str = "visuality:charge";
const SOUL_FRAMES: u32 = 11;
const CHARGE_FRAMES: u32 = 7;

/// `state`: floor height, seed, whether it rests.
struct FallingProvider(Falling);

impl ParticleProvider for FallingProvider {
    fn tick(&self, particle: &mut ModParticle) {
        if particle.age == 1 {
            particle.state = [particle.velocity[1], particle.velocity[0], 0.0, 0.0];
            particle.velocity = [0.0, -0.25, 0.0];
            let mut rng = Rng::new(particle.state[1] as u64);
            particle.lifetime = (8.0 / (rng.float() * 0.8 + 0.2)) as i32 + 12;
            particle.size = self.0.size(&mut rng);
            particle.frame = rng.int(TURNS) as u32;
        }
        particle.rgba[3] = fade(particle.age - 1, particle.lifetime);
        let seed = (particle.state[1] as u64).wrapping_add(particle.age as u64);
        let body = fall_tick(
            Body {
                position: particle.position,
                velocity: particle.velocity,
                grounded: particle.state[2] != 0.0,
            },
            self.0,
            particle.age,
            particle.state[0],
            &mut Rng::new(seed),
        );
        particle.position = body.position;
        particle.velocity = body.velocity;
        particle.state[2] = f64::from(u8::from(body.grounded));
    }
}

struct SoulProvider;

impl ParticleProvider for SoulProvider {
    fn tick(&self, particle: &mut ModParticle) {
        if particle.age == 1 {
            let mut rng = Rng::new(particle.velocity[0] as u64);
            particle.velocity = soul_velocity(&mut rng);
            particle.lifetime = 16 + rng.int(5);
            let scale = 3.0 + rng.float() as f32;
            particle.size = rng.quad_size(scale);
        }
        let body = soul_tick(Body {
            position: particle.position,
            velocity: particle.velocity,
            grounded: false,
        });
        particle.position = body.position;
        particle.velocity = body.velocity;
        particle.frame = frame_by_age(particle.age, particle.lifetime, SOUL_FRAMES);
    }
}

struct ChargeProvider;

impl ParticleProvider for ChargeProvider {
    fn tick(&self, particle: &mut ModParticle) {
        if particle.age == 1 {
            let mut rng = Rng::new(particle.velocity[0] as u64);
            particle.velocity = [0.0; 3];
            particle.lifetime = 8 + rng.int(4);
            particle.size = rng.quad_size(1.25);
        }
        particle.frame = frame_by_age(particle.age, particle.lifetime, CHARGE_FRAMES);
    }
}

pub fn register(providers: &mut dyn ParticleProviders) {
    for (name, kind) in FALLING {
        providers.register(name.into(), Arc::new(FallingProvider(kind)));
    }
    providers.register(SOUL.into(), Arc::new(SoulProvider));
    providers.register(CHARGE.into(), Arc::new(ChargeProvider));
}
