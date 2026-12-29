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

const CDN: &str = "https://cdn.discordapp.com";
const AVATAR: u32 = 0;
const BANNER: u32 = 1;

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn choice(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

fn picture(kind: &str, user: u64, hash: &str) -> String {
   let ending = if hash.starts_with("a_") { "gif" } else { "png" };
   format!("{CDN}/{kind}/{user}/{hash}.{ending}?size=4096")
}

async fn profile_user(user: u64) -> Result<Tree, &'static str> {
   let path = format!("/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends=false");
   let response = rest::get(path).await.map_err(|err| {
      app::note(&format!("copy-user-media-urls: {err:?}"));
      "Couldn't reach Discord. Please try again."
   })?;
   if response.status != 200 {
      return Err("Couldn't load this profile. Please try again.");
   }
   let profile = response.body.tree().ok_or("Couldn't read this profile")?;
   profile.at("user").ok_or("Couldn't read this profile")
}

fn hash(user: &Tree, key: &str) -> Option<String> {
   user.field(key)?.as_text().filter(|hash| !hash.is_empty())
}

async fn copy_media(user: u64, which: u32) {
   let found = match profile_user(user).await {
      Ok(found) => found,
      Err(problem) => {
         screen::toast(problem);
         return;
      },
   };
   if which == BANNER {
      match hash(&found, "banner") {
         Some(banner) => {
            screen::copy(&picture("banners", user, &banner));
            screen::toast("Banner link copied");
         },
         None => screen::toast("They don't have a banner"),
      }
      return;
   }
   let link = hash(&found, "avatar").map_or_else(
      || format!("{CDN}/embed/avatars/{}.png", (user >> 22) % 6),
      |avatar| picture("avatars", user, &avatar),
   );
   screen::copy(&link);
   screen::toast("Avatar link copied");
}

struct CopyUserMediaUrls;

#[velacord_sdk::plugin(
   description: "Adds rows to someone's menu that copy the link to their avatar or banner in full size",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyUserMediaUrls {
   async fn start() -> Result<(), String> {
      let row = Row {
         face:       Choice {
            label:  "Copy avatar or banner link".to_owned(),
            icon:   Some(Icon::Named("Link".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   vec![choice("Copy avatar link"), choice("Copy banner link")],
      };
      let action = match menus::add(0u32, On::Person, &row) {
         Err(Trouble::OtherSystem) => menus::add(0u32, Menu::Message, &row),
         placed => placed,
      }
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: u32, child: Option<u32>, _target: On, id: u64) {
      copy_media(id, child.unwrap_or(AVATAR)).await;
   }

   async fn message_chosen(_tag: u32, child: Option<u32>, message: &Message) {
      let Some(author) = message.author() else {
         screen::toast("Couldn't tell who sent this message");
         return;
      };
      copy_media(author, child.unwrap_or(AVATAR)).await;
   }
}
