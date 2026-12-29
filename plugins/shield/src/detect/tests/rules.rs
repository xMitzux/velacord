use std::collections::HashMap;

use super::{
   DAY,
   utc,
};
use crate::detect::{
   fold::fold_name,
   rules::{
      Analysis,
      Author,
      Embed,
      Level,
      ScanInput,
      Severity,
      analyze,
      file_risk,
      looks_like_discord_staff,
   },
};

fn now() -> i64 {
   utc(2026, 11, 23)
}

fn friends() -> HashMap<String, String> {
   HashMap::from([("max".to_owned(), "Max".to_owned())])
}

struct Msg {
   content:      &'static str,
   attachments:  Vec<&'static str>,
   embeds:       Vec<Embed>,
   is_dm:        bool,
   group:        bool,
   friend:       bool,
   username:     &'static str,
   display_name: &'static str,
   verified_bot: bool,
   age_days:     i64,
}

fn msg(content: &'static str) -> Msg {
   Msg {
      content,
      attachments: Vec::new(),
      embeds: Vec::new(),
      is_dm: false,
      group: false,
      friend: true,
      username: "someone",
      display_name: "Someone",
      verified_bot: false,
      age_days: 900,
   }
}

impl Msg {
   fn stranger(mut self) -> Self {
      self.is_dm = true;
      self.friend = false;
      self
   }

   fn in_group(mut self) -> Self {
      self.group = true;
      self
   }

   fn files(mut self, names: &[&'static str]) -> Self {
      self.attachments = names.to_vec();
      self
   }

   fn named(mut self, display_name: &'static str) -> Self {
      self.display_name = display_name;
      self
   }

   fn aged(mut self, days: i64) -> Self {
      self.age_days = days;
      self
   }

   fn verified(mut self) -> Self {
      self.verified_bot = true;
      self
   }

   fn run(&self) -> Option<Analysis> {
      let names = friends();
      analyze(&ScanInput {
         content:          self.content.to_owned(),
         attachments:      self
            .attachments
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
         embeds:           self.embeds.clone(),
         author:           Author {
            username:     self.username.to_owned(),
            display_name: self.display_name.to_owned(),
            verified_bot: self.verified_bot,
            created_at:   now() - self.age_days * DAY,
         },
         is_dm:            self.is_dm,
         is_group:         self.group,
         author_is_friend: self.friend,
         friend_names:     &names,
         now:              now(),
         new_account_days: 30,
      })
   }
}

fn ids(result: Option<&Analysis>) -> Vec<String> {
   result
      .map(|result| result.findings.iter().map(|f| f.id.clone()).collect())
      .unwrap_or_default()
}

#[test]
fn scams_are_flagged() {
   let mut copier = msg("yo its me, new acc").stranger().named("Max");
   copier.username = "max_real2";
   let mut embed = msg("");
   embed.embeds = vec![Embed {
      title:       "You've been gifted a subscription!".to_owned(),
      description: "Nitro for 1 month. Accept".to_owned(),
      url:         "https://discord-gifts.ru/x".to_owned(),
   }];
   let scams = [
      (
         "false report (EN)",
         msg(
            "hey bro i accidentally reported your account, it might get banned. contact discord support they can fix it",
         ),
      ),
      (
         "false report (DE)",
         msg("Sorry, ich hab dich aus Versehen gemeldet, schreib bitte dem Discord Support"),
      ),
      (
         "test my game + exe",
         msg("can you test my new game?").files(&["Launcher.exe"]),
      ),
      (
         "game in password archive (DE)",
         msg("Kannst du mein Spiel testen? Passwort: 1234").files(&["Spiel.rar"]),
      ),
      (
         "code request",
         msg("they will send you a 6 digit code, send me the verification code pls"),
      ),
      (
         "code request (DE)",
         msg("schick mir mal den Bestätigungscode den du bekommen hast"),
      ),
      (
         "QR login",
         msg("Scan this QR code to verify your account and claim nitro"),
      ),
      (
         "ClickFix",
         msg("Verify you are human: press Windows + R, then Ctrl + V and Enter"),
      ),
      (
         "free nitro + phishing link",
         msg("free nitro for everyone 🎁 https://dlscord.gift/abc"),
      ),
      (
         "crypto + link",
         msg("MrBeast giveaway is live! claim your reward https://mrbeast-drop.io"),
      ),
      (
         "money back from stranger",
         msg("I sent you 50€ by mistake on paypal, please send it back").stranger(),
      ),
      (
         "disguised file",
         msg("look at this").files(&["photo.png.exe"]),
      ),
      (
         "right-to-left trick",
         msg("pic").files(&["photo\u{202e}gnp.scr"]),
      ),
      ("fake nitro embed", embed),
      (
         "fake staff name",
         msg("hello").stranger().named("Discord Trust & Safety"),
      ),
      ("copies a friend", copier),
      (
         "stranger with new account and steam lure",
         msg("steam gift card giveaway, vote for my team")
            .stranger()
            .aged(3),
      ),
   ];
   for (name, input) in scams {
      assert!(input.run().is_some(), "{name} should be flagged");
   }
}

#[test]
fn ordinary_messages_are_not_flagged() {
   let fine = [
      msg("Can you send me the code you wrote? I want to debug it"),
      msg("Check out my new game on Steam! https://store.steampowered.com/app/123"),
      msg("lol I accidentally pinged everyone"),
      msg("I reported that spammer to Discord Trust & Safety"),
      msg("my account has been banned for no reason??"),
      msg("Press Win+R and type dxdiag to see your GPU"),
      msg("free skins in the new update https://store.steampowered.com/news"),
      msg("Your Discord token is your password, never share it!"),
      msg("beta testing for our mod starts tomorrow"),
      msg("you can change your email in User Settings > Account"),
      msg("the qr code on the box doesn't work"),
      msg("here are the files").files(&["project.zip", "notes.txt"]),
      msg("Giveaway: Discord Nitro! React with 🎉 to enter").verified(),
      msg("hey whats up").stranger().aged(2),
   ];
   for input in fine {
      let result = input.run();
      assert!(
         result.is_none(),
         "\"{}\" should not be flagged: {:?}",
         input.content,
         ids(result.as_ref())
      );
   }
}

#[test]
fn high_findings_come_first_and_explain_the_risk() {
   let result = msg("i accidentally reported you, contact discord staff")
      .stranger()
      .aged(1)
      .run();
   assert_eq!(result.as_ref().map(|r| r.level), Some(Level::High));
   assert_eq!(ids(result.as_ref()), [
      "false-report",
      "fake-support",
      "stranger",
      "new-account"
   ]);
   assert!(
      result
         .and_then(|r| r.findings.last().cloned())
         .is_some_and(|f| f.text.contains("yesterday"))
   );
}

#[test]
fn a_lure_alone_needs_a_second_sign() {
   assert!(msg("free nitro lol").run().is_none());
   assert_eq!(
      msg("free nitro lol").stranger().run().map(|r| r.level),
      Some(Level::Medium)
   );
   assert_eq!(
      ids(
         msg("free nitro https://nitro-drop.xyz/claim")
            .run()
            .as_ref()
      ),
      ["free-nitro", "link"]
   );
}

#[test]
fn verified_bots_only_count_hard_evidence() {
   assert!(
      msg("nitro giveaway, claim it now https://example.com")
         .verified()
         .run()
         .is_none()
   );
   assert!(msg("scan the qr code to verify").verified().run().is_some());
}

#[test]
fn file_risks() {
   assert_eq!(
      file_risk("setup.exe").map(|f| f.severity),
      Some(Severity::High)
   );
   assert_eq!(
      file_risk("Invoice.PDF.exe").map(|f| f.id),
      Some("file-disguised".to_owned())
   );
   assert_eq!(
      file_risk("game.rar").map(|f| f.severity),
      Some(Severity::Info)
   );
   assert_eq!(
      file_risk("script.py").map(|f| f.severity),
      Some(Severity::Info)
   );
   assert!(file_risk("photo.png").is_none());
   assert!(file_risk("notes.txt").is_none());
}

#[test]
fn staff_impersonation_names() {
   for name in [
      "Discord Support",
      "D1scord Trust & Safety",
      "discord_staff",
      "HypeSquad Events",
      "DISCORD",
      "D\u{456}scord Official",
   ] {
      assert!(looks_like_discord_staff(name), "{name}");
   }
   for name in [
      "Max",
      "discordfan",
      "Support Bot",
      "Server Staff",
      "Discordia",
   ] {
      assert!(!looks_like_discord_staff(name), "{name}");
   }
   assert_eq!(fold_name("M@x_1"), "maxi");
}

#[test]
fn a_friend_name_in_a_group_chat_is_no_scam() {
   let result = msg("mein lieblings supporter")
      .stranger()
      .named("Max")
      .in_group()
      .run();
   assert!(ids(result.as_ref()).is_empty());
   let mut alone = msg("hey").stranger().named("Max");
   alone.username = "max_real2";
   assert!(
      ids(alone.run().as_ref())
         .iter()
         .any(|id| id == "copies-friend")
   );
}
