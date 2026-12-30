use std::collections::HashSet;

use velacord_sdk::{
   Tree,
   app,
   data::mark,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
   screen,
};

const DM: u64 = 1;
const GROUP_CHAT: u64 = 3;
const UNREAD_LIMIT: usize = 5_000;

velacord_sdk::options! {
   affect = one_of Affect {
      *Both "Direct messages and group chats",
      User "Only direct messages",
      Group "Only group chats",
   },
      "Where to apply",
      "Which kind of private chat gets only one ping";

   allow_mentions = switch(off),
      "Always ping for @mentions",
      "Messages that mention you still ping every time";

   allow_everyone = switch(off),
      "Always ping for @everyone",
      "Messages with @everyone or @here in group chats still ping every time";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Acked,
   AckSent,
}

struct Held {
   _created: Listener,
   _acked:   Option<Listener>,
   _sent:    rest::Watch,
}

velacord_sdk::memory! {
   HELD: Option<Held>;
   PINGED: HashSet<u64>;
}

fn applies(affect: Affect, kind: Option<u64>) -> bool {
   match (affect, kind) {
      (_, Some(kind)) if kind != DM && kind != GROUP_CHAT => false,
      (Affect::Both, _) => true,
      (Affect::User, kind) => kind == Some(DM),
      (Affect::Group, kind) => kind == Some(GROUP_CHAT),
   }
}

fn mentions_me(message: &Tree, me: u64) -> bool {
   message
      .list("mentions")
      .iter()
      .any(|user| user.id("id") == Some(me))
}

fn set_as_read(channel: u64) {
   PINGED.with_borrow_mut(|pinged| pinged.remove(&channel));
}

fn first_ping(channel: u64) -> bool {
   PINGED.with_borrow_mut(|pinged| {
      if pinged.len() >= UNREAD_LIMIT {
         pinged.clear();
      }
      pinged.insert(channel)
   })
}

struct OnePingPerDm;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Pings you only once for unread private messages until you read them",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for OnePingPerDm {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let created = events::listen_first(Hook::Created, Event::MessageCreate, all)?;
      let acked = events::listen(Hook::Acked, "MESSAGE_ACK", all).ok();
      let sent = rest::follow(
         Hook::AckSent,
         &Route::to(Target::Around(("/channels/".to_owned(), "/ack".to_owned())))
            .only(Method::Post),
      );
      HELD.set(Some(Held {
         _created: created,
         _acked:   acked,
         _sent:    sent,
      }));
      Ok(())
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      if tag != Hook::Created || payload.guild().is_some() {
         return true;
      }
      let Some(channel) = payload.channel() else {
         return true;
      };
      let me = app::me();
      if me.is_some() && payload.author() == me {
         set_as_read(channel);
         return true;
      }
      let json = payload;
      let options = Options::load();
      if !applies(options.affect, json.id("channel_type")) {
         return true;
      }
      let mentioned = me.is_some_and(|me| mentions_me(&json, me));
      let everyone = json.truth("mention_everyone").unwrap_or(false);
      let first = first_ping(channel);
      if first || (options.allow_mentions && mentioned) || (options.allow_everyone && everyone) {
         return true;
      }
      if let Some(message) = payload.message() {
         let _ = message.set_marks(message.marks() | mark::SILENT);
      }
      true
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag != Hook::Acked {
         return;
      }
      let channel = payload.channel().or_else(|| payload.channel());
      if let Some(channel) = channel {
         set_as_read(channel);
      }
   }

   async fn answered(_tag: Hook, request: Request, status: u16, _body: &Tree) {
      if !(200..300).contains(&status) {
         return;
      }
      let channel = request.channel.or_else(|| {
         request
            .path
            .strip_prefix("/channels/")?
            .split('/')
            .next()?
            .parse()
            .ok()
      });
      if let Some(channel) = channel {
         set_as_read(channel);
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      screen::toast("Saved");
   }
}
