use std::{
   collections::{
      HashMap,
      VecDeque,
   },
   sync::LazyLock,
};

use super::{
   fold::fold_name,
   pattern::Pattern,
   rules::{
      Finding,
      Severity,
      looks_like_discord_staff,
   },
   url::Url,
};

const KNOWN_BOTS: &[&str] = &[
   "mee6",
   "dyno",
   "carlbot",
   "wick",
   "tickettool",
   "ticketking",
   "probot",
   "arcane",
   "dankmemer",
   "midjourney",
   "captchabot",
   "doublecounter",
   "beemo",
   "invitetracker",
   "statbot",
   "mudae",
   "pokecord",
   "groovy",
   "rythm",
   "jockiemusic",
   "fredboat",
   "zeppelin",
   "botghost",
   "clyde",
   "automod",
   "vulcan",
   "restorecord",
   "collabland",
   "matrica",
];

const BOT_SUFFIXES: &[&str] = &[
   "", "bot", "app", "official", "verify", "security", "support",
];

pub struct BotAuthor<'a> {
   pub username:     &'a str,
   pub display_name: &'a str,
   pub bot:          bool,
   pub verified_bot: bool,
}

pub fn fake_bot(author: &BotAuthor<'_>) -> Option<Finding> {
   if !author.bot || author.verified_bot {
      return None;
   }
   for name in [author.display_name, author.username] {
      let folded = fold_name(name);
      if folded.is_empty() {
         continue;
      }
      let copied = KNOWN_BOTS.iter().map(|bot| fold_name(bot)).any(|bot| {
         folded == bot
            || folded
               .strip_prefix(&bot)
               .is_some_and(|rest| BOT_SUFFIXES.contains(&rest))
      });
      if copied {
         return Some(Finding::new(
            "fake-bot",
            Severity::High,
            format!(
               "Pretends to be the bot \"{name}\", but isn't the verified bot. Fake \"verify\" bots steal accounts."
            ),
         ));
      }
   }
   None
}

static FAKE_WEBHOOK_NAME: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::new(
      "^(?:(?:discord|clyde|automod|system|trustandsafety)(?:team|staff|support|system|safety|official|security|moderation|bot|admin|notifications?|alerts?)?|support|moderation|admin|staff|owner|nitro|safety|nitrogift|discordnitro)$",
   )
});

pub fn fake_webhook(is_webhook: bool, name: &str, is_crosspost: bool) -> Option<Finding> {
   if !is_webhook || is_crosspost {
      return None;
   }
   let folded = fold_name(name);
   if looks_like_discord_staff(name) || FAKE_WEBHOOK_NAME.test(&folded) {
      return Some(Finding::new(
         "fake-webhook",
         Severity::High,
         format!(
            "Posted by a webhook calling itself \"{name}\". Anyone with a webhook can pick any name and picture: this isn't Discord or the server's staff."
         ),
      ));
   }
   None
}

const PERMISSIONS: &[(u128, &str)] = &[
   (8, "administrator (full control of the server)"),
   (4, "ban members"),
   (2, "kick members"),
   (32, "run the server"),
   (16, "manage channels"),
   (268_435_456, "manage roles"),
   (536_870_912, "manage webhooks"),
   (8192, "delete messages"),
];

const USER_SCOPES: &[(&str, Severity, &str)] = &[
   (
      "guilds.join",
      Severity::High,
      "add you to any servers it wants",
   ),
   ("gdm.join", Severity::High, "add you to group chats"),
   ("messages.read", Severity::High, "read your messages"),
   ("rpc", Severity::High, "control your Discord app"),
   (
      "rpc.notifications.read",
      Severity::Medium,
      "read your notifications",
   ),
   ("email", Severity::Info, "see your e-mail address"),
   ("guilds", Severity::Info, "see all servers you're in"),
   (
      "guilds.members.read",
      Severity::Medium,
      "see your profiles on your servers",
   ),
   (
      "connections",
      Severity::Medium,
      "see your linked accounts (Steam, Xbox, …)",
   ),
   ("relationships.read", Severity::Medium, "see your friends"),
];

static HOST_OF_DISCORD: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"(?:^|\.)discord(?:app)?\.com$"));
static AUTHORIZE_PATH: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"\/oauth2\/authorize"));

pub fn authorization_risk(url: &str) -> Option<Finding> {
   let parsed = Url::parse(url)?;
   if !HOST_OF_DISCORD.test(&parsed.host) || !AUTHORIZE_PATH.test(&parsed.path) {
      return None;
   }
   let scope = parsed.param("scope").unwrap_or_default();
   let scopes = scope
      .split(|ch: char| ch.is_whitespace() || ch == '+')
      .filter(|part| !part.is_empty())
      .collect::<Vec<_>>();
   let mut problems = Vec::new();
   let mut severity = Severity::Info;
   let mut raise = |to: Severity| {
      if to == Severity::High || (to == Severity::Medium && severity == Severity::Info) {
         severity = to;
      }
   };

   if scopes.contains(&"bot") {
      let perms = parsed
         .param("permissions")
         .map(|text| text.trim().to_owned())
         .and_then(|text| {
            if text.is_empty() {
               Some(0)
            } else {
               text.parse::<u128>().ok()
            }
         })
         .unwrap_or(0);
      let asked = PERMISSIONS
         .iter()
         .filter(|(bit, _)| perms & bit == *bit)
         .map(|(_, what)| *what)
         .collect::<Vec<_>>();
      if perms & 8 != 0 {
         raise(Severity::High);
      } else if !asked.is_empty() {
         raise(Severity::Medium);
      }
      if !asked.is_empty() {
         problems.push(format!("a bot that may {}", asked.join(", ")));
      }
   }
   for scope in &scopes {
      let Some((_, risk, text)) = USER_SCOPES.iter().find(|(name, _, _)| name == scope) else {
         continue;
      };
      raise(*risk);
      problems.push(format!("an app that may {text}"));
   }
   if problems.is_empty() {
      return None;
   }
   Some(Finding::new(
      "authorization",
      severity,
      format!(
         "This link authorizes {}. Fake \"verify\" and giveaway bots use exactly this to take over accounts and servers.",
         problems.join(" and ")
      ),
   ))
}

const SPAM_WINDOW_MS: i64 = 15 * 60_000;
const MAX_SPAM_KEYS: usize = 5000;

static LINK_IN_SPAM: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless(r"https?:\/\/\S+"));
static NOT_WORD: LazyLock<Pattern> = LazyLock::new(|| Pattern::new("[^a-z0-9]+"));
static SPACES: LazyLock<Pattern> = LazyLock::new(|| Pattern::new(r"\s+"));

#[derive(Default)]
pub struct SpamTracker {
   seen:  HashMap<String, Vec<(String, i64)>>,
   order: VecDeque<String>,
}

impl SpamTracker {
   fn key(author: &str, content: &str) -> String {
      let without_links = LINK_IN_SPAM.replace_all(content, " ");
      let text = NOT_WORD
         .replace_all(&fold_name(&without_links), " ")
         .trim()
         .to_owned();
      let body = if text.chars().count() >= 10 {
         text
      } else {
         SPACES
            .replace_all(&content.to_lowercase(), " ")
            .trim()
            .to_owned()
      };
      let body = body.chars().take(300).collect::<String>();
      format!("{author}\n{body}")
   }

   pub fn add(&mut self, author: &str, channel: &str, content: &str, at: i64) -> usize {
      if content.trim().chars().count() < 15 {
         return 0;
      }
      let key = Self::key(author, content);
      let mut list = self
         .seen
         .get(&key)
         .map(|list| {
            list
               .iter()
               .filter(|(_, when)| at - when < SPAM_WINDOW_MS)
               .cloned()
               .collect::<Vec<_>>()
         })
         .unwrap_or_default();
      if !list.iter().any(|(known, _)| known == channel) {
         list.push((channel.to_owned(), at));
      }
      let count = list.len();
      if self.seen.insert(key.clone(), list).is_none() {
         self.order.push_back(key);
      }
      if self.seen.len() > MAX_SPAM_KEYS
         && let Some(oldest) = self.order.pop_front()
      {
         self.seen.remove(&oldest);
      }
      count
   }

   pub fn channels_for(&self, author: &str, content: &str, at: i64) -> usize {
      self
         .seen
         .get(&Self::key(author, content))
         .map_or(0, |list| {
            list
               .iter()
               .filter(|(_, when)| at - when < SPAM_WINDOW_MS)
               .count()
         })
   }
}

pub fn spam_finding(channels: usize) -> Option<Finding> {
   if channels < 3 {
      return None;
   }
   Some(Finding::new(
      "spam",
      if channels >= 5 {
         Severity::High
      } else {
         Severity::Medium
      },
      format!(
         "Posted the same message in {channels} channels within minutes: spam, or a hacked account spreading a scam."
      ),
   ))
}

fn levenshtein(a: &str, b: &str) -> usize {
   let a = a.chars().collect::<Vec<_>>();
   let b = b.chars().collect::<Vec<_>>();
   let mut row = (0..=b.len()).collect::<Vec<_>>();
   for i in 1..=a.len() {
      let mut prev = row[0];
      row[0] = i;
      for j in 1..=b.len() {
         let temp = row[j];
         row[j] = (row[j] + 1)
            .min(row[j - 1] + 1)
            .min(prev + usize::from(a[i - 1] != b[j - 1]));
         prev = temp;
      }
   }
   row[b.len()]
}

pub struct Server {
   pub id:   u64,
   pub name: String,
}

pub fn copied_server(invited_id: u64, invited_name: &str, yours: &[Server]) -> Option<String> {
   let name = fold_name(invited_name);
   if name.chars().count() < 4 {
      return None;
   }
   for server in yours {
      if server.id == invited_id {
         continue;
      }
      let own = fold_name(&server.name);
      let length = own.chars().count();
      if length >= 4 && (own == name || (length >= 6 && levenshtein(&own, &name) <= 1)) {
         return Some(server.name.clone());
      }
   }
   None
}

pub struct FriendRequest<'a> {
   pub username:       &'a str,
   pub display_name:   &'a str,
   pub created_at:     i64,
   pub mutual_servers: usize,
   pub friend_names:   &'a HashMap<String, String>,
   pub now:            i64,
}

pub fn friend_request_risk(input: &FriendRequest<'_>) -> Vec<Finding> {
   let mut findings = Vec::new();
   let days = (input.now - input.created_at).div_euclid(86_400_000);
   let names = [input.display_name, input.username];
   for name in names.iter().filter(|name| !name.is_empty()) {
      if let Some(friend) = input.friend_names.get(&fold_name(name)) {
         findings.push(Finding::new(
            "copies-friend",
            Severity::High,
            format!("Uses the name of your friend {friend}, but is a different account."),
         ));
         break;
      }
   }
   if names.iter().any(|name| looks_like_discord_staff(name)) {
      findings.push(Finding::new(
         "fake-staff",
         Severity::High,
         "Pretends to be Discord staff. Discord never sends friend requests.",
      ));
   }
   if days < 30 && input.mutual_servers == 0 {
      let age = if days < 1 {
         "brand-new".to_owned()
      } else {
         format!("{days}-day-old")
      };
      findings.push(Finding::new(
         "new-stranger",
         Severity::Medium,
         format!("A {age} account with no server in common with you."),
      ));
   }
   findings
}
