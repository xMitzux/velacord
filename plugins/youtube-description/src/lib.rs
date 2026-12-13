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
   host::defer,
   json::Value,
   stores::find_message,
   types::Icon,
   ui::{
      Action,
      Choice,
      Decorator,
      MessageAction,
      Piece,
      Rendered,
      add_message_action,
      copy,
      decorate,
      toast,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const KEPT: usize = 2048;
const MUTED: u32 = 0xFF94_9BA4;
const SHOW_FULL: u32 = 0;
const COPY_TEXT: u32 = 1;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "shortLength",
      title = "Characters to show",
      description = "How much of the description shows before you open the rest from the message menu, from 50 to 2000",
      default = 200.0
   )]
   short_length: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Note,
   Updated,
   Menu,
}

#[derive(Default)]
struct State {
   found:     HashMap<u64, Option<String>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   expanded:  HashSet<u64>,
   decorator: Option<Decorator>,
   updates:   Option<Subscription>,
   action:    Option<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn is_youtube(embed: &Value) -> bool {
   let provider = embed
      .get("provider")
      .and_then(|provider| provider.get("name"))
      .and_then(|name| name.text())
      .unwrap_or_default();
   let url = embed.get("url").and_then(|url| url.text()).unwrap_or_default();
   provider.eq_ignore_ascii_case("youtube") || url.contains("youtube.com/") || url.contains("youtu.be/")
}

fn description_in(message: &Value) -> Option<String> {
   message
      .get("embeds")?
      .items()
      .iter()
      .filter(|embed| is_youtube(embed))
      .find_map(|embed| embed.get("description").and_then(|text| text.text()))
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

fn remember(id: u64, description: Option<String>) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      if state.found.insert(id, description).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.found.remove(&old);
            state.expanded.remove(&old);
         }
      }
      if let Some(decorator) = state.decorator.as_ref() {
         decorator.invalidate(Some(id));
      }
   });
}

fn shortened(text: &str, expanded: bool) -> String {
   if expanded {
      return text.to_owned();
   }
   #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to a small range")]
   let limit = Options::load().short_length.clamp(50.0, 2000.0) as usize;
   let flat = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(" · ");
   if flat.chars().count() <= limit {
      return flat;
   }
   let cut = flat.chars().take(limit).collect::<String>();
   format!("{}…", cut.trim_end())
}

fn description_of(message: &Message) -> Option<String> {
   description_in(&message.json())
}

struct YoutubeDescription;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Shows the description of YouTube videos under their link preview, with the full text a click away",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for YoutubeDescription {
   async fn init() -> Result<(), String> {
      let decorator = decorate(Hook::Note.into(), Decoration::MessageContent.name(), 5)
         .map_err(|err| err.name().to_owned())?;
      let updates = subscribe(Hook::Updated.into(), Event::MessageUpdate.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })
      .map_err(|err| format!("no message updates: {err:?}"))?;
      let action = add_message_action(Hook::Menu.into(), &MessageAction {
         row:         Choice {
            label:  "Video description".to_owned(),
            icon:   Some(Icon::Mana("YoutubeNeutral".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    vec![
            Choice {
               label:  "Show or shorten the full description".to_owned(),
               icon:   None,
               danger: false,
            },
            Choice {
               label:  "Copy video description".to_owned(),
               icon:   None,
               danger: false,
            },
         ],
      })
      .map_err(|err| err.name())?;
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.updates = Some(updates);
         state.action = Some(action);
      });
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let json = payload.json();
      if json.get("embeds").is_none() {
         return;
      }
      if let Some(id) = payload.id() {
         remember(id, description_in(&json));
      }
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      description_of(message).is_some()
   }

   async fn message_action(_tag: Hook, child: Option<u32>, message: &Message) {
      let (Some(id), Some(description)) = (message.id(), description_of(message)) else {
         toast("This message has no YouTube description");
         return;
      };
      if child == Some(COPY_TEXT) {
         copy(&description);
         toast("Video description copied");
         return;
      }
      if child.is_some() && child != Some(SHOW_FULL) {
         return;
      }
      let now_expanded = STATE.with_borrow_mut(|state| {
         if state.expanded.remove(&id) {
            false
         } else {
            state.expanded.insert(id);
            true
         }
      });
      remember(id, Some(description));
      if now_expanded {
         toast("Showing the full description");
      } else {
         toast("Showing a short description");
      }
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let known = STATE.with_borrow(|state| state.found.get(&id).cloned());
      let Some(description) = known else {
         if STATE.with_borrow_mut(|state| state.pending.insert(id)) {
            defer(Hook::Note.into(), id);
         }
         return None;
      };
      let expanded = STATE.with_borrow(|state| state.expanded.contains(&id));
      Some(Rendered {
         pieces: vec![Piece {
            text:  shortened(&description?, expanded),
            color: Some(MUTED),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: Hook, id: u64) {
      let description = find_message(id).await.and_then(|message| description_of(&message));
      remember(id, description);
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      STATE.with_borrow(|state| {
         if let Some(decorator) = state.decorator.as_ref() {
            decorator.invalidate(None);
         }
      });
   }
}
