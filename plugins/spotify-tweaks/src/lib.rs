#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "keepPlayingInVoice",
      tweak = SpotifyKeepPlayingInVoice,
      usual = true,
      title = "No auto-pause",
      about = "Your music goes on when you talk in voice for longer than 30 seconds"
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   keep_playing_in_voice:   bool,
   #[option(
      key = "keepActivityWhenIdle",
      tweak = SpotifyKeepActivityWhenIdle,
      usual = true,
      title = "Keep activity while idle",
      about = "Your profile still shows the song when Discord sets you to idle"
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   keep_activity_when_idle: bool,
}

struct SpotifyTweaks;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Stops Discord from pausing your Spotify in voice and from hiding the song when you are idle",
   version: "0.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SpotifyTweaks {}
