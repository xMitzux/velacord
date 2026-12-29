use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   data::Sweep,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
};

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
   "GUILD_MEMBER_LIST_UPDATE",
   "GUILD_MEMBERS_CHUNK",
   "PASSIVE_UPDATE_V2",
   "THREAD_MEMBERS_UPDATE",
   "GUILD_MEMBER_UPDATE",
   "GUILD_MEMBER_ADD",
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "keepOwn",
      title = "Keep my own",
      about = "You still see the decoration on your own profile. Restart Discord after a change",
      usual = true
   )]
   keep_own: bool,
}

thread_local! {
   static EVENTS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static ANSWERS: RefCell<Vec<rest::Watch>> = const { RefCell::new(Vec::new()) };
}

fn finery() -> Vec<String> {
   FINERY.map(str::to_owned).to_vec()
}

fn user_in(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.id("id")
}

fn undress(json: &Tree, spared: Option<u64>) -> bool {
   json.sweep(&finery(), Sweep::Empty, spared)
}

fn undress_message(message: &Tree, spared: Option<u64>) {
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

fn undress_sign_in(event: &Tree, spared: Option<u64>) {
   let Some(me) = spared else {
      undress(event, None);
      return;
   };
   for (key, part) in event.entries() {
      if key != "merged_members" {
         undress(&part, spared);
         continue;
      }
      for member in part.items().iter().flat_map(Tree::items) {
         let own = member.id("user_id") == Some(me);
         if !own {
            undress(&member, None);
         }
      }
   }
}

fn path(prefix: &str) -> Target {
   Target::Path(prefix.to_owned())
}

struct NoProfileThemes;

#[velacord_sdk::plugin(
   description: "Shows other people without avatar decorations, profile effects, profile colors, nameplates and styled names",
   version: "0.3.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
   options: Options,
)]
impl Plugin for NoProfileThemes {
   async fn start() -> Result<(), String> {
      let groups: [(Hook, &[&str]); 3] = [
         (Hook::SignIn, &SIGN_IN),
         (Hook::People, &PEOPLE),
         (Hook::Message, &MESSAGES),
      ];
      for (tag, events) in groups {
         for event in events {
            let everywhere = Only::ALL;
            match events::listen_first(tag, event, everywhere) {
               Ok(hook) => EVENTS.with_borrow_mut(|hooks| hooks.push(hook)),
               Err(err) => {
                  app::note(&format!(
                     "{event} is not cleaned in this Discord version: {}",
                     err.name()
                  ));
               },
            }
         }
      }
      if EVENTS.with_borrow(Vec::is_empty) {
         return Err("Decorations can't be removed in this Discord version".to_owned());
      }
      let answers = [
         path("/users/"),
         Endpoint::Messages.into(),
         Endpoint::Search.into(),
         Endpoint::Pins.into(),
      ]
      .into_iter()
      .map(|endpoint| rest::hold_answers(Hook::Answer, &Route::to(endpoint).only(Method::Get)))
      .collect();
      ANSWERS.set(answers);
      Ok(())
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      let event = payload;
      let me = if tag == Hook::SignIn {
         user_in(&event, "user").or_else(app::me)
      } else {
         app::me()
      };
      let spared = me.filter(|_| Options::load().keep_own);
      match tag {
         Hook::SignIn => undress_sign_in(&event, spared),
         Hook::Message => undress_message(&event, spared),
         Hook::People | Hook::Answer => {
            undress(&event, spared);
         },
      }
      true
   }

   async fn held(_tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if status != 200 {
         return None;
      }
      let answer = body.at("")?;
      let spared = app::me().filter(|_| Options::load().keep_own);
      undress(&answer, spared);
      None
   }
}
