velacord_sdk::options! {
   gift = switch(on, hide "composer.gift"),
      "No gift button",
      "Takes away the button for gifting Nitro next to the message box";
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
