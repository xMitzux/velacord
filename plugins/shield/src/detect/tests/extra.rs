use std::collections::HashMap;

use super::{
   DAY,
   DECEMBER_2,
};
use crate::detect::{
   extra::{
      BotAuthor,
      FriendRequest,
      Server,
      SpamTracker,
      authorization_risk,
      copied_server,
      fake_bot,
      fake_webhook,
      friend_request_risk,
      spam_finding,
   },
   rules::Severity,
};

fn bot(username: &str, display_name: &str, bot: bool, verified_bot: bool) -> Option<Severity> {
   fake_bot(&BotAuthor {
      username,
      display_name,
      bot,
      verified_bot,
   })
   .map(|finding| finding.severity)
}

#[test]
fn fake_bots_and_webhooks() {
   assert_eq!(bot("MEE6", "MEE6", true, false), Some(Severity::High));
   assert_eq!(bot("carl-bot", "", true, false), Some(Severity::High));
   assert_eq!(bot("MEE6", "MEE6", true, true), None);
   assert_eq!(bot("lena_2004", "Lena", false, false), None);
   assert_eq!(
      fake_webhook(true, "Discord Trust & Safety", false).map(|f| f.severity),
      Some(Severity::High)
   );
   assert!(fake_webhook(true, "GitHub", false).is_none());
   assert!(fake_webhook(false, "Discord", false).is_none());
}

#[test]
fn bot_and_app_authorizations() {
   let admin = authorization_risk(
      "https://discord.com/oauth2/authorize?client_id=1&permissions=8&scope=bot",
   );
   assert_eq!(admin.as_ref().map(|f| f.severity), Some(Severity::High));
   assert!(admin.is_some_and(|f| f.text.contains("administrator")));
   assert_eq!(
      authorization_risk(
         "https://discord.com/oauth2/authorize?client_id=1&scope=identify+guilds.join"
      )
      .map(|f| f.severity),
      Some(Severity::High)
   );
   assert_eq!(
      authorization_risk(
         "https://discord.com/api/oauth2/authorize?client_id=1&scope=identify%20guilds"
      )
      .map(|f| f.severity),
      Some(Severity::Info)
   );
   assert!(
      authorization_risk(
         "https://discord.com/oauth2/authorize?client_id=1&permissions=2048&scope=bot"
      )
      .is_none()
   );
   assert!(authorization_risk("https://example.com/oauth2/authorize?scope=guilds.join").is_none());
}

#[test]
fn spam_across_channels() {
   let mut spam = SpamTracker::default();
   let text = "FREE NITRO for everyone, claim it here https://a.example/x";
   for channel in ["1", "2", "3", "4"] {
      spam.add("u1", channel, text, 1000);
   }
   assert_eq!(
      spam.channels_for(
         "u1",
         "free nitro for everyone claim it here https://b.example/y",
         2000
      ),
      4
   );
   assert_eq!(spam_finding(4).map(|f| f.severity), Some(Severity::Medium));
   assert!(spam_finding(2).is_none());
   assert_eq!(spam.add("u2", "1", "ok", 1000), 0);
}

#[test]
fn copied_server_names_and_friend_requests() {
   let mine = [
      Server {
         id:   1,
         name: "Ausbildung24 Community".to_owned(),
      },
      Server {
         id:   2,
         name: "abc".to_owned(),
      },
   ];
   assert_eq!(
      copied_server(9, "Ausbildung24 Communlty", &mine).as_deref(),
      Some("Ausbildung24 Community")
   );
   assert!(copied_server(1, "Ausbildung24 Community", &mine).is_none());
   assert!(copied_server(9, "abc", &mine).is_none());

   let friends = HashMap::from([("lena".to_owned(), "Lena".to_owned())]);
   let now = DECEMBER_2;
   let request = |username, age_days, mutual_servers| {
      friend_request_risk(&FriendRequest {
         username,
         display_name: "",
         created_at: now - age_days * DAY,
         mutual_servers,
         friend_names: &friends,
         now,
      })
   };
   assert!(
      request("lena", 1, 0)
         .iter()
         .any(|f| f.id == "copies-friend")
   );
   assert!(request("x", 2, 0).iter().any(|f| f.id == "new-stranger"));
   assert!(request("x", 900, 3).is_empty());
}

#[test]
fn no_false_alarms_on_ordinary_names_and_messages() {
   for name in ["Carl", "Wick", "Arcane", "Groovy", "Mee"] {
      assert_eq!(
         bot(&name.to_lowercase(), name, false, false),
         None,
         "{name}"
      );
   }
   assert_eq!(bot("giveaway bot", "Giveaway Bot", true, false), None);
   assert!(fake_webhook(true, "Discord Developers #api-announcements", true).is_none());
   for name in [
      "Support Tickets",
      "Admin Log",
      "Owner's Feed",
      "Nitro Type Stats",
   ] {
      assert!(fake_webhook(true, name, false).is_none(), "{name}");
   }
   assert_eq!(
      fake_webhook(true, "Discord Support", false).map(|f| f.severity),
      Some(Severity::High)
   );

   let mut spam = SpamTracker::default();
   for (index, channel) in ["1", "2", "3"].iter().enumerate() {
      spam.add(
         "u",
         channel,
         &format!("https://tenor.com/view/funny-cat-gif-{index}23456"),
         1000,
      );
   }
   assert_eq!(
      spam.channels_for("u", "https://tenor.com/view/funny-cat-gif-023456", 1000),
      1
   );
}
