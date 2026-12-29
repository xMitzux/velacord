#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "voice",
      title = "Hide call buttons",
      about = "Takes the voice and the video call button out of the top bar of a DM",
      usual = true,
      hide = "dm.call"
   )]
   #[expect(dead_code, reason = "the switch itself hides the buttons")]
   voice: bool,
}

struct NoAccidentalCalls;

#[velacord_sdk::plugin(
   options: Options,
   description: "Takes the call buttons out of the top bar of your DMs, so you can't call someone by mistake",
   version: "0.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoAccidentalCalls {}
