velacord_sdk::options! {
   voice = switch(on, hide "dm.call"),
      "No call buttons",
      "Takes the voice and the video call button out of the top bar of a DM";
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
