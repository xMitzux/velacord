#[derive(velacord_sdk::Settings)]
#[expect(dead_code, reason = "the host reads these switches itself")]
struct Options {
   #[setting(
      key = "messageFade",
      title = "Message fade",
      description = "Show new and deleted messages immediately instead of fading them in and out",
      default = true,
      tweak = NoAnimationMessageFade
   )]
   message_fade: bool,
}

struct NoAnimations;

#[velacord_sdk::plugin(
   platform: ["windows-x86_64", "linux-x86_64", "macos-x86_64"],
   settings: Options,
   grants: [],
   description: "Shows new and deleted messages at once instead of fading them in and out, without the rest of Reduced Motion",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoAnimations {}
