use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   Trouble,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
   rest,
   screen,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Mention,
   Bio,
   ChannelMention,
}

thread_local! {
   static ACTIONS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

fn row(label: &str, icon: &str) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named(icon.to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   }
}

fn place_user_row(hook: Hook, menu_label: &str, message_label: &str, icon: &str) -> Option<Entry> {
   let placed = match menus::add(hook, On::Person, &row(menu_label, icon)) {
      Err(Trouble::OtherSystem) => menus::add(hook, Menu::Message, &row(message_label, icon)),
      placed => placed,
   };
   match placed {
      Ok(action) => Some(action),
      Err(err) => {
         app::note(&format!(
            "copy-tools: {menu_label} is not available: {}",
            err.name()
         ));
         None
      },
   }
}

fn copy_mention(user: u64) {
   screen::copy(&format!("<@{user}>"));
   screen::toast("Mention copied");
}

fn bio_in(profile: &Tree) -> Option<String> {
   let from = |section: &str| {
      profile
         .field(section)
         .and_then(|part| part.at("bio"))
         .and_then(|bio| bio.as_text())
         .filter(|bio| !bio.trim().is_empty())
   };
   from("user_profile").or_else(|| from("user"))
}

async fn copy_bio(user: u64) {
   let response = match rest::get(format!("/users/{user}/profile")).await {
      Ok(response) => response,
      Err(err) => {
         app::warn(&format!("copy-tools: profile request failed: {err:?}"));
         screen::toast("Couldn't load the bio");
         return;
      },
   };
   if !(200..300).contains(&response.status) {
      app::warn(&format!(
         "copy-tools: profile request returned {}",
         response.status
      ));
      screen::toast("Couldn't load the bio");
      return;
   }
   let Some(profile) = response.body.tree() else {
      screen::toast("Couldn't load the bio");
      return;
   };
   match bio_in(&profile) {
      Some(bio) => {
         screen::copy(&bio);
         screen::toast("Bio copied");
      },
      None => screen::toast("This person has no bio"),
   }
}

struct CopyTools;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Adds menu rows that copy someone's mention or bio, and a channel's mention",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyTools {
   async fn start() -> Result<(), String> {
      let mut actions = Vec::new();
      actions.extend(place_user_row(
         Hook::Mention,
         "Copy mention",
         "Copy author mention",
         "Copy",
      ));
      actions.extend(place_user_row(
         Hook::Bio,
         "Copy bio",
         "Copy author bio",
         "Copy",
      ));
      match menus::add(
         Hook::ChannelMention,
         On::Channel,
         &row("Copy channel mention", "Copy"),
      ) {
         Ok(action) => actions.push(action),
         Err(err) => app::note(&format!("copy-tools: no channel menu row: {}", err.name())),
      }
      if actions.is_empty() {
         return Err("No menu could take the copy rows on this platform".to_owned());
      }
      ACTIONS.set(actions);
      Ok(())
   }

   async fn row_chosen(tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      match tag {
         Hook::Mention => copy_mention(id),
         Hook::Bio => copy_bio(id).await,
         Hook::ChannelMention => {
            screen::copy(&format!("<#{id}>"));
            screen::toast("Channel mention copied");
         },
      }
   }

   async fn message_chosen(tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(author) = message.author() else {
         screen::toast("Couldn't tell who sent this message");
         return;
      };
      match tag {
         Hook::Mention => copy_mention(author),
         Hook::Bio => copy_bio(author).await,
         Hook::ChannelMention => {},
      }
   }
}
