velacord_sdk::options! {
   dm_call = switch(on, tweak KeepDmCalls),
      "Don't leave DM calls when you're alone",
      "Keeps you in a DM call after the 3 minutes alone that Discord allows";

   guild_afk = switch(on, tweak NoAfkMove),
      "Don't move to the AFK channel",
      "Keeps you in your voice channel when a server would move or disconnect you for being idle";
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
