velacord_sdk::options! {
   message_fade = switch(on, tweak NoAnimationMessageFade),
      "Message fade",
      "Messages appear and disappear at once, without fading";
}

struct NoAnimations;

#[velacord_sdk::plugin(
   platform: ["windows-x86_64", "linux-x86_64", "macos-x86_64"],
   options: Options,
   description: "Takes the fade away from new and deleted messages and leaves Discord's other animations alone",
   version: "0.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoAnimations {}
