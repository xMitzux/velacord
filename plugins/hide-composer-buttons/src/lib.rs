#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "gift",
      title = "Hide Gift button",
      about = "Takes away the button for gifting Nitro next to the message box",
      usual = true,
      hide = "composer.gift"
   )]
   #[expect(
      dead_code,
      reason = "Velacord reads this switch itself and hides the button"
   )]
   gift: bool,
}

struct HideComposerButtons;

#[velacord_sdk::plugin(
   options: Options,
   description: "Takes the Gift button away from the message box",
   version: "1.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HideComposerButtons {}
