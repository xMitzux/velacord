#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "dmCall",
      tweak = KeepDmCalls,
      usual = true,
      title = "Stay in DM calls alone",
      about = "Keeps you in a DM call after the 3 minutes alone that Discord allows"
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   dm_call:   bool,
   #[option(
      key = "guildAfk",
      tweak = NoAfkMove,
      usual = true,
      title = "Skip the server AFK timeout",
      about = "Keeps you in your voice channel when a server would move or disconnect you for being idle"
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   guild_afk: bool,
}

struct DisableCallIdle;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Keeps you in calls and voice channels when Discord would end them because you are alone or idle (Desktop)",
   version: "0.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DisableCallIdle {}
