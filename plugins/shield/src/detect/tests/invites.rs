use super::{
   DAY,
   NOVEMBER_23,
};
use crate::detect::invites::{
   InviteAssessment,
   InviteInput,
   InviteLevel,
   assess_invite,
   format_age,
   invite_codes,
};

fn invite(name: &str, age_days: i64, sent_days_ago: i64, verified: bool) -> InviteAssessment {
   let now = NOVEMBER_23;
   assess_invite(&InviteInput {
      how_server_is_called: name,
      guild_created_at: now - age_days * DAY,
      message_sent_at: now - sent_days_ago * DAY,
      verified,
      now,
   })
}

fn level(name: &str, age_days: i64, verified: bool) -> InviteLevel {
   invite(name, age_days, 0, verified).level
}

#[test]
fn an_old_invite_that_now_leads_to_a_newer_server_was_taken_over() {
   let result = invite("Cool Gaming", 3, 400, false);
   assert_eq!(result.level, InviteLevel::High);
   assert!(result.findings[0].text.contains("taken over"));
}

#[test]
fn fake_official_discord_servers_are_flagged_unless_verified() {
   assert_eq!(
      level("Discord Support Center", 900, false),
      InviteLevel::High
   );
   assert_eq!(
      level("D1scord Trust & Safety", 900, false),
      InviteLevel::High
   );
   assert_eq!(level("Discord Developers", 900, true), InviteLevel::Ok);
   assert_eq!(level("Discord Bots Germany", 900, false), InviteLevel::Ok);
}

#[test]
fn brand_new_bait_servers_are_flagged_old_ones_are_not() {
   assert_eq!(level("FREE NITRO DROPS", 2, false), InviteLevel::High);
   assert_eq!(
      level("Steam Skins Giveaway", 20, false),
      InviteLevel::Medium
   );
   assert_eq!(level("Nitro Giveaways", 700, false), InviteLevel::Ok);
   assert_eq!(level("Max's Freunde", 1, false), InviteLevel::Ok);
}

#[test]
fn server_age_is_readable() {
   assert_eq!(format_age(0), "today");
   assert_eq!(format_age(DAY), "yesterday");
   assert_eq!(format_age(5 * DAY), "5 days ago");
   assert_eq!(format_age(100 * DAY), "3 months ago");
   assert_eq!(format_age(800 * DAY), "2 years ago");
   assert_eq!(invite("x", 5, 0, false).age_text, "5 days ago");
}

#[test]
fn invite_codes_are_found_once() {
   assert_eq!(
      invite_codes(
         "join discord.gg/abc12 or https://discord.com/invite/abc12 and discordapp.com/invite/Xyz-9"
      ),
      ["abc12", "Xyz-9"]
   );
}
