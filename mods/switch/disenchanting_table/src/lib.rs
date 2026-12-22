//! Dis-Enchanting Table for Horizon — slice 1, the table.
//!
//! One flat SDK package (mod API 0.2): the carried block, its item, models,
//! textures, lang, loot table, recipe, menu and tags are the `assets/` and
//! `data/` here, and the behaviour is the one `impl Hooks` below. The rules
//! themselves live in [`runtime`], byte-identical to the retired `.hnmod`
//! bundle's `runtime.rs`; [`table`] is the glue.
//!
//! What the retired bundle expressed as nine injected helpers is here three
//! shapes: the block entity and its screen are a **Part** (`table::TablePart`,
//! attached to the type declared for the block), the click and the slot rules
//! are two more Parts (`table::ClickPart` on the block, `table::MenuRulesPart`
//! on the menu), the three slots are a **declaration**, and the readout is the
//! typed `register_commands`/`run_mod_command` pair. Its embedded-content helper
//! has no successor: one `.hmod` carries the content and the code, which is
//! what that helper existed to work around.
use std::sync::Arc;

use mod_api::{
    self, Command, CommandSource, ConfigKind, ConfigLoadingEvent, ConfigReloadingEvent, Flow,
    Hooks, HostSide, RegisterCommandsEvent, RegisterConfigsEvent, Registrar, RegistrationContext,
    RunModCommandEvent, ServerHost, ServerTickEvent, ServerTickPhase, Text,
};

use crate::runtime::{DEFAULT_SETTINGS, TABLE_MENU, experience_cost_toml, parse_experience_cost};
use crate::table::{Charges, ClickPart, LiveCost, MenuRulesPart, TablePart};

pub mod runtime;

mod table;

/// The readout's usage and operator level. It names a loaded table's slots and
/// their enchantments at player-chosen coordinates, so it is a gamemaster tool
/// (level 2), as `/data` is.
const INFO_USAGE: &str = "disenchanting_table info <pos:block_pos>";
const INFO_LEVEL: u8 = 2;

/// The mod's id: the config's owner, and the manifest's identity.
const MOD_ID: &str = "disenchanting_table";

#[derive(Default)]
struct Mod {
    /// The takes the clicks queued and the points they already promised: the
    /// Parts share it, so it is one state behind an `Arc` (a Part is attached
    /// once and lives for the session).
    charges: Arc<Charges>,
    /// The live `experience_cost` from the server config file, shared with
    /// the Parts the same way `charges` is.
    cost: Arc<LiveCost>,
}

impl Mod {
    /// Take a config the game read (or re-read) for this mod. Parse warnings
    /// are dropped: a native mod may not add a crate, the SDK exports no
    /// logger, and the file's own comments carry the defaults.
    fn apply_cost(&self, mod_id: &str, text: &str) {
        if mod_id != MOD_ID {
            return;
        }
        let (cost, _warnings) = parse_experience_cost(text);
        self.cost.set(cost);
    }
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    /// Declare the table: one block with a block entity, three slots and its
    /// menu, plus the Parts that give it its click and its slot rules.
    ///
    /// The type is declared with its block before the Part is attached to it
    /// (`block_entity_part` refuses a key that named no type), and a refusal is
    /// reported rather than ignored, so a broken declaration shows up at load.
    fn register(&self, registrar: &mut dyn Registrar, context: &RegistrationContext) {
        let block = registrar.block_key(crate::runtime::TABLE_BLOCK);
        registrar.block_container(&block, table::container());
        let kind = table::declare(registrar);
        if let Err(error) = registrar.block_entity_part(
            &kind,
            TablePart {
                cost: Arc::clone(&self.cost),
            },
        ) {
            context.refuse(&error.to_string());
        }
        registrar.block_part(
            block,
            ClickPart {
                charges: Arc::clone(&self.charges),
                cost: Arc::clone(&self.cost),
            },
        );
        registrar.menu_part(TABLE_MENU, MenuRulesPart);
    }

    /// Declare `disenchanting_table-server.toml` (a `Server` config: the
    /// world's `serverconfig/` copy when there is one, else `config/`); the
    /// game writes the default text there when the file is missing.
    fn register_configs(&self, _host: HostSide, event: &mut RegisterConfigsEvent<'_>) {
        let default = experience_cost_toml(DEFAULT_SETTINGS.experience_cost);
        event
            .configs
            .push(mod_api::Config::new(MOD_ID, ConfigKind::Server, &default));
    }

    /// The config was read: take its `experience_cost`. Every mod hears every
    /// config, so the id is checked.
    fn config_loading(&self, _host: HostSide, event: &mut ConfigLoadingEvent<'_>) {
        self.apply_cost(&event.config.mod_id, &event.config.text);
    }

    /// The config file changed on disk: re-read it. Upstream reads its file
    /// once at startup; the game's once-a-second mtime watch makes an edit
    /// live here instead.
    fn config_reloading(&self, _host: HostSide, event: &mut ConfigReloadingEvent<'_>) {
        self.apply_cost(&event.config.mod_id, &event.config.text);
    }

    /// The end of a running tick: run the experience charges the clicks queued.
    /// The console is the only surface that takes points, and a player's hook
    /// cannot reach it.
    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        if let ServerTickPhase::ServerTickEnd {
            world_running: true,
        } = event.phase
        {
            table::run_charges(&self.charges, host);
        }
    }

    /// `/disenchanting_table info <x> <y> <z>`: the harness readout. Upstream
    /// has no command; the usage is the one the retired bundle registered.
    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::op(INFO_USAGE, INFO_LEVEL));
    }

    /// The readout body: the dispatcher resolves `<pos>`, so this only reads the
    /// table and answers.
    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        let literals: Vec<&str> = event.command.literals.iter().map(String::as_str).collect();
        if literals.as_slice() != ["disenchanting_table", "info"] {
            return Flow::Continue;
        }
        let Some(pos) = table::block_pos(event.command.argument("pos")) else {
            let _ = host.commands().feedback(Text::literal(
                "usage: /disenchanting_table info <x> <y> <z>",
            ));
            return Flow::Cancel;
        };
        let player = match event.source {
            CommandSource::Player { player, .. } => Some(*player),
            _ => None,
        };
        let line = table::readout(host, pos, player, &self.cost);
        let _ = host.commands().feedback(Text::literal(line));
        Flow::Cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readout_is_operator_only() {
        assert_eq!(INFO_LEVEL, 2);
        let command = Command::op(INFO_USAGE, INFO_LEVEL);
        assert_eq!(command.level, 2);
        assert!(command.usage.starts_with("disenchanting_table info "));
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("disenchanting_table", Box::new(Mod::default()))
}

