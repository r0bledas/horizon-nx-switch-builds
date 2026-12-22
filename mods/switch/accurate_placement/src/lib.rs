//! Accurate Block Placement: the logic is in `runtime.rs` and the mixins; no Hooks are needed.
pub mod runtime;

use mod_api::{self, Hooks};

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {}


pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("accurate_placement", Box::new(Mod::default()))
}

