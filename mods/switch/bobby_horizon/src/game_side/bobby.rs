// Bobby's game-side code: a `[[native.module]]` (see horizon-mod.toml) mirrored into
// `horizon_client::game::remote_chunks` as `fnr_bobby`. It is compiled inside the game crate
// by `horizon-launcher native-build`, never by the mod's own `cargo check`, and only the
// mixin helpers in src/mixins/ call it. It talks to the mod's hooks through
// `bobby_horizon::bridge`; it cannot use `mod_api`.
//
// Paths and fields used here were read from Horizon f1bb66f's source:
// - Game: crates/horizon-client/src/game.rs (`remote`, `world`, `streaming`, `pack`, `res`)
// - Remote: game/network/remote/mod.rs (`session.address`, `level`, `hashed_seed`,
//   `dimension`, `chunk_center`)
// - save::encode_with / save::decode_lit: crates/horizon-client/src/save.rs
// - World::install_chunk_block_entities, BlockEntities::{in_chunk,get}: crates/horizon-client-render/src/{world,block_entities}.rs
// - Streaming::insert_remote, Streaming::radius: crates/horizon-client-render/src/streaming.rs
// - the streaming radius cap: game/network/remote/apply_packet.rs (`SetChunkCacheRadius`)

use std::io::{Read, Write};

/// zlib level: chunk NBT shrinks well already at the fast level.
fn compress(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::with_capacity(bytes.len() / 4), flate2::Compression::fast());
    e.write_all(bytes)?;
    e.finish()
}

fn decompress(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len() * 4);
    flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut out)?;
    Ok(out)
}

/// Every frame, before the world updates: tells the hooks where the player is, then puts a
/// few cached columns into the level.
pub fn on_update(game: &mut crate::game::Game<'_>) {
    let Some(remote) = game.remote.as_ref() else {
        bobby_horizon::bridge::clear_context();
        return;
    };
    bobby_horizon::bridge::update_context(
        &remote.session.address,
        &remote.level,
        remote.hashed_seed,
        remote.chunk_center,
    );
    let config = bobby_horizon::bridge::config();
    if !config.enabled {
        return;
    }
    // Mesh kept and injected columns: `SetChunkCacheRadius` caps the streaming radius at the
    // server's view distance + 1; raise it back to the player's render distance, capped by
    // Bobby's distance. Both places that set it only assign it, so this needs no reload.
    let wanted = game.settings.render_distance.min(config.distance);
    if game.streaming.radius < wanted {
        game.streaming.radius = wanted;
    }
    let dimension = format!("{}@{}", remote.level, remote.hashed_seed);
    let shape = &remote.dimension;
    let layout = horizon_client::chunk::ColumnLayout::of_level(shape.min_y, shape.height);
    let sky_light = shape.has_skylight;
    let center = remote.chunk_center;

    for blob in bobby_horizon::bridge::take_inject(bobby_horizon::bridge::INJECT_PER_FRAME) {
        if blob.dimension != dimension
            || bobby_horizon::bridge::chunk_distance(center, blob.chunk) > config.distance
            || game.world.chunks.contains_key(&(blob.chunk[0], blob.chunk[1]))
        {
            continue;
        }
        let nbt = match decompress(&blob.bytes) {
            Ok(nbt) => nbt,
            Err(e) => {
                log::warn!("bobby: cached column {:?} is not zlib: {e}", blob.chunk);
                continue;
            }
        };
        let tag = match horizon_core::nbt::read_named(&nbt, horizon_core::nbt::Limits::saved()) {
            Ok((tag, _)) => tag,
            Err(e) => {
                log::warn!("bobby: cached column {:?} is not NBT: {e:?}", blob.chunk);
                continue;
            }
        };
        let Some(mut chunk) =
            horizon_client::save::decode_lit(&tag, game.pack.assets.registry, game.res.biomes(), layout, sky_light)
        else {
            log::warn!("bobby: cached column {:?} did not decode", blob.chunk);
            continue;
        };
        if (chunk.x, chunk.z) != (blob.chunk[0], blob.chunk[1]) {
            continue;
        }
        // The decoded block entities (chests, signs, beds, banners...) go into the client's
        // store before the column, as a saved world's columns load theirs. When the server
        // sends the real column, its packet path unloads the column's block entities first.
        game.world.install_chunk_block_entities(&mut chunk);
        game.streaming.insert_remote(&mut game.world, chunk);
        bobby_horizon::bridge::mark_fake(&blob.dimension, blob.chunk);
    }
}

/// At the start of `forget_remote_columns_body`, the one place every column leaves by.
/// While the level stays (`keep_terrain`), columns within Bobby's distance are kept instead
/// of freed. Every real column that does leave is captured for the cache first.
pub fn on_forget(
    game: &mut crate::game::Game<'_>,
    gone: &mut horizon_client::fast_hash::FxHashSet<(i32, i32)>,
    keep_terrain: bool,
) {
    let config = bobby_horizon::bridge::config();
    let Some(remote) = game.remote.as_ref() else { return };
    if !config.enabled {
        return;
    }
    let dimension = format!("{}@{}", remote.level, remote.hashed_seed);
    if keep_terrain {
        let center = remote.chunk_center;
        gone.retain(|&(x, z)| bobby_horizon::bridge::chunk_distance(center, [x, z]) > config.distance);
    }

    let d = &remote.dimension;
    let shape = horizon_client::chunk::LevelShape {
        sky_light: d.has_skylight,
        has_ceiling: d.has_ceiling,
        min_y: d.min_y,
        height: d.height,
        logical_height: d.logical_height,
    };
    let registry = game.pack.assets.registry;
    let biomes = game.res.biomes();
    for &(x, z) in gone.iter() {
        if bobby_horizon::bridge::is_fake(&dimension, [x, z]) {
            continue;
        }
        let Some(chunk) = game.world.chunks.get(&(x, z)) else { continue };
        // A remote column keeps its block entities in the client's store, not in the column:
        // copy them in so the save codec writes them (as `chunks_with_block_entities` does).
        let store = &game.world.block_entities;
        let entities: Vec<_> = store
            .in_chunk((x, z))
            .filter_map(|p| store.get(p).map(|e| (*p, e.clone())))
            .collect();
        let with_entities;
        let chunk: &horizon_client::chunk::Chunk = if entities.is_empty() {
            chunk
        } else {
            let mut c = (**chunk).clone();
            c.block_entities = entities;
            with_entities = c;
            &with_entities
        };
        let tag = horizon_client::save::encode_with(chunk, registry, biomes, None, shape);
        let bytes = horizon_core::nbt::write_named(&tag, horizon_core::nbt::Limits::saved())
            .map_err(|e| format!("{e:?}"))
            .and_then(|nbt| compress(&nbt).map_err(|e| e.to_string()));
        match bytes {
            Ok(bytes) => bobby_horizon::bridge::push_saved(bobby_horizon::bridge::Blob {
                server: remote.session.address.clone(),
                dimension: dimension.clone(),
                chunk: [x, z],
                bytes,
            }),
            Err(e) => log::warn!("bobby: cannot capture column {x},{z}: {e}"),
        }
    }
    if !keep_terrain {
        bobby_horizon::bridge::forget_fakes(&dimension);
    }
}
