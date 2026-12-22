//! Sparkles are full-bright in the original, which a particle provider can't ask for, so
//! they are compiled particle controllers made on the game's side.
use horizon_client::particles::{Particle, ParticleController, ParticleLevel, ParticleUpdate};

const FRAMES: i32 = 6;

#[derive(Clone, Debug)]
struct Sparkle;

impl ParticleController for Sparkle {
    fn tick(&mut self, particle: &mut Particle, _: &ParticleLevel<'_>) -> ParticleUpdate {
        particle.advance_age();
        let frame = particle.age * (FRAMES - 1) / particle.lifetime.max(1);
        ParticleUpdate {
            frame: Some(frame.clamp(0, FRAMES - 1) as usize),
            spawned: Vec::new(),
        }
    }
}

pub fn spawn(game: &mut super::Game<'_>, at: [f64; 3], lifetime: i32, size: f32) {
    let Some(mut particle) = game
        .particles
        .controlled("visuality:sparkle", at, true, Sparkle)
    else {
        return;
    };
    particle.lifetime = lifetime;
    particle.size = size;
    particle.set_full_bright(true);
    game.particles.push(particle);
}
