use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      sleep,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      add_menu_action,
      choose,
      insert_composer,
      toast,
   },
};
use velacord_sdk::Event;

const MAX_RETRIES: u32 = 3;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "batch",
      title = "People per batch",
      description = "How many people to change before taking a short break, from 1 to 20",
      default = 5.0
   )]
   batch: f64,
   #[setting(
      key = "pause",
      title = "Break length (seconds)",
      description = "How long each break lasts, from 1 to 10",
      default = 2.0
   )]
   pause: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Seed,
   Passive,
   GuildGone,
   Menu,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
   Mention,
   MoveHere,
   Disconnect,
   Mute,
   Unmute,
   Deafen,
   Undeafen,
}

const TOOLS: [Tool; 7] = [
   Tool::Mention,
   Tool::MoveHere,
   Tool::Disconnect,
   Tool::Mute,
   Tool::Unmute,
   Tool::Deafen,
   Tool::Undeafen,
];

impl Tool {
   const fn label(self) -> &'static str {
      match self {
         Self::Mention => "Mention everyone here",
         Self::MoveHere => "Move everyone to my channel",
         Self::Disconnect => "Disconnect everyone",
         Self::Mute => "Server mute everyone",
         Self::Unmute => "Server unmute everyone",
         Self::Deafen => "Server deafen everyone",
         Self::Undeafen => "Server undeafen everyone",
      }
   }

   const fn danger(self) -> bool {
      matches!(self, Self::Disconnect | Self::MoveHere)
   }

   const fn body(self) -> Option<&'static str> {
      match self {
         Self::Disconnect => Some(r#"{"channel_id":null}"#),
         Self::Mute => Some(r#"{"mute":true}"#),
         Self::Unmute => Some(r#"{"mute":false}"#),
         Self::Deafen => Some(r#"{"deaf":true}"#),
         Self::Undeafen => Some(r#"{"deaf":false}"#),
         Self::Mention | Self::MoveHere => None,
      }
   }

   const fn doing(self) -> &'static str {
      match self {
         Self::Mention => "Mentioning",
         Self::MoveHere => "Moving",
         Self::Disconnect => "Disconnecting",
         Self::Mute => "Muting",
         Self::Unmute => "Unmuting",
         Self::Deafen => "Deafening",
         Self::Undeafen => "Undeafening",
      }
   }

   const fn done(self) -> &'static str {
      match self {
         Self::Mention => "Mentioned",
         Self::MoveHere => "Moved",
         Self::Disconnect => "Disconnected",
         Self::Mute => "Muted",
         Self::Unmute => "Unmuted",
         Self::Deafen => "Deafened",
         Self::Undeafen => "Undeafened",
      }
   }
}

#[derive(Clone, Copy)]
struct Voice {
   guild:   Option<u64>,
   channel: u64,
}

#[derive(Default)]
struct State {
   hooks: Vec<Subscription>,
   menu:  Option<Action>,
   voice: HashMap<u64, Voice>,
   busy:  bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

impl State {
   fn read(&mut self, json: &Value, guild: Option<u64>) {
      match json.kind() {
         Kind::Array => {
            for item in json.items() {
               self.read(&item, guild);
            }
         },
         Kind::Object => {
            let guild = id(json, "guild_id").or_else(|| id(json, "id")).or(guild);
            if let Some(user) = id(json, "user_id") {
               match id(json, "channel_id") {
                  Some(channel) => {
                     self.voice.insert(user, Voice { guild, channel });
                  },
                  None => {
                     self.voice.remove(&user);
                  },
               }
            }
            for key in ["voice_states", "updated_voice_states"] {
               if let Some(states) = json.get(key) {
                  self.read(&states, guild);
               }
            }
            if let Some(guilds) = json.get("guilds") {
               self.read(&guilds, None);
            }
            if let Some(removed) = json.get("removed_voice_states") {
               for user in removed.items().into_iter().filter_map(|user| user.unsigned()) {
                  self.voice.remove(&user);
               }
            }
         },
         _ => {},
      }
   }

   fn people_in(&self, channel: u64) -> Vec<u64> {
      let mut people = self
         .voice
         .iter()
         .filter(|(_, voice)| voice.channel == channel)
         .map(|(user, _)| *user)
         .collect::<Vec<_>>();
      people.sort_unstable();
      people
   }

   fn guild_of(&self, channel: u64) -> Option<u64> {
      self
         .voice
         .values()
         .find(|voice| voice.channel == channel)
         .and_then(|voice| voice.guild)
   }

   fn mine(&self) -> Option<Voice> {
      self.voice.get(&current_user()?).copied()
   }
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to small ranges"
)]
fn pacing() -> (usize, u32) {
   let options = Options::load();
   let batch = if options.batch.is_finite() {
      options.batch.clamp(1.0, 20.0)
   } else {
      5.0
   };
   let pause = if options.pause.is_finite() {
      options.pause.clamp(1.0, 10.0)
   } else {
      2.0
   };
   (batch as usize, (pause * 1000.0) as u32)
}

#[derive(velacord_sdk::FromJson)]
struct RateLimit {
   retry_after: f64,
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to at most a minute"
)]
fn retry_ms(body: &str) -> u32 {
   let seconds = RateLimit::parse(body)
      .map(|limit| limit.retry_after)
      .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
      .unwrap_or(1.0);
   (seconds * 1000.0 + 250.0).min(60_000.0) as u32
}

enum Outcome {
   Done,
   NotAllowed,
   Failed,
}

async fn patch(guild: u64, user: u64, body: &str) -> Outcome {
   for _ in 0..MAX_RETRIES {
      let sent = send(Write {
         method: WriteMethod::Patch,
         path:   format!("/guilds/{guild}/members/{user}"),
         body:   Some(body.to_owned()),
      })
      .await;
      match sent {
         Ok(response) if (200..300).contains(&response.status) => return Outcome::Done,
         Ok(response) if response.status == 429 => sleep(retry_ms(&response.body)).await,
         Ok(response) if response.status == 403 => return Outcome::NotAllowed,
         Ok(response) => {
            write(
               Level::Warn,
               &format!("changing member {user}: HTTP {}", response.status),
            );
            return Outcome::Failed;
         },
         Err(err) => {
            write(Level::Warn, &format!("changing member {user}: {err:?}"));
            return Outcome::Failed;
         },
      }
   }
   Outcome::Failed
}

fn people(count: usize) -> String {
   if count == 1 {
      "1 person".to_owned()
   } else {
      format!("{count} people")
   }
}

async fn confirmed(tool: Tool, count: usize) -> bool {
   if !tool.danger() {
      return true;
   }
   let question = match tool {
      Tool::Disconnect => format!("Disconnect {} from this voice channel?", people(count)),
      _ => format!("Move {} to your voice channel?", people(count)),
   };
   let options = vec![
      Choice {
         label:  format!("Yes, {}", tool.label().to_lowercase()),
         icon:   None,
         danger: true,
      },
      Choice {
         label:  "Cancel".to_owned(),
         icon:   None,
         danger: false,
      },
   ];
   choose(Some(question), None, options).await == Some(0)
}

async fn run(tool: Tool, channel: u64) {
   let (targets, guild, mine) = STATE.with_borrow(|state| {
      let me = current_user();
      let targets = state
         .people_in(channel)
         .into_iter()
         .filter(|user| Some(*user) != me)
         .collect::<Vec<_>>();
      (targets, state.guild_of(channel), state.mine())
   });
   if targets.is_empty() {
      toast("No one else is in this voice channel");
      return;
   }
   if tool == Tool::Mention {
      let mentions = targets
         .iter()
         .map(|user| format!("<@{user}>"))
         .collect::<Vec<_>>()
         .join(" ");
      match insert_composer(&format!("{mentions} ")) {
         Ok(()) => toast(&format!("Added {} to your message", people(targets.len()))),
         Err(_) => toast("Open a chat first, then try again"),
      }
      return;
   }
   let Some(guild) = guild else {
      toast("This only works in server voice channels");
      return;
   };
   let body = match tool {
      Tool::MoveHere => {
         let Some(mine) = mine.filter(|mine| mine.guild == Some(guild)) else {
            toast("Join a voice channel in this server first");
            return;
         };
         if mine.channel == channel {
            toast("Everyone here is already in your channel");
            return;
         }
         format!(r#"{{"channel_id":"{}"}}"#, mine.channel)
      },
      other => other.body().unwrap_or_default().to_owned(),
   };
   if !confirmed(tool, targets.len()).await {
      toast("Nothing was changed");
      return;
   }
   if STATE.with_borrow(|state| state.busy) {
      toast("Still working on the last request, please wait");
      return;
   }
   STATE.with_borrow_mut(|state| state.busy = true);
   toast(&format!("{} {}", tool.doing(), people(targets.len())));
   let (batch, pause) = pacing();
   let mut worked = 0;
   let mut refused = false;
   for (index, user) in targets.iter().enumerate() {
      if index > 0 && index % batch == 0 {
         sleep(pause).await;
      }
      match patch(guild, *user, &body).await {
         Outcome::Done => worked += 1,
         Outcome::NotAllowed => {
            refused = true;
            break;
         },
         Outcome::Failed => {},
      }
   }
   STATE.with_borrow_mut(|state| state.busy = false);
   if worked == targets.len() {
      toast(&format!("{} {}", tool.done(), people(worked)));
   } else if refused && worked == 0 {
      toast("You don't have permission to do that in this server");
   } else {
      toast(&format!(
         "{} {} of {}. Some changes didn't go through",
         tool.done(),
         worked,
         people(targets.len())
      ));
   }
}

struct VoiceChatUtilities;

#[velacord_sdk::plugin(
   settings: Options,
   tags: Hook,
   grants: [gateway, discord_write],
   description: "Adds voice channel menu rows to mention, move, disconnect, mute or deafen everyone in it at once",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for VoiceChatUtilities {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![subscribe(
         Hook::Voice.into(),
         Event::VoiceStateUpdate.name(),
         all,
      )?];
      for (hook, event) in [
         (Hook::Seed, Event::ReadySupplemental.name()),
         (Hook::Seed, Event::GuildCreate.name()),
         (Hook::Seed, Event::VoiceStateUpdateBatch.name()),
         (Hook::Passive, Event::PassiveUpdateV2.name()),
         (Hook::GuildGone, Event::GuildDelete.name()),
      ] {
         match subscribe(hook.into(), event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => write(Level::Warn, &format!("{event} is not tracked: {err:?}")),
         }
      }
      let children = TOOLS
         .iter()
         .map(|tool| {
            Choice {
               label:  tool.label().to_owned(),
               icon:   None,
               danger: tool.danger(),
            }
         })
         .collect();
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::Channel, &MenuAction {
         row: Choice {
            label:  "Voice tools".to_owned(),
            icon:   Some(Icon::Mana("Headphones".to_owned())),
            danger: false,
         },
         priority: 0,
         conditional: true,
         children,
      })
      .map_err(|err| err.name())?;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.menu = Some(menu);
      });
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let json = payload.json();
      STATE.with_borrow_mut(|state| {
         match tag {
            Hook::Voice | Hook::Seed => state.read(&json, None),
            Hook::Passive => {
               let guild = id(&json, "guild_id");
               state.read(&json, guild);
            },
            Hook::GuildGone => {
               let gone = json.get("unavailable").and_then(|flag| flag.boolean()) != Some(true);
               if let Some(guild) = id(&json, "id").filter(|_| gone) {
                  state.voice.retain(|_, voice| voice.guild != Some(guild));
               }
            },
            Hook::Menu => {},
         }
      });
   }

   fn menu_action_visible(_tag: Hook, _target: MenuTarget, id: u64) -> bool {
      STATE.with_borrow(|state| {
         let me = current_user();
         state
            .people_in(id)
            .iter()
            .any(|user| Some(*user) != me)
      })
   }

   fn menu_children(_tag: Hook, _target: MenuTarget, id: u64) -> Vec<Choice> {
      let count = STATE.with_borrow(|state| {
         let me = current_user();
         state
            .people_in(id)
            .into_iter()
            .filter(|user| Some(*user) != me)
            .count()
      });
      TOOLS
         .iter()
         .map(|tool| {
            Choice {
               label:  format!("{} ({count})", tool.label()),
               icon:   None,
               danger: tool.danger(),
            }
         })
         .collect()
   }

   async fn menu_action(_tag: Hook, child: Option<u32>, _target: MenuTarget, id: u64) {
      let Some(tool) = child
         .and_then(|child| usize::try_from(child).ok())
         .and_then(|child| TOOLS.get(child).copied())
      else {
         toast("Pick one of the voice tools from the list");
         return;
      };
      run(tool, id).await;
   }
}
