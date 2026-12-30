use velacord_sdk::{
   Message,
   Tree,
   app,
   menus,
   menus::{
      Choice,
      On,
      Row,
   },
   rest,
   screen,
};

const CDN: &str = "https://cdn.discordapp.com";
const AVATAR: u32 = 0;
const BANNER: u32 = 1;

fn picture(kind: &str, user: u64, hash: &str) -> String {
   let ending = if hash.starts_with("a_") { "gif" } else { "png" };
   format!("{CDN}/{kind}/{user}/{hash}.{ending}?size=4096")
}

async fn person_on_profile(user: u64) -> Result<Tree, &'static str> {
   let path = format!("/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends=false");
   let response = rest::get(path).await.map_err(|err| {
      app::note(&format!("copy-user-media-urls: {err:?}"));
      "Couldn't reach Discord. Please try again."
   })?;
   if response.status != 200 {
      return Err("Couldn't load this profile. Please try again.");
   }
   let profile = response.body.tree().ok_or("This profile can't be read")?;
   profile.at("user").ok_or("This profile can't be read")
}

async fn copy_media(user: u64, which: u32) {
   let found = match person_on_profile(user).await {
      Ok(found) => found,
      Err(problem) => {
         screen::toast(problem);
         return;
      },
   };
   if which == BANNER {
      match found.word("banner") {
         Some(banner) => {
            screen::copy(&picture("banners", user, &banner));
            screen::toast("Banner link copied");
         },
         None => screen::toast("They don't have a banner"),
      }
      return;
   }
   let link = found.word("avatar").map_or_else(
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
      let row = Row::new("Copy avatar or banner link", "Link").with(vec![
         Choice::new("Copy the Avatar's Link"),
         Choice::new("Copy the Banner's Link"),
      ]);
      menus::keep(0u32, On::Person, row)?;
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
