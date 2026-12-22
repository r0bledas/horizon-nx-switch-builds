mod brewing;
mod catalog;
mod creative;
mod model;
pub mod plugins;
mod render;
mod smithing;
mod special_crafting;
mod stations;
mod ui;

use mod_api::{
    self, ClientDisconnectingEvent, ClientHost, ClientModifiers, ClientResourcesReloadedEvent,
    ClientTickPostEvent, ConfigPath, DatapackSyncEvent, Flow, Hooks, HostTransaction,
    KeyConflictContext, KeyRegistration, RecipesReceivedEvent, Registrar, RegistrationContext,
    ScreenCharTypedPreEvent, ScreenClosingEvent, ScreenKeyPressedPreEvent,
    ScreenMouseButtonPressedPreEvent, ScreenMouseButtonReleasedPreEvent,
    ScreenMouseScrolledPreEvent, ScreenRenderPostEvent, ScreenView, ServerHost,
};
use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
struct Jei(Mutex<ui::State>);

impl Jei {
    fn state(&self) -> MutexGuard<'_, ui::State> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }
}

fn active(host: &dyn ClientHost, screen: &ScreenView<'_>) -> bool {
    host.on("jei_hzn") && matches!(screen.id, "inventory" | "creative")
}

fn consumed(value: bool) -> Flow {
    if value { Flow::Cancel } else { Flow::Continue }
}

/// Whether the demo machine was already asked for; the check runs once.
static DEMO: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// Registers the demo machine that a `demo-machine.txt` in the mod's folder
/// asks for: the plugin API's path from a mod that does not own JEI. It runs
/// on a world tick, because the setup phase refuses `data_files`.
fn demo_machine(host: &mut dyn ClientHost) {
    if DEMO.get().is_some() {
        return;
    }
    let _ = DEMO.set(());
    let Ok(path) = ConfigPath::new("demo-machine.txt") else {
        return;
    };
    let read = host.data_files().read(&path);
    let found = read.as_ref().is_ok_and(|bytes| !bytes.is_empty());
    let registered = read.is_ok_and(|bytes| {
        !bytes.is_empty()
            && plugins::register_machine(plugins::MachineCategory {
                id: "jei_hzn:demo_oven".to_owned(),
                recipe_type: "minecraft:smelting".to_owned(),
                title: "JEI Demo Oven".to_owned(),
                stations: vec!["minecraft:furnace".to_owned()],
                transfer_menu: Some("minecraft:furnace".to_owned()),
            })
            .is_ok()
    });
    if let Ok(marker) = ConfigPath::new("demo-result.txt") {
        let _ = host.data_files().write(
            &marker,
            format!("found={found} registered={registered}\n").as_bytes(),
        );
    }
}

#[mod_api::horizon_mod]
impl Hooks for Jei {
    /// The mod's keys on Options > Controls, with JEI's defaults. The player's
    /// binding is read back through `host.mod_key` where a key is handled.
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for key in model::KEYS {
            r.register_key_mapping(
                KeyRegistration::new(key.id, key.key)
                    .label(key.label)
                    .modifiers(ClientModifiers::new(key.modifiers))
                    .context(KeyConflictContext::Gui),
            );
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if active(host, event.screen) {
            self.state().draw(host, event.screen, event.draw);
        }
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        consumed(
            active(host, event.screen)
                && self
                    .state()
                    .click(host, event.screen.mouse, event.button, event.modifiers),
        )
    }

    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        consumed(active(host, event.screen) && self.state().release(event.button))
    }

    fn screen_mouse_scrolled_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseScrolledPreEvent<'_>,
    ) -> Flow {
        consumed(
            active(host, event.screen) && self.state().scroll(event.screen.mouse, event.scroll[1]),
        )
    }

    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        consumed(
            active(host, event.screen)
                && self.state().key(
                    host,
                    event.screen.mouse,
                    event.key,
                    event.modifiers,
                    event.repeat,
                ),
        )
    }

    fn screen_char_typed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenCharTypedPreEvent<'_>,
    ) -> Flow {
        consumed(active(host, event.screen) && self.state().character(event.c))
    }

    fn screen_closing(&self, _: &dyn ClientHost, _: &mut ScreenClosingEvent<'_>) {
        self.state().close();
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        if host.on("jei_hzn") {
            demo_machine(host);
            self.state().hide_key_press(host);
            let action = self.state().pending.take();
            if let Some(action) = action {
                match action.run(host) {
                    Ok(Some(message)) => {
                        self.state().status = Some((message, std::time::Instant::now()))
                    }
                    Ok(None) => {}
                    Err(error) => self.state().status = Some((error, std::time::Instant::now())),
                }
            }
        }
    }

    fn client_disconnecting(&self, _: &dyn ClientHost, _: &mut ClientDisconnectingEvent) {
        self.state().invalidate();
    }

    fn client_resources_reloaded(
        &self,
        _: &mut dyn ClientHost,
        _: &mut ClientResourcesReloadedEvent,
    ) {
        self.state().invalidate();
    }

    fn recipes_received(&self, _: &mut dyn ClientHost, _: &mut RecipesReceivedEvent<'_>) {
        self.state().invalidate();
    }

    fn datapack_sync(&self, host: &mut dyn ServerHost, event: &mut DatapackSyncEvent<'_>) {
        if !host.on("jei_hzn") {
            return;
        }
        let vanilla = catalog::RECIPE_TYPES
            .iter()
            .map(|(kind, _)| (*kind).to_owned());
        let machines = plugins::machines()
            .into_iter()
            .map(|machine| machine.recipe_type);
        for kind in vanilla.chain(machines) {
            if !event.recipe_types.contains(&kind) {
                event.recipe_types.push(kind);
            }
        }
        // The one hook that runs on the server: a file the test notes read.
        if let Ok(path) = ConfigPath::new("datapack-sync.txt") {
            let text = format!("types={}\n", event.recipe_types.len());
            let _ = host.data_files().write(&path, text.as_bytes());
        }
    }

    /// `/jei give <item> [integer]`: the server-side way to give an item, which the
    /// client's cheat mode uses where `host.give` only works in creative. Operators
    /// only, as vanilla's own `/give`.
    fn register_commands(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::RegisterCommandsEvent<'_>,
    ) {
        if !host.on("jei_hzn") {
            return;
        }
        if event
            .commands
            .iter()
            .all(|command| !command.usage.starts_with("jei "))
        {
            event.commands.push(mod_api::Command::op(
                "jei give <item:item> [amount:integer]",
                2,
            ));
        }
    }

    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::RunModCommandEvent<'_>,
    ) -> Flow {
        if !host.on("jei_hzn") {
            return Flow::Continue;
        }
        let invocation = event.command;
        if invocation.literals.first().map(String::as_str) != Some("jei_hzn")
            || invocation.literals.get(1).map(String::as_str) != Some("give")
        {
            return Flow::Continue;
        }
        let mut count = 1;
        let mut item = None;
        for argument in &invocation.arguments {
            match &argument.value {
                mod_api::CommandArgumentValue::Item(stack) => item = Some(stack.clone()),
                mod_api::CommandArgumentValue::Integer(value) => count = (*value).clamp(1, 64 * 9),
                _ => {}
            }
        }
        let Some(stack) = item else {
            return Flow::Continue;
        };
        let player = match event.source {
            mod_api::CommandSource::Player { player, .. } => *player,
            _ => {
                // The console has no inventory to fill.
                let _ = host
                    .commands()
                    .feedback(plain("Only a player can be given items."));
                return Flow::Cancel;
            }
        };
        let mut stack = stack;
        let given = count as u32;
        let _ = stack.set_count(given.min(64));
        let resource = mod_api::ItemResource::of(&stack);
        let place = mod_api::ItemPlace::PlayerSlot {
            player: player.uuid(),
            slot: 0,
        };
        let moved =
            host.transaction(|host, tx| Ok::<u32, ()>(place.insert(host, tx, &resource, given)));
        let moved = moved.unwrap_or(0);
        let name = stack.item().id(host);
        let line = if moved == 0 {
            plain("No room in the inventory.")
        } else {
            plain(&format!("Gave {moved} × {name}"))
        };
        let _ = host.commands().feedback(line);
        Flow::Cancel
    }
}

/// A plain text component, for command feedback.
fn plain(text: &str) -> mod_api::Text {
    mod_api::Text::literal(text)
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("jei_hzn", Box::new(Jei::default()))
}

