#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "voice",
      title = "Hide call buttons",
      description = "Takes the voice and the video call button out of the top bar of a DM",
      default = true,
      hide = "dm.call"
   )]
   #[expect(dead_code, reason = "the switch itself hides the buttons")]
   voice: bool,
}

struct NoAccidentalCalls;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Takes the call buttons out of the top bar of your DMs, so you can't call someone by mistake",
   version: "0.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoAccidentalCalls {}
