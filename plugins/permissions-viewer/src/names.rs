pub type Named = (u32, &'static str);

pub const ADMINISTRATOR: u32 = 3;
pub const VIEW_CHANNELS: u32 = 10;
pub const READ_HISTORY: u32 = 16;

pub const GROUPS: [(&str, &[Named]); 3] = [("General", &GENERAL), ("Text", &TEXT), ("Voice", &VOICE)];

const GENERAL: [Named; 19] = [
   (VIEW_CHANNELS, "View Channels"),
   (4, "Manage Channels"),
   (28, "Manage Roles"),
   (43, "Create Expressions"),
   (30, "Manage Expressions"),
   (7, "View Audit Log"),
   (19, "View Server Insights"),
   (41, "View Server Subscription Insights"),
   (29, "Manage Webhooks"),
   (5, "Manage Server"),
   (0, "Create Invite"),
   (26, "Change Nickname"),
   (27, "Manage Nicknames"),
   (1, "Kick Members"),
   (2, "Ban Members"),
   (40, "Timeout Members"),
   (44, "Create Events"),
   (33, "Manage Events"),
   (ADMINISTRATOR, "Administrator"),
];

const TEXT: [Named; 20] = [
   (11, "Send Messages"),
   (38, "Send Messages in Threads"),
   (35, "Create Public Threads"),
   (36, "Create Private Threads"),
   (14, "Embed Links"),
   (15, "Attach Files"),
   (6, "Add Reactions"),
   (18, "Use External Emoji"),
   (37, "Use External Stickers"),
   (17, "Mention @everyone, @here, and All Roles"),
   (13, "Manage Messages"),
   (51, "Pin Messages"),
   (52, "Bypass Slowmode"),
   (34, "Manage Threads"),
   (READ_HISTORY, "Read Message History"),
   (12, "Send Text-to-Speech Messages"),
   (46, "Send Voice Messages"),
   (49, "Create Polls"),
   (31, "Use Application Commands"),
   (50, "Use External Apps"),
];

const VOICE: [Named; 13] = [
   (20, "Connect"),
   (21, "Speak"),
   (9, "Video"),
   (39, "Use Activities"),
   (42, "Use Soundboard"),
   (45, "Use External Sounds"),
   (25, "Use Voice Activity"),
   (8, "Priority Speaker"),
   (22, "Mute Members"),
   (23, "Deafen Members"),
   (24, "Move Members"),
   (48, "Set Voice Channel Status"),
   (32, "Request to Speak"),
];

pub fn all() -> impl Iterator<Item = Named> {
   GROUPS.into_iter().flat_map(|(_, names)| names.iter().copied())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_permission_has_one_name() {
      let mut bits = all().map(|(bit, _)| bit).collect::<Vec<_>>();
      let count = bits.len();
      bits.sort_unstable();
      bits.dedup();
      assert_eq!((count, bits.len()), (52, 52));
      assert!(bits.iter().all(|bit| *bit < 64));
   }
}
