use std::collections::BTreeSet;

use velacord_sdk::{
   Hold,
   ToJson,
   Tree,
   app,
   data::Kind,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   menus,
   menus::{
      Choice,
      On,
      Row,
   },
   names,
   past,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   stay,
   store,
};

const HIDDEN_KEY: &str = "hidden";
const BLOCKED: u64 = 2;
const PAGES_FOR_MORE: usize = 3;
const TIME_FOR_MORE: u64 = 2500;
const PAGE: usize = 100;

velacord_sdk::options! {
   users as "usersToBlock" = people,
      "Hidden people",
      "You can also right-click someone and pick Hide messages";

   hide_blocked as "hideBlockedUsers" = switch(on),
      "Also hide blocked people",
      "Hide people you blocked in Discord the same way";

   hide_typing = switch(on),
      "Hide their typing",
      "Don't show when hidden people are typing";

   reply_look as "blockedReplyDisplay" = one_of ReplyLook {
      *Note "Show a short note",
      Keep "Leave the reply line as it is",
   },
      "Replies to hidden people",
      "What the reply line above a message shows when it answers someone hidden";

   skip_guilds as "guildBlackList" = servers,
      "Servers to leave alone",
      "Nobody is hidden in these servers";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   Typing,
   RelationshipAdd,
   RelationshipUpdate,
   RelationshipRemove,
   MessagesGet,
   Menu,
}

#[derive(Default)]
struct State {
   picked:  BTreeSet<u64>,
   blocked: BTreeSet<u64>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load_picked() -> BTreeSet<u64> {
   store::load::<Tree>(HIDDEN_KEY)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(HIDDEN_KEY, &format!("[{list}]")) {
      app::warn(&format!("saving hidden people: {err:?}"));
   }
}

fn hidden_people() -> BTreeSet<u64> {
   let options = Options::load();
   let mut all = ids_in(&options.users);
   STATE.with_borrow(|state| {
      all.extend(state.picked.iter().copied());
      if options.hide_blocked {
         all.extend(state.blocked.iter().copied());
      }
   });
   all
}

fn hides(user: Option<u64>, guild: Option<u64>) -> bool {
   let Some(user) = user else {
      return false;
   };
   if Some(user) == app::me() {
      return false;
   }
   if guild.is_some_and(|guild| ids_in(&Options::load().skip_guilds).contains(&guild)) {
      return false;
   }
   hidden_people().contains(&user)
}

fn who_wrote(message: &Tree) -> Option<u64> {
   message.author()
}

fn server_it_is_on(message: &Tree) -> Option<u64> {
   message.guild()
}

fn soften_reply(message: &Tree) {
   if Options::load().reply_look != ReplyLook::Note {
      return;
   }
   let Some(referenced) = message.at("referenced_message") else {
      return;
   };
   if referenced.sort() != Kind::Object || !hides(who_wrote(&referenced), server_it_is_on(message))
   {
      return;
   }
   referenced.change("content", "\"Replying to a hidden message\"");
   referenced.change("attachments", "[]");
   referenced.change("embeds", "[]");
}

fn relationship_user(value: &Tree) -> Option<u64> {
   value.id("id").or_else(|| value.id("user/id"))
}

async fn load_blocked() {
   if let Some(blocked) = names::tied(&[names::BLOCKED]).await {
      STATE.with_borrow_mut(|state| state.blocked = blocked.into_iter().collect());
   }
}

async fn purge(users: Vec<u64>) {
   if users.is_empty() {
      return;
   }
   let query = "SELECT CAST(substr(k, 1, 20) AS INTEGER), CAST(substr(k, 22) AS INTEGER) FROM messages \
      WHERE CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) IN (SELECT value FROM json_each(?))";
   let users = users
      .iter()
      .map(u64::to_string)
      .collect::<Vec<_>>()
      .to_json();
   for row in past::rows(query, vec![users]).await {
      if let (Some(channel), Some(message)) = (row.id(0), row.id(1))
         && events::remove_message(channel, message, None).is_err()
      {
         return;
      }
   }
}

fn visible(page: &[Tree]) -> Vec<Tree> {
   let mut shown = Vec::with_capacity(page.len());
   for message in page {
      if !hides(who_wrote(message), server_it_is_on(message)) {
         soften_reply(message);
         shown.extend(message.copy());
      }
   }
   shown
}

fn edge_ids(page: &[Tree]) -> (Option<u64>, Option<u64>) {
   let id = |message: Option<&Tree>| message?.id("id");
   (id(page.first()), id(page.last()))
}

async fn top_up(channel: u64, before: bool, page: &[Tree], wanted: usize) -> Option<Vec<Tree>> {
   let started = app::clock();
   let mut kept = visible(page);
   let (mut first, mut last) = edge_ids(page);
   let mut last_len = page.len();
   for _ in 0..PAGES_FOR_MORE {
      if kept.len() >= wanted || last_len < PAGE.min(wanted) {
         break;
      }
      if app::clock().saturating_sub(started) > TIME_FOR_MORE {
         return None;
      }
      let anchor = if before { last } else { first }?;
      let direction = if before { "before" } else { "after" };
      let response = rest::get(format!(
         "/channels/{channel}/messages?limit={PAGE}&{direction}={anchor}"
      ))
      .await
      .ok()?;
      if !(200..300).contains(&response.status) {
         return None;
      }
      let items = response
         .body
         .tree()
         .filter(|answer| answer.sort() == Kind::List)?
         .items();
      (first, last) = edge_ids(&items);
      last_len = items.len();
      let more_kept = visible(&items);
      if before {
         kept.extend(more_kept);
      } else {
         let mut joined = more_kept;
         joined.extend(kept);
         kept = joined;
      }
      if last_len < PAGE {
         break;
      }
   }
   if before {
      kept.truncate(wanted);
   } else {
      let start = kept.len().saturating_sub(wanted);
      kept.drain(..start);
   }
   Some(kept)
}

fn array_text(items: &[Tree]) -> String {
   format!(
      "[{}]",
      items
         .iter()
         .map(|it| it.json(false))
         .collect::<Vec<_>>()
         .join(",")
   )
}

fn row_for_menu() -> Row {
   Row::new("Hide messages", "EyeSlash").asking().with(vec![
      Choice::new("Hide this person").icon("EyeSlash").risky(),
   ])
}

struct ClientSideBlock;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Hides the messages and typing of a person on your side only, without blocking or ignoring them",
   warning: "Saves the IDs of the people you hide on this PC. Hiding also removes their messages from the copy of chats that Discord keeps on this PC. Their voice, profile, member list entry and reactions stay visible",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ClientSideBlock {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen_first(Hook::Created, Event::MessageCreate, all).needed("no message events")?;
      events::listen_first(Hook::Updated, Event::MessageUpdate, all).needed("no message events")?;
      events::listen_first(Hook::Typing, Event::TypingStart, all).offer("typing is not filtered");
      events::watch([
         (Hook::RelationshipAdd, Event::RelationshipAdd),
         (Hook::RelationshipUpdate, Event::RelationshipUpdate),
         (Hook::RelationshipRemove, Event::RelationshipRemove),
      ]);
      stay(rest::hold_answers(
         Hook::MessagesGet,
         &Route::to(Endpoint::Messages).only(Method::Get),
      ));
      menus::add(Hook::Menu, On::Person, &row_for_menu())
         .offer("the menu of people stays without its row");
      let picked = load_picked();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
      });
      load_blocked().await;
      purge(hidden_people().into_iter().collect()).await;
      Ok(())
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      match tag {
         Hook::Created | Hook::Updated => {
            if hides(
               payload.author().or_else(|| who_wrote(payload)),
               payload.guild(),
            ) {
               return false;
            }
            soften_reply(payload);
            true
         },
         Hook::Typing => {
            let json = payload;
            let user = json.id("user_id");
            if Options::load().hide_typing && hides(user, payload.guild()) {
               false
            } else {
               true
            }
         },
         _ => true,
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      let Some(user) = relationship_user(&json) else {
         return;
      };
      let blocked = tag != Hook::RelationshipRemove && json.id("type") == Some(BLOCKED);
      STATE.with_borrow_mut(|state| {
         if blocked {
            state.blocked.insert(user);
         } else {
            state.blocked.remove(&user);
         }
      });
      if blocked && Options::load().hide_blocked {
         purge(vec![user]).await;
      }
   }

   async fn held(_tag: Hook, request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) {
         return None;
      }
      if body.sort() != Kind::List {
         return None;
      }
      let page = body.items();
      let kept = visible(&page);
      let replies_changed = page.iter().any(|message| {
         message
            .at("referenced_message")
            .is_some_and(|referenced| hides(who_wrote(&referenced), server_it_is_on(message)))
      });
      if kept.len() == page.len() && !replies_changed {
         return None;
      }
      let limit = rest::asked(&request.query, "limit")
         .and_then(|value| value.parse::<usize>().ok())
         .unwrap_or(50);
      let refilled = match request.channel {
         Some(channel)
            if kept.len() < page.len()
               && page.len() >= limit
               && rest::asked(&request.query, "around").is_none() =>
         {
            let before = rest::asked(&request.query, "after").is_none();
            top_up(channel, before, &page, page.len()).await
         },
         _ => None,
      };
      Some((status, array_text(&refilled.unwrap_or(kept))))
   }

   fn row_fits(_tag: Hook, _target: On, id: u64) -> bool {
      Some(id) != app::me()
   }

   fn row_children(_tag: Hook, _target: On, id: u64) -> Vec<Choice> {
      let hidden = STATE.with_borrow(|state| state.picked.contains(&id));
      vec![
         Choice::new(
            if hidden {
               "Show this person again"
            } else {
               "Hide this person"
            }
            .to_owned(),
         )
         .risky_if(!hidden),
      ]
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      if ids_in(&Options::load().users).contains(&id) {
         screen::toast(
            "This person is in the plugin settings. Remove them there to show them again",
         );
         return;
      }
      let hidden = STATE.with_borrow_mut(|state| {
         let hidden = if state.picked.remove(&id) {
            false
         } else {
            state.picked.insert(id);
            true
         };
         save_picked(&state.picked);
         hidden
      });
      if hidden {
         purge(vec![id]).await;
         screen::toast("They're hidden now, and so is all they write");
      } else {
         screen::toast("Shown again. Reopen a channel to see their messages");
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      purge(hidden_people().into_iter().collect()).await;
   }
}
