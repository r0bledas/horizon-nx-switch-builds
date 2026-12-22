//! The parts that need no game: a small random generator, the particles' motion, the rain
//! circle and the original's counting rules.

/// SplitMix64. The effects are cosmetic, so they follow no vanilla random stream.
#[derive(Debug)]
pub struct Rng(u64);

impl Default for Rng {
    fn default() -> Self {
        Self(0x5649_5355_414c_4954)
    }
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// In `0..bound`; 0 when `bound` is 0 or less.
    pub fn int(&mut self, bound: i32) -> i32 {
        if bound <= 0 {
            return 0;
        }
        (self.next_u64() % bound as u64) as i32
    }

    /// In `0.0..1.0`.
    pub fn float(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// `SingleQuadParticle`'s starting `quadSize`, times the particle's own scale.
    pub fn quad_size(&mut self, scale: f32) -> f32 {
        0.1 * (self.float() as f32 * 0.5 + 0.5) * 2.0 * scale
    }
}

/// The turns of a falling sprite, standing in for the original's random roll.
pub const TURNS: i32 = 8;
/// The falling sprites sit on a canvas this much wider than the original art.
const CANVAS: f32 = 1.5;
/// How high above the floor a resting particle's centre sits.
const REST: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Falling {
    /// `SolidFallingParticle`: bones and emeralds.
    Solid,
    /// `FeatherParticle`: a lighter pull after the kick.
    Feather,
}

impl Falling {
    pub fn size(self, rng: &mut Rng) -> f32 {
        let scale = match self {
            Self::Solid => 1.1,
            Self::Feather => 0.7,
        } + rng.int(6) as f32 / 10.0;
        rng.quad_size(scale) * CANVAS
    }

    fn pull(self, age: i32) -> f64 {
        match self {
            Self::Solid => 0.05 + f64::from(age) / 200.0,
            Self::Feather => 0.05,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub grounded: bool,
}

fn advance(body: &mut Body, friction: f64) {
    for axis in 0..3 {
        body.position[axis] += body.velocity[axis];
        body.velocity[axis] *= friction;
    }
}

/// One tick of a falling particle: move, then on the first tick kick it up and sideways and
/// until tick 10 pull it back down. A provider has no level to collide with, so the floor is
/// a height found when the particle spawned.
pub fn fall_tick(body: Body, kind: Falling, age: i32, floor: f64, rng: &mut Rng) -> Body {
    if body.grounded {
        return body;
    }
    let mut next = body;
    advance(&mut next, 0.96);
    if age == 1 {
        next.velocity[0] += (rng.float() * 2.0 - 1.0) * 0.2;
        next.velocity[1] = 0.3 + f64::from(rng.int(11)) / 100.0;
        next.velocity[2] += (rng.float() * 2.0 - 1.0) * 0.2;
    } else if age <= 10 {
        next.velocity[1] -= kind.pull(age);
    }
    if next.velocity[1] < 0.0 && next.position[1] <= floor + REST {
        next.position[1] = floor + REST;
        next.velocity = [0.0; 3];
        next.grounded = true;
    }
    next
}

/// `SoulParticle`'s starting velocity.
pub fn soul_velocity(rng: &mut Rng) -> [f64; 3] {
    let x = (rng.float() * 2.0 - 1.0) / 10.0;
    let y = 0.1 + rng.float() / 10.0;
    let z = (rng.float() * 2.0 - 1.0) / 10.0;
    [x, y, z]
}

pub fn soul_tick(mut body: Body) -> Body {
    advance(&mut body, 0.98);
    body
}

/// `setSpriteFromAge`.
pub fn frame_by_age(age: i32, lifetime: i32, frames: u32) -> u32 {
    let last = frames.saturating_sub(1);
    let at = i64::from(age.max(0)) * i64::from(last) / i64::from(lifetime.max(1));
    u32::try_from(at).unwrap_or(last).min(last)
}

/// The original's fade: opaque for the first half of the lifetime, then linear.
pub fn fade(age: i32, lifetime: i32) -> f32 {
    let half = lifetime / 2;
    if age <= half || lifetime <= 0 {
        return 1.0;
    }
    (1.0 - (age - half) as f32 / lifetime as f32).clamp(0.0, 1.0)
}

/// How many particles a hit throws: half the weapon's attack damage modifier, else 0 to 2,
/// and one more for the original's inclusive loop, which stops at 11.
pub fn hit_count(weapon_damage: Option<f64>, rng: &mut Rng) -> i32 {
    let count = match weapon_damage {
        Some(amount) => (amount as f32 * 0.5) as i32,
        None => rng.int(3),
    };
    (count.min(10) + 1).max(0)
}

/// Where up a victim of `height` blocks one hit particle starts, above its feet.
pub fn hit_height(height: f64, rng: &mut Rng) -> f64 {
    let height = if height < 1.0 { 1.0 } else { height + 0.5 };
    0.2 + f64::from(rng.int((height * 10.0) as i32)) / 10.0
}

/// How bright a water circle is at stored block and sky light 0 to 15, with the sky dimmed by
/// `sky_darken`: the circles are drawn unlit, so this stands in for the world's lightmap. An
/// approximation of it: each layer goes through vanilla's brightness curve, the darkening
/// scales the sky's share after the curve, and a floor keeps night readable.
pub fn light_factor(block: i32, sky: i32, sky_darken: i32) -> f32 {
    let curve = |light: i32| {
        let level = light.clamp(0, 15) as f32 / 15.0;
        level / (4.0 - 3.0 * level)
    };
    let sky_share = 1.0 - sky_darken.clamp(0, 15) as f32 / 15.0;
    0.2 + 0.8 * curve(block).max(curve(sky) * sky_share)
}

/// `0xRRGGBB` with each channel times `factor`.
pub fn shade(color: u32, factor: f32) -> u32 {
    let channel = |shift: u32| {
        let value = ((color >> shift) & 0xFF) as f32 * factor.clamp(0.0, 1.0);
        (value.round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

pub const RING_FRAMES: usize = 5;

/// A rain circle lying on the water.
#[derive(Clone, Copy, Debug)]
pub struct Ring {
    pub center: [f64; 3],
    pub half: f64,
    pub age: i32,
    pub lifetime: i32,
    /// `0xRRGGBB`.
    pub color: u32,
}

impl Ring {
    pub fn frame(&self) -> usize {
        frame_by_age(self.age, self.lifetime, RING_FRAMES as u32) as usize
    }

    /// Flat corners, counter-clockwise as seen from above.
    pub fn corners(&self) -> [[f64; 3]; 4] {
        let [x, y, z] = self.center;
        let h = self.half;
        [
            [x - h, y, z - h],
            [x - h, y, z + h],
            [x + h, y, z + h],
            [x + h, y, z - h],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falling_particles_rise_then_rest_on_the_floor() {
        for kind in [Falling::Solid, Falling::Feather] {
            let mut rng = Rng::new(7);
            let mut body = Body {
                position: [0.0, 65.0, 0.0],
                velocity: [0.0; 3],
                grounded: false,
            };
            let mut highest = body.position[1];
            for age in 1..=200 {
                body = fall_tick(body, kind, age, 64.0, &mut rng);
                highest = highest.max(body.position[1]);
            }
            assert!(highest > 65.5);
            assert!(body.grounded);
            assert_eq!(body.position[1], 64.0 + REST);
        }
    }

    #[test]
    fn a_ring_ends_on_its_last_frame_and_fades() {
        assert_eq!(frame_by_age(0, 6, 5), 0);
        assert_eq!(frame_by_age(6, 6, 5), 4);
        assert_eq!(fade(1, 6), 1.0);
        assert_eq!(fade(6, 6), 0.5);
    }

    #[test]
    fn a_circle_is_full_in_daylight_dim_at_night_and_lit_by_a_torch() {
        let day = shade(0x80_C0_FF, light_factor(0, 15, 0));
        assert_eq!(day, 0x80_C0_FF);
        // Rain by day dims the sky a little, night by 11.
        assert!(light_factor(0, 15, 3) > 0.8);
        assert!(light_factor(0, 15, 11) < 0.45);
        assert!(light_factor(14, 15, 11) > 0.75);
        assert_eq!(shade(0xFF_FF_FF, light_factor(0, 0, 0)), 0x33_33_33);
    }

    #[test]
    fn a_hit_counts_like_the_original() {
        let mut rng = Rng::new(1);
        // A diamond sword's modifier is 6: 3, plus the inclusive loop's one.
        assert_eq!(hit_count(Some(6.0), &mut rng), 4);
        assert_eq!(hit_count(Some(100.0), &mut rng), 11);
        for _ in 0..100 {
            assert!((1..=3).contains(&hit_count(None, &mut rng)));
            // A chicken is under a block tall: 0.2 to 1.1 above its feet.
            let at = hit_height(0.7, &mut rng);
            assert!((0.2..1.2).contains(&at));
        }
    }
}
