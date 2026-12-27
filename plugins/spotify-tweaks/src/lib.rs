#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "keepPlayingInVoice",
      title = "No auto-pause",
      description = "Your music goes on when you talk in voice for longer than 30 seconds",
      default = true,
      tweak = SpotifyKeepPlayingInVoice
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   keep_playing_in_voice:   bool,
   #[setting(
      key = "keepActivityWhenIdle",
      title = "Keep activity while idle",
      description = "Your profile still shows the song when Discord sets you to idle",
      default = true,
      tweak = SpotifyKeepActivityWhenIdle
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   keep_activity_when_idle: bool,
}

struct SpotifyTweaks;

#[velacord_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [],
   description: "Stops Discord from pausing your Spotify in voice and from hiding the song when you are idle",
   version: "0.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SpotifyTweaks {}
