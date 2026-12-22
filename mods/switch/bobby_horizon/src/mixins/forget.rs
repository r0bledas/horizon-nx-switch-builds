fn forget(game: &mut Game<'_>, gone: &mut horizon_client::fast_hash::FxHashSet<(i32, i32)>, keep_terrain: bool) {
    crate::game::remote_chunks::fnr_bobby::on_forget(game, gone, keep_terrain)
}
