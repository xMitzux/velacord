use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      HashMap,
      HashSet,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
   json::Value,
   lists::{
      Mark,
      Marked,
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};
use velacord_sdk::Event;

const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const DAY_MS: u64 = 86_400_000;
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

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Young {
   #[choice(value = "7", label = "7 days")]
   Week,
   #[default]
   #[choice(value = "30", label = "30 days")]
   Month,
   #[choice(value = "90", label = "90 days")]
   Quarter,
}

impl Young {
   const fn days(self) -> u64 {
      match self {
         Self::Week => 7,
         Self::Month => 30,
         Self::Quarter => 90,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "young",
      title = "Count an account as new when younger than",
      description = "People who are not your friends get a warning while their account is this new",
      default = Young::Month
   )]
   young: Young,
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
   rules:   Option<Rules>,
   shown:   Vec<(u64, String)>,
   hooks:   Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   cell_text(cell)?.trim().parse().ok()
}

fn id_of(value: &Value) -> Option<u64> {
   value
      .text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.unsigned())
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
   match sql(query.to_owned(), vec![DM_KEYS.to_owned()]).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| Some((cell_id(row.first())?, cell_id(row.get(1))?)))
            .collect()
      },
      Err(err) => {
         write(Level::Warn, &format!("reading direct messages: {err}"));
         HashMap::new()
      },
   }
}

async fn known_people() -> HashSet<u64> {
   let query = "SELECT k, json_extract(CAST(v AS TEXT), '$.user_id'), \
                json_extract(CAST(v AS TEXT), '$.type') FROM relationships";
   match sql(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter(|row| matches!(cell_id(row.get(2)), Some(FRIEND | OUTGOING_REQUEST)))
            .filter_map(|row| cell_id(row.get(1)).or_else(|| cell_id(row.first())))
            .collect()
      },
      Err(err) => {
         write(Level::Warn, &format!("reading friends: {err}"));
         HashSet::new()
      },
   }
}

async fn official_or_bots() -> HashSet<u64> {
   let query = "SELECT k FROM users WHERE json_extract(CAST(v AS TEXT), '$.system') = 1 OR \
                json_extract(CAST(v AS TEXT), '$.bot') = 1";
   let mut found = OFFICIAL_ACCOUNTS.into_iter().collect::<HashSet<_>>();
   match sql(query.to_owned(), Vec::new()).await {
      Ok(rows) => found.extend(rows.rows.iter().filter_map(|row| cell_id(row.first()))),
      Err(err) => write(Level::Warn, &format!("reading official accounts: {err}")),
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
   let rows = match sql(query.to_owned(), vec![DM_KEYS.to_owned()]).await {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Warn, &format!("reading links in direct messages: {err}"));
         return HashMap::new();
      },
   };
   let mut sent = HashMap::new();
   for row in &rows.rows {
      let (Some(channel), Some(author)) = (cell_id(row.first()), cell_id(row.get(1))) else {
         continue;
      };
      if people.get(&channel) != Some(&author) {
         continue;
      }
      if let Some(kind) = sent_in(&cell_text(row.get(2)).unwrap_or_default()) {
         let best = sent.get(&author).copied().map_or(kind, |before: Sent| before.max(kind));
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
   let at = now();
   let me = current_user();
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
            let created = (user >> 22) + DISCORD_EPOCH_MS;
            let new_account = at.saturating_sub(created) < state.young * DAY_MS;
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
            Marked {
               id:   *user,
               mark: Mark {
                  text:  text.clone(),
                  color: Some(AMBER),
               },
            }
         })
         .collect::<Vec<_>>();
      match rules.mark(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => write(Level::Warn, &format!("showing DM warnings: {}", err.name())),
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

async fn arrived(payload: &Payload) {
   if payload.guild().is_some() {
      return;
   }
   let (Some(channel), Some(author)) = (payload.channel(), payload.author()) else {
      return;
   };
   if Some(author) == current_user() {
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
         let best = state.sent.get(&author).map_or(kind, |before| (*before).max(kind));
         state.sent.insert(author, best);
      });
   }
   publish();
}

fn relation(payload: &Payload, removed: bool) {
   let json = payload.json();
   let Some(user) = json.get("id").as_ref().and_then(id_of) else {
      return;
   };
   let kind = json.get("type").and_then(|kind| kind.unsigned());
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
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Warns you in the DM list about people who are not your friends and have a brand new account or sent you a link",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for DmRiskMarks {
   async fn init() -> Result<(), String> {
      if !abilities(SideList::DirectMessages).mark {
         write(Level::Info, "this Discord build cannot label the DM list");
         return Ok(());
      }
      let list_rules = rules_for(SideList::DirectMessages).map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [
         (Hook::Ready, Event::Ready),
         (Hook::Created, Event::MessageCreate),
         (Hook::RelationAdded, Event::RelationshipAdd),
         (Hook::RelationChanged, Event::RelationshipUpdate),
         (Hook::RelationRemoved, Event::RelationshipRemove),
      ]
      .into_iter()
      .filter_map(|(hook, event)| {
         subscribe(hook.into(), event.name(), all)
            .inspect_err(|err| write(Level::Warn, &format!("no {} events: {err:?}", event.name())))
            .ok()
      })
      .collect();
      let young = Options::load().young.days();
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.hooks = hooks;
         state.young = young;
         state.shown.clear();
      });
      reload().await;
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.young = options.young.days());
      publish();
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Ready => reload().await,
         Hook::Created => arrived(payload).await,
         Hook::RelationAdded | Hook::RelationChanged => relation(payload, false),
         Hook::RelationRemoved => relation(payload, true),
      }
   }
}

