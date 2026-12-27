mod clock;

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord::plugin::{
   entities::Message,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      now,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      find_message,
      sql,
   },
   ui::{
      Decorator,
      Glyph,
      GlyphArt,
      Piece,
      Rendered,
      current_place,
      decorate,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const MOST_MESSAGES: usize = 6000;
const MOST_MEMBERS: usize = 20_000;
const RED: u32 = 0xFFF2_3F43;
const TIMEOUT_END: &str = "communication_disabled_until";
const CLOCK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2.6" stroke-linecap="round"><circle cx="12" cy="12" r="8.5"/><line x1="12" y1="12" x2="12" y2="7.5"/><line x1="12" y1="12" x2="15" y2="13.8"/></svg>"##;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Header,
   Written,
   MemberChanged,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Member {
   guild: u64,
   user:  u64,
}

#[derive(Default)]
struct State {
   writers:   HashMap<u64, Option<Member>>,
   oldest:    VecDeque<u64>,
   ends:      HashMap<Member, Option<u64>>,
   asked:     HashSet<u64>,
   headers:   Option<Decorator>,
   listeners: Vec<Subscription>,
}

impl State {
   fn note_writer(&mut self, message: u64, writer: Option<Member>) {
      if self.writers.insert(message, writer).is_some() {
         return;
      }
      self.oldest.push_back(message);
      if self.oldest.len() > MOST_MESSAGES
         && let Some(message) = self.oldest.pop_front()
      {
         self.writers.remove(&message);
      }
   }

   fn note_end(&mut self, member: Member, end: Option<u64>) {
      if self.ends.len() >= MOST_MEMBERS {
         self.ends.clear();
      }
      let before = self.ends.insert(member, end).flatten();
      if before.is_none() && end.is_none() {
         return;
      }
      let Some(headers) = &self.headers else {
         return;
      };
      for (message, writer) in &self.writers {
         if *writer == Some(member) {
            headers.invalidate(Some(*message));
         }
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn end_in(member: &Value) -> Option<Option<u64>> {
   let end = member.get(TIMEOUT_END)?;
   Some(end.text().and_then(|stamp| clock::unix_ms(&stamp)))
}

fn text_in(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Null | Cell::Integer(_) | Cell::Real(_) => None,
   }
}

async fn first_row(query: &str, key: String) -> Option<Vec<Cell>> {
   match sql(query.to_owned(), vec![key]).await {
      Ok(found) => found.rows.into_iter().next(),
      Err(err) => {
         write(Level::Warn, &format!("Discord's saved data can't be read: {err}"));
         None
      },
   }
}

async fn server_of(channel: u64) -> Option<u64> {
   let row = first_row(
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
      format!("%:{channel:020}"),
   )
   .await;
   if let Some(row) = row {
      let key = text_in(row.first())?;
      let guild = key.split(':').next()?.parse::<u64>().ok()?;
      return (guild != 0).then_some(guild);
   }
   let place = current_place();
   place.guild.filter(|_| place.channel == Some(channel))
}

async fn writer_of(message: &Message) -> Option<Member> {
   let user = message.author()?.id()?;
   let guild = match message.guild() {
      Some(guild) => guild,
      None => server_of(message.channel()?).await?,
   };
   Some(Member { guild, user })
}

async fn look_up(member: Member) {
   let Member { guild, user } = member;
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.communication_disabled_until') FROM members \
       WHERE k = ? LIMIT 1",
      format!("{guild:020}:{user:020}"),
   )
   .await;
   if let Some(row) = row {
      let end = text_in(row.first()).and_then(|stamp| clock::unix_ms(&stamp));
      STATE.with_borrow_mut(|state| state.note_end(member, end));
   }
}

fn piece(text: String, icons: Vec<Glyph>) -> Piece {
   Piece {
      text,
      color: Some(RED),
      icons,
   }
}

struct ShowTimeoutDuration;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway],
   description: "When someone is in timeout, the time until they can write again shows next to their name in chat",
   version: "0.2.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ShowTimeoutDuration {
   async fn init() -> Result<(), String> {
      let headers = decorate(Hook::Header.into(), Decoration::MessageHeader.name(), 0)?;
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let listeners = vec![
         subscribe(Hook::Written.into(), Event::MessageCreate.name(), everywhere)?,
         subscribe(Hook::MemberChanged.into(), Event::GuildMemberUpdate.name(), everywhere)?,
      ];
      STATE.with_borrow_mut(|state| {
         state.headers = Some(headers);
         state.listeners = listeners;
      });
      Ok(())
   }

   fn render(_tag: Hook, message: u64) -> Option<Rendered> {
      STATE.with_borrow_mut(|state| {
         let end = match state.writers.get(&message) {
            Some(None) => return None,
            Some(Some(member)) => state.ends.get(member).copied(),
            None => None,
         };
         let Some(end) = end else {
            if state.asked.insert(message) {
               defer(Hook::Header.into(), message);
            }
            return None;
         };
         let left = clock::time_left(end?, now())?;
         let clock = Glyph {
            art:   GlyphArt::Svg(CLOCK.to_owned()),
            color: Some(RED),
            uri:   None,
         };
         Some(Rendered {
            pieces: vec![piece(String::new(), vec![clock]), piece(left, Vec::new())],
            tint:   None,
         })
      })
   }

   async fn deferred(_tag: Hook, id: u64) {
      let known = STATE.with_borrow(|state| state.writers.get(&id).copied());
      let writer = match known {
         Some(writer) => writer,
         None => match find_message(id).await {
            Some(message) => {
               let writer = writer_of(&message).await;
               STATE.with_borrow_mut(|state| state.note_writer(id, writer));
               writer
            },
            None => None,
         },
      };
      if let Some(member) = writer {
         look_up(member).await;
      }
      STATE.with_borrow_mut(|state| state.asked.remove(&id));
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let Some(guild) = payload.guild() else {
         return;
      };
      let json = payload.json();
      if tag == Hook::Written {
         let (Some(id), Some(user)) = (payload.id(), payload.author()) else {
            return;
         };
         let member = Member { guild, user };
         let end = json.get("member").as_ref().and_then(end_in);
         STATE.with_borrow_mut(|state| {
            state.note_writer(id, Some(member));
            if let Some(end) = end {
               state.note_end(member, end);
            }
         });
         return;
      }
      let user = json.get("user").and_then(|user| user.get("id")?.unsigned());
      if let (Some(user), Some(end)) = (user, end_in(&json)) {
         STATE.with_borrow_mut(|state| state.note_end(Member { guild, user }, end));
      }
   }
}
