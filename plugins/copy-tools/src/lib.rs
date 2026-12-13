use std::cell::RefCell;

use velacord::plugin::{
   discord::get,
   entities::Message,
   json::Value,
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
      UiError,
      add_menu_action,
      add_message_action,
      copy,
      toast,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Mention,
   Bio,
   ChannelMention,
}

thread_local! {
   static ACTIONS: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
}

fn row(label: &str, icon: &str) -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana(icon.to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

fn place_user_row(hook: Hook, menu_label: &str, message_label: &str, icon: &str) -> Option<Action> {
   let placed = match add_menu_action(hook.into(), MenuTarget::User, &row(menu_label, icon)) {
      Err(UiError::NotOnThisPlatform) => add_message_action(hook.into(), &row(message_label, icon)),
      placed => placed,
   };
   match placed {
      Ok(action) => Some(action),
      Err(err) => {
         write(Level::Info, &format!("copy-tools: {menu_label} is not available: {}", err.name()));
         None
      },
   }
}

fn copy_mention(user: u64) {
   copy(&format!("<@{user}>"));
   toast("Mention copied");
}

fn bio_in(profile: &Value) -> Option<String> {
   let from = |section: &str| {
      profile
         .get(section)
         .and_then(|part| part.get("bio"))
         .and_then(|bio| bio.text())
         .filter(|bio| !bio.trim().is_empty())
   };
   from("user_profile").or_else(|| from("user"))
}

async fn copy_bio(user: u64) {
   let response = match get(format!("/users/{user}/profile")).await {
      Ok(response) => response,
      Err(err) => {
         write(Level::Warn, &format!("copy-tools: profile request failed: {err:?}"));
         toast("Couldn't load the bio");
         return;
      },
   };
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("copy-tools: profile request returned {}", response.status));
      toast("Couldn't load the bio");
      return;
   }
   let Some(profile) = Value::parse(&response.body) else {
      toast("Couldn't load the bio");
      return;
   };
   match bio_in(&profile) {
      Some(bio) => {
         copy(&bio);
         toast("Bio copied");
      },
      None => toast("This person has no bio"),
   }
}

struct CopyTools;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [discord_read],
   description: "Adds menu rows that copy someone's mention or bio, and a channel's mention",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyTools {
   async fn init() -> Result<(), String> {
      let mut actions = Vec::new();
      actions.extend(place_user_row(Hook::Mention, "Copy mention", "Copy author mention", "Copy"));
      actions.extend(place_user_row(Hook::Bio, "Copy bio", "Copy author bio", "Copy"));
      match add_menu_action(Hook::ChannelMention.into(), MenuTarget::Channel, &row("Copy channel mention", "Copy")) {
         Ok(action) => actions.push(action),
         Err(err) => write(Level::Info, &format!("copy-tools: no channel menu row: {}", err.name())),
      }
      if actions.is_empty() {
         return Err("No menu could take the copy rows on this platform".to_owned());
      }
      ACTIONS.set(actions);
      Ok(())
   }

   async fn menu_action(tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match tag {
         Hook::Mention => copy_mention(id),
         Hook::Bio => copy_bio(id).await,
         Hook::ChannelMention => {
            copy(&format!("<#{id}>"));
            toast("Channel mention copied");
         },
      }
   }

   async fn message_action(tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(author) = message.author().and_then(|author| author.id()) else {
         toast("Couldn't tell who sent this message");
         return;
      };
      match tag {
         Hook::Mention => copy_mention(author),
         Hook::Bio => copy_bio(author).await,
         Hook::ChannelMention => {},
      }
   }
}
