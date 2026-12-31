use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Message,
   Tree,
   Trouble,
   app,
   menus,
   menus::{
      Menu,
      On,
      Row,
   },
   names,
   rest,
   screen,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Mention,
   Bio,
   ChannelMention,
}

velacord_sdk::memory! {
   GROUPS: HashSet<u64>;
}

fn row(label: &str, icon: &str) -> Row {
   Row::new(label, icon)
}

fn place_user_row(hook: Hook, menu_label: &str, message_label: &str) -> bool {
   let missing = format!("{menu_label} stays out of the menu");
   match menus::add(hook, On::Person, &row(menu_label, "Copy")) {
      Err(Trouble::OtherSystem) => {
         menus::add(hook, Menu::Message, &row(message_label, "Copy")).offer(&missing)
      },
      placed => placed.offer(&missing),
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
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for CopyTools {
   async fn start() -> Result<(), String> {
      let placed = [
         place_user_row(Hook::Mention, "Copy mention", "Copy author mention"),
         place_user_row(Hook::Bio, "Copy bio", "Copy author bio"),
         menus::add(
            Hook::ChannelMention,
            On::Channel,
            &row("Copy channel mention", "Copy").asking(),
         )
         .offer("the menu of channels stays without its row"),
      ];
      if !placed.contains(&true) {
         return Err("No menu could take the copy rows on this platform".to_owned());
      }
      GROUPS.set(names::group_chats().await);
      Ok(())
   }

   async fn account(_me: u64) {
      GROUPS.set(names::group_chats().await);
   }

   fn row_fits(_tag: Hook, _target: On, id: u64) -> bool {
      GROUPS.with_borrow(|groups| !groups.contains(&id))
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
