#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "messageFade",
      tweak = NoAnimationMessageFade,
      usual = true,
      title = "Message fade",
      about = "Messages appear and disappear at once, without fading"
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   message_fade: bool,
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
