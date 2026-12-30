use std::collections::{
   HashMap,
   HashSet,
   VecDeque,
};

use velacord_sdk::{
   Hold,
   Message,
   Tree,
   app,
   clock,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks,
   marks::{
      Drawing,
      Marker,
      Piece,
      Place,
      Symbol,
   },
   past,
   screen,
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
   writers: HashMap<u64, Option<Member>>,
   oldest:  VecDeque<u64>,
   ends:    HashMap<Member, Option<u64>>,
   asked:   HashSet<u64>,
   headers: Option<Marker>,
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
            headers.refresh(Some(*message));
         }
      }
   }
}

velacord_sdk::memory! {
   STATE: State;
}

fn end_in(member: &Tree) -> Option<Option<u64>> {
   let end = member.at(TIMEOUT_END)?;
   Some(end.as_text().and_then(|stamp| clock::read(&stamp)))
}

async fn server_of(channel: u64) -> Option<u64> {
   let row = past::find("SELECT k FROM channels WHERE k LIKE ? LIMIT 1", vec![
      format!("%:{channel:020}"),
   ])
   .await;
   if let Some(row) = row {
      let key = row.any_text(0)?;
      let guild = key.split(':').next()?.parse::<u64>().ok()?;
      return (guild != 0).then_some(guild);
   }
   let place = screen::here();
   place.guild.filter(|_| place.channel == Some(channel))
}

async fn writer_of(message: &Message) -> Option<Member> {
   let user = message.at("author")?.id("id")?;
   let guild = match message.guild() {
      Some(guild) => guild,
      None => server_of(message.channel()?).await?,
   };
   Some(Member { guild, user })
}

async fn search_for(member: Member) {
   let Member { guild, user } = member;
   let row = past::find(
      "SELECT json_extract(CAST(v AS TEXT), '$.communication_disabled_until') FROM members \
       WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}:{user:020}")],
   )
   .await;
   if let Some(row) = row {
      let end = row.any_text(0).and_then(|stamp| clock::read(&stamp));
      STATE.with_borrow_mut(|state| state.note_end(member, end));
   }
}

struct ShowTimeoutDuration;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "When someone is in timeout, the time until they can write again shows next to their name in chat",
   version: "0.2.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ShowTimeoutDuration {
   async fn start() -> Result<(), String> {
      let headers = marks::add(Hook::Header, Place::MessageHeader, 0)?;
      let everywhere = Only::ALL;
      events::listen(Hook::Written, Event::MessageCreate, everywhere).hold()?;
      events::listen(Hook::MemberChanged, Event::GuildMemberUpdate, everywhere).hold()?;
      STATE.with_borrow_mut(|state| {
         state.headers = Some(headers);
      });
      Ok(())
   }

   fn draw(_tag: Hook, message: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         let end = match state.writers.get(&message) {
            Some(None) => return None,
            Some(Some(member)) => state.ends.get(member).copied(),
            None => None,
         };
         let Some(end) = end else {
            if state.asked.insert(message) {
               app::later(Hook::Header, message);
            }
            return None;
         };
         let left = time_left(end?, app::clock())?;
         let clock = Symbol::svg(CLOCK, RED);
         Some(Drawing::row([
            Piece::icons([clock]).tinted(RED),
            Piece::words(left).tinted(RED),
         ]))
      })
   }

   async fn later(_tag: Hook, id: u64) {
      let known = STATE.with_borrow(|state| state.writers.get(&id).copied());
      let writer = match known {
         Some(writer) => writer,
         None => {
            match past::message(id).await {
               Some(message) => {
                  let writer = writer_of(&message).await;
                  STATE.with_borrow_mut(|state| state.note_writer(id, writer));
                  writer
               },
               None => None,
            }
         },
      };
      if let Some(member) = writer {
         search_for(member).await;
      }
      STATE.with_borrow_mut(|state| state.asked.remove(&id));
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let Some(guild) = payload.guild() else {
         return;
      };
      let json = payload;
      if tag == Hook::Written {
         let (Some(id), Some(user)) = (payload.id("id"), payload.author()) else {
            return;
         };
         let member = Member { guild, user };
         let end = json.at("member").as_ref().and_then(end_in);
         STATE.with_borrow_mut(|state| {
            state.note_writer(id, Some(member));
            if let Some(end) = end {
               state.note_end(member, end);
            }
         });
         return;
      }
      let user = json.id("user/id");
      if let (Some(user), Some(end)) = (user, end_in(&json)) {
         STATE.with_borrow_mut(|state| state.note_end(Member { guild, user }, end));
      }
   }
}

fn time_left(until: u64, now: u64) -> Option<String> {
   let left = until.checked_sub(now).filter(|left| *left > 0)?;
   let minutes = left.div_ceil(clock::MINUTE);
   let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
   Some(match (days, hours, minutes) {
      (0, 0, minutes) => format!("{minutes}m"),
      (0, hours, 0) => format!("{hours}h"),
      (0, hours, minutes) => format!("{hours}h {minutes}m"),
      (days, 0, _) => format!("{days}d"),
      (days, hours, _) => format!("{days}d {hours}h"),
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_two_biggest_units_are_enough() {
      assert_eq!(time_left(1_000, 1_000), None);
      assert_eq!(time_left(1_000, 5_000), None);
      assert_eq!(time_left(1_000, 0).as_deref(), Some("1m"));
      assert_eq!(time_left(135 * clock::MINUTE, 0).as_deref(), Some("2h 15m"));
      assert_eq!(time_left(120 * clock::MINUTE, 0).as_deref(), Some("2h"));
      assert_eq!(time_left(1440 * clock::MINUTE, 0).as_deref(), Some("1d"));
      assert_eq!(time_left(1500 * clock::MINUTE, 0).as_deref(), Some("1d 1h"));
   }
}
