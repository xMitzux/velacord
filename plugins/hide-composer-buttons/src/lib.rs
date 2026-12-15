#[derive(velacord_sdk::Settings)]
#[expect(dead_code, reason = "the host reads this switch itself")]
struct Options {
   #[setting(
      key = "gift",
      title = "Hide Gift button",
      description = "Remove the Nitro Gift button from the chat composer",
      default = true,
      hide = "composer.gift"
   )]
   gift: bool,
}

struct HideComposerButtons;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Hides the Gift button in the message bar",
   version: "1.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HideComposerButtons {}
