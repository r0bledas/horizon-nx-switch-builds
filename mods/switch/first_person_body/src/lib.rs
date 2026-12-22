//! First Person Body on Horizon's mod API: in first person the game draws the
//! player's own model when `render_first_person_body` asks for it. The hooks
//! here keep the settings and the toggle key, place the body behind the view,
//! leave out the head and what is worn on it (and the arms with the vanilla
//! hand), and leave out the vanilla hand with the model's arms. No game patches.
use mod_api::{
    self, ClientHost, ClientTickPostEvent, FirstPersonBodyLayer, Flow, Hooks, HumanoidPart, KeyRegistration, Pose,
    Registrar, RegistrationContext, RenderArmEvent, RenderFirstPersonBodyEvent, RenderFramePreEvent, RenderHandEvent,
    SettingChangedEvent, SettingSpec, Text,
};

/// The mod's logic, also read by the game patches.
pub mod body;

use body::{OPTS, Settings};

/// The settings as the page keeps them.
fn read(host: &dyn ClientHost) -> Settings {
    Settings::from_choices(|key| host.setting_choice(key))
}

#[derive(Default)]
struct FirstPersonBody;

#[mod_api::horizon_mod]
impl Hooks for FirstPersonBody {
    /// The settings page (one choice per option) and the toggle key.
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let defaults = Settings::default();
        for (i, opt) in OPTS.iter().enumerate() {
            let options = opt.choices.iter().map(|(v, _)| body::choice_key(opt.key, *v));
            let _ = r.register_setting(SettingSpec::choice(
                opt.key,
                body::label_key(opt.key),
                options,
                defaults.choice_index(i),
            ));
        }
        r.register_key_mapping(
            KeyRegistration::new(body::TOGGLE_KEY, body::TOGGLE_KEY_DEFAULT)
                .label(body::TOGGLE_KEY_LABEL_KEY),
        );
    }

    /// The player changed an option on the page.
    fn setting_changed(&self, host: &mut dyn ClientHost, _: &mut SettingChangedEvent<'_>) {
        body::set_settings(read(&*host));
    }

    /// Each tick: the settings for the patches, and the toggle key.
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let mut settings = read(&*host);
        while host.consume_click(body::ID, body::TOGGLE_KEY) {
            let (key, index) = settings.toggle();
            host.set_setting(body::ID, key, &index);
            let _ = host.chat_line(Text::literal(body::toggled_line(settings.enabled())));
        }
        body::set_settings(settings);
    }

    /// A new frame: the body shows only if the game asks again below.
    fn render_frame_pre(&self, _: &mut dyn ClientHost, _: &mut RenderFramePreEvent) {
        body::set_shown(false);
    }

    /// In first person: the own model, behind the view, without the head and
    /// what would sit at the camera, and without the arms and what the hands
    /// hold when the vanilla hand draws instead.
    fn render_first_person_body(&self, _: &dyn ClientHost, event: &mut RenderFirstPersonBodyEvent<'_>) {
        let settings = body::current();
        let pose = event.player.living.map(|l| l.pose);
        let upright = matches!(pose, Some(Pose::Standing | Pose::Crouching));
        let gliding = matches!(pose, Some(Pose::FallFlying));
        // Spectators and the dead aren't asked.
        if !body::body_shows(&settings, upright, gliding, false, event.riding) {
            return;
        }
        let body = &mut *event.body;
        body.show = true;
        let crouching = matches!(pose, Some(Pose::Crouching));
        body.offset = body::body_offset(&settings, event.player.yaw, event.player.pitch, crouching);
        body.hidden.hide(HumanoidPart::Head);
        // A pumpkin or skull, the ears and cosmetics would sit at the camera.
        body.hide_layer(FirstPersonBodyLayer::HeadItem);
        body.hide_layer(FirstPersonBodyLayer::Ears);
        body.hide_layer(FirstPersonBodyLayer::Cosmetics);
        if body::helmet_hidden(&settings) {
            body.hide_layer(FirstPersonBodyLayer::Helmet);
        }
        if body::arms_hidden(&settings) {
            // The vanilla hand already shows the arm and the held items.
            body.hidden.hide(HumanoidPart::RightArm);
            body.hidden.hide(HumanoidPart::LeftArm);
            body.hide_layer(FirstPersonBodyLayer::HeldItems);
        }
        body::set_shown(true);
    }

    /// With the model's arms, the vanilla first-person hand isn't drawn: the
    /// model's arms and held items show instead.
    fn render_hand(&self, _: &dyn ClientHost, _: &mut RenderHandEvent<'_, '_>) -> Flow {
        model_arms_flow()
    }

    fn render_arm(&self, _: &dyn ClientHost, _: &mut RenderArmEvent<'_>) -> Flow {
        model_arms_flow()
    }
}

/// Cancels the vanilla hand while the body shows with the model's arms.
fn model_arms_flow() -> Flow {
    let settings = body::current();
    if body::shown() && settings.enabled() && !body::arms_hidden(&settings) {
        Flow::Cancel
    } else {
        Flow::Continue
    }
}

pub fn entry() -> mod_api::ModEntry {
    mod_api::ModEntry::new("first_person_body", Box::new(FirstPersonBody::default()))
}

