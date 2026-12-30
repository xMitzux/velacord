velacord_sdk::options! {
   keep_playing_in_voice = switch(on, tweak SpotifyKeepPlayingInVoice),
      "No auto-pause",
      "Your music goes on when you talk in voice for longer than 30 seconds";

   keep_activity_when_idle = switch(on, tweak SpotifyKeepActivityWhenIdle),
      "Still show it when you're idle",
      "Your profile still shows the song when Discord sets you to idle";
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
