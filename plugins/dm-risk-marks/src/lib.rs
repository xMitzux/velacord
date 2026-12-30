use std::collections::{
   BTreeMap,
   HashMap,
   HashSet,
};

use velacord_sdk::{
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
   },
   lists,
   lists::{
      Label,
      RuleSet,
      Which,
   },
   names,
   past,
};

const ONE_DAY: u64 = 86_400_000;
const AMBER: u32 = 0xFFF0_B232;
const DM_KEYS: &str = "00000000000000000000:%";
const FRIEND: u64 = 1;
const OUTGOING_REQUEST: u64 = 4;
const OFFICIAL_ACCOUNTS: [u64; 1] = [643_945_264_868_098_049];
const INVITE_PARTS: [&str; 4] = [
   "discord.gg/",
   "discord.com/invite/",
   "discordapp.com/invite/",
   "discord.me/",
];
const HARMLESS_HOSTS: [&str; 8] = [
   "://cdn.discordapp.com/",
   "://media.discordapp.net/",
   "://discord.com/channels/",
   "://discordapp.com/channels/",
   "://tenor.com/",
   "://media.tenor.com/",
   "://giphy.com/",
   "://media.giphy.com/",
];

impl Young {
   const fn days(self) -> u64 {
      match self {
         Self::Week => 7,
         Self::Month => 30,
         Self::Quarter => 90,
      }
   }
}

velacord_sdk::options! {
   young = one_of Young {
      Week as "7" "7 days",
      *Month as "30" "30 days",
      Quarter as "90" "90 days",
   },
      "Count an account as new when younger than",
      "People who are not your friends get a warning while their account is this new";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Created,
   RelationAdded,
   RelationChanged,
   RelationRemoved,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sent {
   Link,
   Invite,
}

#[derive(Default)]
struct State {
   people:  HashMap<u64, u64>,
   known:   HashSet<u64>,
   ignored: HashSet<u64>,
   sent:    HashMap<u64, Sent>,
   young:   u64,
   rules:   Option<RuleSet>,
   shown:   Vec<(u64, String)>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn sent_in(content: &str) -> Option<Sent> {
   let lower = content.to_lowercase();
   if INVITE_PARTS.iter().any(|part| lower.contains(part)) {
      return Some(Sent::Invite);
   }
   let mut rest = lower.as_str();
   while let Some(found) = rest.find("://") {
      let link = &rest[found..];
      if !HARMLESS_HOSTS.iter().any(|host| link.starts_with(host)) {
         return Some(Sent::Link);
      }
      rest = &rest[found + 3..];
   }
   None
}

async fn direct_messages() -> HashMap<u64, u64> {
   let query = "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') FROM \
                channels WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), '$.type') = 1";
   match past::ask(query.to_owned(), vec![DM_KEYS.to_owned()]).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| Some((row.id(0)?, row.id(1)?)))
            .collect()
      },
      Err(err) => {
         app::warn(&format!("reading direct messages: {err}"));
         HashMap::new()
      },
   }
}

async fn known_people() -> HashSet<u64> {
   let known = names::tied(&[names::FRIEND, names::ASKED_BY_ME]).await;
   known.unwrap_or_default()
}

async fn official_or_bots() -> HashSet<u64> {
   let query = "SELECT k FROM users WHERE json_extract(CAST(v AS TEXT), '$.system') = 1 OR \
                json_extract(CAST(v AS TEXT), '$.bot') = 1";
   let mut found = OFFICIAL_ACCOUNTS.into_iter().collect::<HashSet<_>>();
   match past::ask(query.to_owned(), Vec::new()).await {
      Ok(rows) => found.extend(rows.rows.iter().filter_map(|row| row.id(0))),
      Err(err) => app::warn(&format!("reading official accounts: {err}")),
   }
   found
}

async fn links_sent(people: &HashMap<u64, u64>) -> HashMap<u64, Sent> {
   let query = "SELECT substr(k, 1, 20), json_extract(CAST(v AS TEXT), '$.author.id'), \
                json_extract(CAST(v AS TEXT), '$.content') FROM messages WHERE substr(k, 1, 20) \
                IN (SELECT substr(k, 22) FROM channels WHERE k LIKE ? AND \
                json_extract(CAST(v AS TEXT), '$.type') = 1) AND (json_extract(CAST(v AS TEXT), \
                '$.content') LIKE '%://%' OR json_extract(CAST(v AS TEXT), '$.content') LIKE \
                '%discord.gg/%' OR json_extract(CAST(v AS TEXT), '$.content') LIKE '%discord.me/%')";
   let rows = match past::ask(query.to_owned(), vec![DM_KEYS.to_owned()]).await {
      Ok(rows) => rows,
      Err(err) => {
         app::warn(&format!("reading links in direct messages: {err}"));
         return HashMap::new();
      },
   };
   let mut sent = HashMap::new();
   for row in &rows.rows {
      let (Some(channel), Some(author)) = (row.id(0), row.id(1)) else {
         continue;
      };
      if people.get(&channel) != Some(&author) {
         continue;
      }
      if let Some(kind) = sent_in(&row.any_text(2).unwrap_or_default()) {
         let best = sent
            .get(&author)
            .copied()
            .map_or(kind, |before: Sent| before.max(kind));
         sent.insert(author, best);
      }
   }
   sent
}

fn warning(new_account: bool, sent: Option<Sent>) -> Option<String> {
   let link = sent.map(|sent| {
      match sent {
         Sent::Invite => "sent an invite",
         Sent::Link => "sent a link",
      }
   });
   match (new_account, link) {
      (true, Some(link)) => Some(format!("⚠ new account · {link}")),
      (true, None) => Some("⚠ new account".to_owned()),
      (false, Some(link)) => Some(format!("⚠ {link}")),
      (false, None) => None,
   }
}

fn publish() {
   let at = app::clock();
   let me = app::me();
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let wanted = state
         .people
         .values()
         .filter(|user| {
            Some(**user) != me && !state.known.contains(user) && !state.ignored.contains(user)
         })
         .filter_map(|user| {
            let created = clock::made(*user);
            let new_account = at.saturating_sub(created) < state.young * ONE_DAY;
            Some((*user, warning(new_account, state.sent.get(user).copied())?))
         })
         .collect::<BTreeMap<_, _>>()
         .into_iter()
         .collect::<Vec<_>>();
      if wanted == state.shown {
         return;
      }
      let marks = wanted
         .iter()
         .map(|(user, text)| {
            Label {
               about: *user,
               text:  text.clone(),
               color: Some(AMBER),
            }
         })
         .collect::<Vec<_>>();
      match rules.label(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => app::warn(&format!("showing DM warnings: {}", err.name())),
      }
   });
}

async fn reload() {
   let people = direct_messages().await;
   let known = known_people().await;
   let ignored = official_or_bots().await;
   let sent = links_sent(&people).await;
   STATE.with_borrow_mut(|state| {
      state.people = people;
      state.known = known;
      state.ignored = ignored;
      state.sent = sent;
   });
   publish();
}

async fn arrived(payload: &Heard) {
   if payload.guild().is_some() {
      return;
   }
   let (Some(channel), Some(author)) = (payload.channel(), payload.author()) else {
      return;
   };
   if Some(author) == app::me() {
      return;
   }
   let partner = STATE.with_borrow(|state| state.people.get(&channel).copied());
   let partner = match partner {
      Some(partner) => partner,
      None => {
         let people = direct_messages().await;
         let Some(partner) = people.get(&channel).copied() else {
            return;
         };
         STATE.with_borrow_mut(|state| state.people = people);
         partner
      },
   };
   if partner != author {
      publish();
      return;
   }
   if let Some(kind) = sent_in(&payload.content().unwrap_or_default()) {
      STATE.with_borrow_mut(|state| {
         let best = state
            .sent
            .get(&author)
            .map_or(kind, |before| (*before).max(kind));
         state.sent.insert(author, best);
      });
   }
   publish();
}

fn relation(payload: &Heard, removed: bool) {
   let json = payload;
   let Some(user) = json.id("id") else {
      return;
   };
   let kind = json.id("type");
   let known = !removed && matches!(kind, Some(FRIEND | OUTGOING_REQUEST));
   STATE.with_borrow_mut(|state| {
      if known {
         state.known.insert(user);
      } else {
         state.known.remove(&user);
      }
   });
   publish();
}

struct DmRiskMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Warns you in the DM list about people who are not your friends and have a brand new account or sent you a link",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DmRiskMarks {
   async fn start() -> Result<(), String> {
      if !lists::powers(Which::Chats).mark {
         app::note("this Discord build cannot label the DM list");
         return Ok(());
      }
      let list_rules = lists::rules(Which::Chats).map_err(|err| err.name().to_owned())?;
      events::watch([
         (Hook::Ready, Event::Ready),
         (Hook::Created, Event::MessageCreate),
         (Hook::RelationAdded, Event::RelationshipAdd),
         (Hook::RelationChanged, Event::RelationshipUpdate),
         (Hook::RelationRemoved, Event::RelationshipRemove),
      ]);
      let young = Options::load().young.days();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.young = young;
         state.shown.clear();
      });
      reload().await;
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.young = options.young.days());
      publish();
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Ready => reload().await,
         Hook::Created => arrived(payload).await,
         Hook::RelationAdded | Hook::RelationChanged => relation(payload, false),
         Hook::RelationRemoved => relation(payload, true),
      }
   }
}
