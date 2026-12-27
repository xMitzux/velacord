use std::cell::RefCell;

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   rewrite::intercept,
};
use velacord_sdk::Api;

const FINERY: [&str; 8] = [
   "avatar_decoration",
   "avatar_decoration_data",
   "collectibles",
   "display_name_styles",
   "popout_animation_particle_type",
   "profile_effect",
   "profile_effect_id",
   "theme_colors",
];

const SIGN_IN: [&str; 2] = ["READY", "READY_SUPPLEMENTAL"];

const PEOPLE: [&str; 17] = [
   "USER_UPDATE",
   "PRESENCE_UPDATE",
   "RELATIONSHIP_ADD",
   "RELATIONSHIP_UPDATE",
   "CHANNEL_CREATE",
   "CHANNEL_UPDATE",
   "CHANNEL_RECIPIENT_ADD",
   "GUILD_CREATE",
   "GUILD_MEMBER_ADD",
   "GUILD_MEMBER_UPDATE",
   "GUILD_MEMBERS_CHUNK",
   "GUILD_MEMBER_LIST_UPDATE",
   "PASSIVE_UPDATE_V2",
   "THREAD_MEMBERS_UPDATE",
   "MESSAGE_REACTION_ADD",
   "TYPING_START",
   "VOICE_STATE_UPDATE",
];

const MESSAGES: [&str; 2] = ["MESSAGE_CREATE", "MESSAGE_UPDATE"];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   SignIn,
   People,
   Message,
   Answer,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "keepOwn",
      title = "Keep my own",
      description = "You still see the decoration on your own profile. Restart Discord after a change",
      default = true
   )]
   keep_own: bool,
}

thread_local! {
   static EVENTS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static ANSWERS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

fn finery() -> Vec<String> {
   FINERY.map(str::to_owned).to_vec()
}

fn user_in(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.get("id")?.unsigned()
}

fn undress(json: &Value, spared: Option<u64>) -> bool {
   json.clear_deep(&finery(), spared)
}

fn undress_message(message: &Value, spared: Option<u64>) {
   if spared.is_none() || user_in(message, "author") != spared {
      undress(message, spared);
      return;
   }
   for (key, part) in message.entries() {
      if key != "member" {
         undress(&part, spared);
      }
   }
}

fn undress_sign_in(event: &Value, spared: Option<u64>) {
   let Some(me) = spared else {
      undress(event, None);
      return;
   };
   for (key, part) in event.entries() {
      if key != "merged_members" {
         undress(&part, spared);
         continue;
      }
      for member in part.items().iter().flat_map(Value::items) {
         let own = member.get("user_id").and_then(|user| user.unsigned()) == Some(me);
         if !own {
            undress(&member, None);
         }
      }
   }
}

fn path(prefix: &str) -> Endpoint {
   Endpoint::Path(Pattern {
      prefix: prefix.to_owned(),
      suffix: None,
   })
}

struct NoProfileThemes;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   description: "Shows other people without avatar decorations, profile effects, profile colors, nameplates and styled names",
   version: "0.3.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   settings: Options,
)]
impl Plugin for NoProfileThemes {
   async fn init() -> Result<(), String> {
      let groups: [(Hook, &[&str]); 3] = [
         (Hook::SignIn, &SIGN_IN),
         (Hook::People, &PEOPLE),
         (Hook::Message, &MESSAGES),
      ];
      for (tag, events) in groups {
         for event in events {
            let everywhere = Filter {
               channel: None,
               guild:   None,
               author:  None,
            };
            match intercept(tag.into(), event, everywhere) {
               Ok(hook) => EVENTS.with_borrow_mut(|hooks| hooks.push(hook)),
               Err(err) => {
                  write(
                     Level::Info,
                     &format!("{event} is not cleaned in this Discord version: {}", err.name()),
                  );
               },
            }
         }
      }
      if EVENTS.with_borrow(Vec::is_empty) {
         return Err("Decorations can't be removed in this Discord version".to_owned());
      }
      let answers = [
         path("/users/"),
         Api::Messages.into(),
         Api::Search.into(),
         Api::Pins.into(),
      ]
      .into_iter()
      .map(|endpoint| {
         intercept_responses(Hook::Answer.into(), &Route {
            method: Some(Method::Get),
            endpoint,
         })
      })
      .collect();
      ANSWERS.set(answers);
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      let event = payload.json();
      let me = if tag == Hook::SignIn {
         user_in(&event, "user").or_else(current_user)
      } else {
         current_user()
      };
      let spared = me.filter(|_| Options::load().keep_own);
      match tag {
         Hook::SignIn => undress_sign_in(&event, spared),
         Hook::Message => undress_message(&event, spared),
         Hook::People | Hook::Answer => {
            undress(&event, spared);
         },
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if status != 200 {
         return None;
      }
      let answer = body.json()?;
      let spared = current_user().filter(|_| Options::load().keep_own);
      undress(&answer, spared).then(|| Response {
         status,
         body: answer.to_text(),
      })
   }
}
