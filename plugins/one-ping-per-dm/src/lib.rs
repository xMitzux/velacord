use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
      observe,
   },
   entities::{
      Body,
      MessageFlags,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::Value,
   rewrite::intercept,
   ui::toast,
};
use velacord_sdk::Event;

const DM: u64 = 1;
const GROUP_DM: u64 = 3;
const UNREAD_LIMIT: usize = 5_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Affect {
   #[choice(value = "both", label = "Direct messages and group chats")]
   Both,
   #[choice(value = "user", label = "Only direct messages")]
   User,
   #[choice(value = "group", label = "Only group chats")]
   Group,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "affect",
      title = "Where to apply",
      description = "Which kind of private chat gets only one ping",
      default = Affect::Both
   )]
   affect:         Affect,
   #[setting(
      key = "allowMentions",
      title = "Always ping for @mentions",
      description = "Messages that mention you still ping every time",
      default = false
   )]
   allow_mentions: bool,
   #[setting(
      key = "allowEveryone",
      title = "Always ping for @everyone",
      description = "Messages with @everyone or @here in group chats still ping every time",
      default = false
   )]
   allow_everyone: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Acked,
   AckSent,
}

struct Held {
   _created: Subscription,
   _acked:   Option<Subscription>,
   _sent:    Interceptor,
}

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static PINGED: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn id_in(value: &Value, key: &str) -> Option<u64> {
   value.get(key).and_then(|id| id.unsigned())
}

fn applies(affect: Affect, kind: Option<u64>) -> bool {
   match (affect, kind) {
      (_, Some(kind)) if kind != DM && kind != GROUP_DM => false,
      (Affect::Both, _) => true,
      (Affect::User, kind) => kind == Some(DM),
      (Affect::Group, kind) => kind == Some(GROUP_DM),
   }
}

fn mentions_me(message: &Value, me: u64) -> bool {
   message
      .get("mentions")
      .map(|mentions| mentions.items())
      .unwrap_or_default()
      .iter()
      .any(|user| id_in(user, "id") == Some(me))
}

fn mark_read(channel: u64) {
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
   settings: Options,
   tags: Hook,
   grants: [rewrite, discord_read],
   description: "Pings you only once for unread private messages until you read them",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for OnePingPerDm {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let created = intercept(Hook::Created.into(), Event::MessageCreate.name(), all)?;
      let acked = subscribe(Hook::Acked.into(), "MESSAGE_ACK", all).ok();
      let sent = observe(Hook::AckSent.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/channels/".to_owned(),
            suffix: Some("/ack".to_owned()),
         }),
      });
      HELD.set(Some(Held {
         _created: created,
         _acked:   acked,
         _sent:    sent,
      }));
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      if tag != Hook::Created || payload.guild().is_some() {
         return Verdict::Keep;
      }
      let Some(channel) = payload.channel() else {
         return Verdict::Keep;
      };
      let me = current_user();
      if me.is_some() && payload.author() == me {
         mark_read(channel);
         return Verdict::Keep;
      }
      let json = payload.json();
      let options = Options::load();
      if !applies(options.affect, id_in(&json, "channel_type")) {
         return Verdict::Keep;
      }
      let mentioned = me.is_some_and(|me| mentions_me(&json, me));
      let everyone = json
         .get("mention_everyone")
         .and_then(|everyone| everyone.boolean())
         .unwrap_or(false);
      let first = first_ping(channel);
      if first || (options.allow_mentions && mentioned) || (options.allow_everyone && everyone) {
         return Verdict::Keep;
      }
      if let Some(message) = payload.message() {
         let _ = message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS);
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag != Hook::Acked {
         return;
      }
      let channel = payload
         .channel()
         .or_else(|| id_in(&payload.json(), "channel_id"));
      if let Some(channel) = channel {
         mark_read(channel);
      }
   }

   async fn discord_response(_tag: Hook, request: Request, status: u16, _body: &Body) {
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
         mark_read(channel);
      }
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      toast("Saved");
   }
}
