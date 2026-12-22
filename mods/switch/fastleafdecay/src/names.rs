//! Which blocks are leaves and which are logs, by their ids. Free of the game's API, so it has tests.

/// The part of an id after the namespace: `oak_leaves` for `minecraft:oak_leaves`.
fn path(id: &str) -> &str {
    id.rsplit_once(':').map_or(id, |(_, p)| p)
}

/// Whether the block id is a leaf block (`oak_leaves`, `azalea_leaves`, another mod's `*_leaves`).
pub fn is_leaves(id: &str) -> bool {
    path(id).ends_with("_leaves") || path(id) == "leaves"
}

/// Whether the block id is a trunk block that holds leaves up (a log, a wood block, a stem).
pub fn is_log(id: &str) -> bool {
    let p = path(id);
    p.ends_with("_log") || p.ends_with("_wood") || p.ends_with("_stem") || p.ends_with("_hyphae")
        || p == "mangrove_roots" || p == "muddy_mangrove_roots"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_are_found() {
        assert!(is_leaves("minecraft:oak_leaves"));
        assert!(is_leaves("minecraft:flowering_azalea_leaves"));
        assert!(is_leaves("othermod:cherry_leaves"));
        assert!(is_leaves("leaves"));
        assert!(!is_leaves("minecraft:oak_log"));
        assert!(!is_leaves("minecraft:leaves_of_grass_block"));
        assert!(!is_leaves(""));
    }

    #[test]
    fn logs_are_found() {
        assert!(is_log("minecraft:oak_log"));
        assert!(is_log("minecraft:stripped_birch_wood"));
        assert!(is_log("minecraft:crimson_stem"));
        assert!(is_log("minecraft:warped_hyphae"));
        assert!(is_log("minecraft:mangrove_roots"));
        assert!(!is_log("minecraft:oak_planks"));
        assert!(!is_log("minecraft:oak_leaves"));
        assert!(!is_log(""));
    }
}
