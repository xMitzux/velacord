#[derive(velacord_sdk::Settings)]
#[expect(dead_code, reason = "the host reads these switches itself")]
struct Options {
   #[setting(
      key = "voice",
      title = "Hide Voice Call button",
      description = "Remove the call button from the top of a DM, which on phones also joins and leaves a call. Desktop removes the video call button with it",
      default = true,
      hide = "dm.call"
   )]
   voice: bool,
   #[setting(
      key = "video",
      title = "Hide Video Call button",
      description = "Remove the video call button from the top of a DM, on phones",
      default = true,
      hide = "dm.video"
   )]
   video: bool,
}

struct NoAccidentalCalls;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Hides the call buttons in DMs on every platform, so a stray click can't ring someone",
   version: "0.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoAccidentalCalls {}
