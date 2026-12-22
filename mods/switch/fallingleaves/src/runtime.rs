//! Pure rules for Falling Leaves slice 1: which leaf blocks shed particles,
//! at what chance, in what burst counts, and where a particle starts.
//!
//! Numbers are upstream 1.17.1 defaults (`ConfigDefaults`, `FallingLeavesConfig`,
//! `LeafUtil`): base leaf spawn chance 0.01 per ambient pick at spawn rate 20,
//! conifer base rate 0, jungle/palm/shrub factor 0, decay burst binomial over
//! 9 trials, hit/break burst binomial over 3 trials, particle lifetime 200
//! ticks, spawn point just below an occluding block.

/// Upstream `DEFAULT_SPAWN_CHANCE`: the per-pick chance at a spawn rate of 20.
pub const DEFAULT_SPAWN_CHANCE: f32 = 0.01;
/// Upstream default `leafLifespan` in ticks.
pub const LEAF_LIFESPAN: i32 = 200;
/// Upstream default `maxDecayLeaves`: decay-burst binomial trial count.
pub const MAX_DECAY_LEAVES: u32 = 9;
/// Upstream hit burst: binomial over 3 trials (0..=3 leaves).
pub const BREAK_TRIALS: u32 = 3;
/// Upstream default `leafSize` setting (5) divided by 50 in `getLeafSize()`.
pub const LEAF_SIZE: f32 = 0.1;

/// Which custom particle a leaf block sheds, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeafKind {
    /// `fallingleaves:falling_leaf`.
    Regular,
    /// `fallingleaves:falling_leaf_conifer`.
    Conifer,
    /// No particles: not a leaf in this slice, or a zero-factor leaf
    /// (jungle/palm/shrubs upstream).
    None,
}

/// Classify a vanilla leaf block id the way upstream's defaults do.
///
/// Spruce is the one vanilla conifer in upstream's conifer list (its conifer
/// spawn rate defaults to 0, so it sheds nothing until configured). Jungle
/// leaves carry upstream's zero spawn-rate factor. Player-placed
/// (`persistent`) is a state gate, not part of the id, so it lives in
/// [`should_spawn`]. Unknown ids are `None` in this slice: the client fast
/// path cannot enumerate modded leaf blocks (upstream reads its settings
/// table); the server decay/break paths use the `minecraft:leaves` tag.
#[must_use]
pub fn leaf_kind(block_id: &str) -> LeafKind {
    match block_id {
        "minecraft:spruce_leaves" => LeafKind::Conifer,
        "minecraft:oak_leaves"
        | "minecraft:birch_leaves"
        | "minecraft:acacia_leaves"
        | "minecraft:dark_oak_leaves"
        | "minecraft:mangrove_leaves"
        | "minecraft:cherry_leaves"
        | "minecraft:pale_oak_leaves"
        | "minecraft:azalea_leaves"
        | "minecraft:flowering_azalea_leaves" => LeafKind::Regular,
        _ => LeafKind::None,
    }
}

/// The per-pick ambient spawn chance for a leaf kind, before the persistent
/// gate: upstream defaults (regular rate 20/20 of 0.01; conifer rate 0).
#[must_use]
pub fn spawn_chance(kind: LeafKind) -> f32 {
    match kind {
        LeafKind::Regular => DEFAULT_SPAWN_CHANCE,
        LeafKind::Conifer | LeafKind::None => 0.0,
    }
}

/// The ambient rule: spawn one particle when the pick's roll falls below the
/// kind's chance, unless the leaf is player-placed (`persistent`), which
/// upstream never sheds from while `dropFromPlayerPlacedBlocks` is off (the
/// default).
#[must_use]
pub fn should_spawn(kind: LeafKind, persistent: bool, roll: f32) -> bool {
    if persistent {
        return false;
    }
    let chance = spawn_chance(kind);
    chance > 0.0 && roll < chance
}

/// Whether a leaf block is about to decay: vanilla `LeavesBlock.randomTick`
/// removes a leaf at distance 7 that is not persistent, and upstream hangs
/// its decay burst on that removal.
#[must_use]
pub fn decay_burst(distance: i32, persistent: bool) -> bool {
    distance >= 7 && !persistent
}

/// Count successes in `draws`, capped at `trials` draws: upstream's binomial
/// bursts roll one boolean per trial.
#[must_use]
pub fn binomial_count(trials: u32, draws: &[bool]) -> u32 {
    draws
        .iter()
        .take(trials as usize)
        .filter(|draw| **draw)
        .count() as u32
}

/// The spawn point inside (or just below) a leaf block: `roll_x`/`roll_z` are
/// the in-block fractions upstream draws (`random.nextDouble()`), and an
/// occluding block starts its particles 0.1 below the block's base so they do
/// not render black inside it.
#[must_use]
pub fn spawn_position(pos: [i32; 3], roll_x: f64, roll_z: f64, occluding: bool) -> [f64; 3] {
    let y = f64::from(pos[1]) - if occluding { 0.1 } else { 0.0 };
    [f64::from(pos[0]) + roll_x, y, f64::from(pos[2]) + roll_z]
}

/// A leaf state's parsed identity and the two properties the rules read,
/// from the canonical `id[distance=7,persistent=false,...]` text the host
/// serializes (`block_state_string`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeafState {
    /// The block id, e.g. `minecraft:oak_leaves`.
    pub name: String,
    /// The `distance` property (0 when the state carries none).
    pub distance: i32,
    /// The `persistent` property (false when absent).
    pub persistent: bool,
}

/// Parse a canonical block-state string into a [`LeafState`].
#[must_use]
pub fn parse_leaf_state(text: &str) -> LeafState {
    let (name, properties) = text.split_once('[').unwrap_or((text, ""));
    let properties = properties.strip_suffix(']').unwrap_or(properties);
    let mut state = LeafState {
        name: name.to_owned(),
        distance: 0,
        persistent: false,
    };
    for pair in properties.split(',') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        match key {
            "distance" => state.distance = value.parse().unwrap_or(0),
            "persistent" => state.persistent = value == "true",
            _ => {}
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regular_leaves_spawn_at_the_default_chance() {
        assert_eq!(leaf_kind("minecraft:oak_leaves"), LeafKind::Regular);
        assert_eq!(spawn_chance(LeafKind::Regular), 0.01);
        assert!(should_spawn(LeafKind::Regular, false, 0.0099));
        assert!(!should_spawn(LeafKind::Regular, false, 0.01));
        assert!(!should_spawn(LeafKind::Regular, false, 0.5));
    }

    #[test]
    fn persistent_leaves_never_spawn() {
        assert!(!should_spawn(LeafKind::Regular, true, 0.0));
        assert!(!should_spawn(LeafKind::Regular, true, 0.001));
    }

    #[test]
    fn spruce_is_a_conifer_with_zero_default_chance() {
        assert_eq!(leaf_kind("minecraft:spruce_leaves"), LeafKind::Conifer);
        assert_eq!(spawn_chance(LeafKind::Conifer), 0.0);
        assert!(!should_spawn(LeafKind::Conifer, false, 0.0));
    }

    #[test]
    fn jungle_and_non_leaves_never_spawn() {
        assert_eq!(leaf_kind("minecraft:jungle_leaves"), LeafKind::None);
        assert_eq!(leaf_kind("minecraft:stone"), LeafKind::None);
        assert_eq!(leaf_kind("minecraft:air"), LeafKind::None);
        assert!(!should_spawn(LeafKind::None, false, 0.0));
    }

    #[test]
    fn decay_burst_only_at_distance_seven_and_not_persistent() {
        assert!(decay_burst(7, false));
        assert!(!decay_burst(7, true));
        assert!(!decay_burst(6, false));
        assert!(!decay_burst(1, false));
    }

    #[test]
    fn binomial_counts_only_the_draws_given() {
        assert_eq!(binomial_count(3, &[true, false, true]), 2);
        assert_eq!(binomial_count(3, &[false, false, false]), 0);
        assert_eq!(binomial_count(9, &[true; 9]), 9);
        assert_eq!(binomial_count(3, &[true]), 1);
        assert_eq!(binomial_count(0, &[true, true]), 0);
    }

    #[test]
    fn spawn_position_starts_below_an_occluding_block() {
        let at = spawn_position([10, 64, -3], 0.25, 0.75, true);
        assert_eq!(at, [10.25, 63.9, -2.25]);
        let open = spawn_position([10, 64, -3], 0.25, 0.75, false);
        assert_eq!(open, [10.25, 64.0, -2.25]);
    }

    #[test]
    fn leaf_state_parses_name_distance_and_persistent() {
        let leaf =
            parse_leaf_state("minecraft:oak_leaves[distance=7,persistent=false,waterlogged=true]");
        assert_eq!(leaf.name, "minecraft:oak_leaves");
        assert_eq!(leaf.distance, 7);
        assert!(!leaf.persistent);

        let placed = parse_leaf_state(
            "minecraft:spruce_leaves[distance=1,persistent=true,waterlogged=false]",
        );
        assert_eq!(placed.distance, 1);
        assert!(placed.persistent);

        let bare = parse_leaf_state("minecraft:stone");
        assert_eq!(bare.name, "minecraft:stone");
        assert_eq!(bare.distance, 0);
        assert!(!bare.persistent);
    }

    #[test]
    fn upstream_defaults_are_the_documented_constants() {
        assert_eq!(LEAF_LIFESPAN, 200);
        assert_eq!(MAX_DECAY_LEAVES, 9);
        assert_eq!(BREAK_TRIALS, 3);
        assert!((LEAF_SIZE - 0.1).abs() < f32::EPSILON);
    }
}
