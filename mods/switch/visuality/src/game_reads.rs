//! Small reads of the client's world that several effects share.
use crate::config::{Entry, Lists};
use mod_api::{BlockState, ClientHost, Identifier, LevelRef, PlayerRef};
use std::collections::HashMap;

/// The local player and the level it is in.
#[derive(Clone)]
pub struct Here {
    pub player: PlayerRef,
    pub dimension: String,
    pub level: LevelRef,
    pub position: [f64; 3],
}

pub fn here(host: &dyn ClientHost) -> Option<Here> {
    let player = host.local_player()?;
    let dimension = player.dimension(host)?.to_string();
    let level = host.level(&dimension)?;
    let position = player.entity().position(host)?;
    Some(Here {
        player,
        dimension,
        level,
        position,
    })
}

/// A block state's id with its properties, `minecraft:water[level=0]`.
pub fn state_string(host: &dyn ClientHost, level: LevelRef, pos: [i32; 3]) -> Option<String> {
    host.block_state_string(level.block_state(host, pos)?)
}

pub fn without_properties(state: &str) -> &str {
    state.split_once('[').map_or(state, |(block, _)| block)
}

/// What a block does on a display tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct BlockKind {
    pub shiny: bool,
    pub soul_base: bool,
    pub amethyst_cluster: bool,
}

impl BlockKind {
    pub fn any(self) -> bool {
        self.shiny || self.soul_base || self.amethyst_cluster
    }
}

const SOUL_TAG: &str = "minecraft:wither_summon_base_blocks";

pub fn block_kind(
    host: &dyn ClientHost,
    lists: &Lists,
    cache: &mut HashMap<BlockState, BlockKind>,
    level: LevelRef,
    pos: [i32; 3],
    state: BlockState,
) -> BlockKind {
    if let Some(kind) = cache.get(&state) {
        return *kind;
    }
    let name = host.block_state_string(state).unwrap_or_default();
    let name = without_properties(&name);
    let key = level.block(host, pos);
    // None until the server's tags arrive: such a read isn't kept.
    let mut known = true;
    let mut tagged = |tag: &str| {
        let answer = key.and_then(|key| host.block_in_tag(key, tag));
        known &= answer.is_some();
        answer == Some(true)
    };
    let kind = BlockKind {
        shiny: lists.shiny_blocks.iter().any(|entry| match entry {
            Entry::Id(id) => id == name,
            Entry::Tag(tag) => tagged(tag),
        }),
        soul_base: tagged(SOUL_TAG),
        // The one cluster taller than 5 pixels; the three buds are not.
        amethyst_cluster: name == "minecraft:amethyst_cluster",
    };
    if known {
        cache.insert(state, kind);
    }
    kind
}

pub fn item_matches(
    host: &dyn ClientHost,
    entries: &[Entry],
    cache: &mut HashMap<String, bool>,
    item: &str,
) -> bool {
    if let Some(answer) = cache.get(item) {
        return *answer;
    }
    let key = |id: &str| Identifier::parse(id).ok().and_then(|id| host.item_key(&id));
    let mut known = true;
    let answer = entries.iter().any(|entry| match entry {
        Entry::Id(id) => id == item,
        Entry::Tag(tag) => {
            let member = Identifier::parse(tag).ok().and_then(|tag| {
                let tags = host.tags();
                tags.is_in_tag(key(item)?, tags.key(&tag)?)
            });
            known &= member.is_some();
            member == Some(true)
        }
    });
    if known {
        cache.insert(item.to_owned(), answer);
    }
    answer
}
