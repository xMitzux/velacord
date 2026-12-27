#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "dmCall",
      title = "Stay in DM calls alone",
      description = "Keeps you in a DM call after the 3 minutes alone that Discord allows",
      default = true,
      tweak = KeepDmCalls
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   dm_call:   bool,
   #[setting(
      key = "guildAfk",
      title = "Skip the server AFK timeout",
      description = "Keeps you in your voice channel when a server would move or disconnect you for being idle",
      default = true,
      tweak = NoAfkMove
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   guild_afk: bool,
}

struct DisableCallIdle;

#[velacord_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [],
   description: "Keeps you in calls and voice channels when Discord would end them because you are alone or idle (Desktop)",
   version: "0.2.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DisableCallIdle {}
