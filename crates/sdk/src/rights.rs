pub type Named = (u32, &'static str);

const NAMES: [&str; 53] = [
   "Create Invite",
   "Kick Members",
   "Ban Members",
   "Administrator",
   "Manage Channels",
   "Manage Server",
   "Add Reactions",
   "View Audit Log",
   "Priority Speaker",
   "Video",
   "View Channels",
   "Send Messages",
   "Send Text-to-Speech Messages",
   "Manage Messages",
   "Embed Links",
   "Attach Files",
   "Read Message History",
   "Mention @everyone, @here, and All Roles",
   "Use External Emoji",
   "View Server Insights",
   "Connect",
   "Speak",
   "Mute Members",
   "Deafen Members",
   "Move Members",
   "Use Voice Activity",
   "Change Nickname",
   "Manage Nicknames",
   "Manage Roles",
   "Manage Webhooks",
   "Manage Expressions",
   "Use Application Commands",
   "Request to Speak",
   "Manage Events",
   "Manage Threads",
   "Create Public Threads",
   "Create Private Threads",
   "Use External Stickers",
   "Send Messages in Threads",
   "Use Activities",
   "Timeout Members",
   "View Server Subscription Insights",
   "Use Soundboard",
   "Create Expressions",
   "Create Events",
   "Use External Sounds",
   "Send Voice Messages",
   "",
   "Set Voice Channel Status",
   "Create Polls",
   "Use External Apps",
   "Pin Messages",
   "Bypass Slowmode",
];

#[must_use]
pub const fn named<const MANY: usize>(bits: [u32; MANY]) -> [Named; MANY] {
   let mut named = [(0, ""); MANY];
   let mut at = 0;
   while at < MANY {
      let name = NAMES[bits[at] as usize];
      assert!(!name.is_empty(), "Discord has no such permission");
      named[at] = (bits[at], name);
      at += 1;
   }
   named
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn bits_get_the_names_discord_shows() {
      const SOME: [Named; 3] = named([3, 0, 52]);
      assert_eq!(SOME, [
         (3, "Administrator"),
         (0, "Create Invite"),
         (52, "Bypass Slowmode")
      ]);
      assert_eq!(named([]), []);
   }

   #[test]
   #[should_panic(expected = "no such permission")]
   fn an_unknown_bit_has_no_name() {
      assert_eq!(named([47]).len(), 1);
   }
}
