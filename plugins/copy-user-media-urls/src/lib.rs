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

const CDN: &str = "https://cdn.discordapp.com";
const AVATAR: u32 = 0;
const BANNER: u32 = 1;

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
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

async fn profile_user(user: u64) -> Result<Value, &'static str> {
   let path = format!("/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends=false");
   let response = get(path).await.map_err(|err| {
      write(Level::Info, &format!("copy-user-media-urls: {err:?}"));
      "Couldn't reach Discord. Please try again."
   })?;
   if response.status != 200 {
      return Err("Couldn't load this profile. Please try again.");
   }
   let profile = Value::parse(&response.body).ok_or("Couldn't read this profile")?;
   profile.get("user").ok_or("Couldn't read this profile")
}

fn hash(user: &Value, key: &str) -> Option<String> {
   user.get(key)?.text().filter(|hash| !hash.is_empty())
}

async fn copy_media(user: u64, which: u32) {
   let found = match profile_user(user).await {
      Ok(found) => found,
      Err(problem) => {
         toast(problem);
         return;
      },
   };
   if which == BANNER {
      match hash(&found, "banner") {
         Some(banner) => {
            copy(&picture("banners", user, &banner));
            toast("Banner link copied");
         },
         None => toast("They don't have a banner"),
      }
      return;
   }
   let link = hash(&found, "avatar").map_or_else(
      || format!("{CDN}/embed/avatars/{}.png", (user >> 22) % 6),
      |avatar| picture("avatars", user, &avatar),
   );
   copy(&link);
   toast("Avatar link copied");
}

struct CopyUserMediaUrls;

#[velacord_sdk::plugin(
   grants: [discord_read],
   description: "Adds rows to someone's menu that copy the link to their avatar or banner in full size",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyUserMediaUrls {
   async fn init() -> Result<(), String> {
      let row = MenuAction {
         row:         Choice {
            label:  "Copy avatar or banner link".to_owned(),
            icon:   Some(Icon::Mana("Link".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    vec![choice("Copy avatar link"), choice("Copy banner link")],
      };
      let action = match add_menu_action(0, MenuTarget::User, &row) {
         Err(UiError::NotOnThisPlatform) => add_message_action(0, &row),
         placed => placed,
      }
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, child: Option<u32>, _target: MenuTarget, id: u64) {
      copy_media(id, child.unwrap_or(AVATAR)).await;
   }

   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      let Some(author) = message.author().and_then(|author| author.id()) else {
         toast("Couldn't tell who sent this message");
         return;
      };
      copy_media(author, child.unwrap_or(AVATAR)).await;
   }
}
