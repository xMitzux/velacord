#[derive(velacord_sdk::Settings)]
#[expect(dead_code, reason = "the host reads this switch itself")]
struct Options {
   #[setting(
      key = "voice",
      title = "Hide call buttons",
      description = "Remove the voice and video call buttons from the top of a DM",
      default = true,
      hide = "dm.call"
   )]
   voice: bool,
}

struct NoAccidentalCalls;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Hides the voice and video call buttons at the top of DMs, so a stray click there can't ring someone",
   version: "0.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoAccidentalCalls {}
