use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Trouble,
   app,
   data::Kind,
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

enum Verdict {
   Blocked,
   NotBlocked,
   Unknown(&'static str),
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

async fn check(user: u64) -> Verdict {
   let path =
      format!("/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends_count=false");
   let response = match rest::get(path).await {
      Ok(response) => response,
      Err(Trouble::NotReady) => {
         return Verdict::Unknown("Discord is still starting. Try again in a moment.");
      },
      Err(err) => {
         app::note(&format!("detect-block: {err:?}"));
         return Verdict::Unknown("Couldn't reach Discord. Please try again.");
      },
   };
   if response.status != 200 {
      return Verdict::Unknown("Couldn't check this person right now. Please try again.");
   }
   let Some(profile) = response.body.tree() else {
      return Verdict::Unknown("Couldn't read the answer from Discord");
   };
   match profile.at("user_profile") {
      None => Verdict::Blocked,
      Some(found) if found.sort() == Kind::Nothing => Verdict::Blocked,
      Some(_) => Verdict::NotBlocked,
   }
}

async fn report(user: u64) {
   if app::me() == Some(user) {
      screen::toast("That's you, so there is nothing to check");
      return;
   }
   match check(user).await {
      Verdict::Blocked => screen::toast("It looks like they blocked you"),
      Verdict::NotBlocked => screen::toast("It doesn't look like they blocked you"),
      Verdict::Unknown(problem) => screen::toast(problem),
   }
}

struct DetectBlock;

#[velacord_sdk::plugin(
   description: "Adds a row to someone's menu that tells you whether they seem to have blocked you",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for DetectBlock {
   async fn start() -> Result<(), String> {
      let row = Row {
         face:       Choice {
            label:  "Check if they blocked you".to_owned(),
            icon:   Some(Icon::Named("EyeSlash".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      };
      let action = match menus::add(0u32, On::Person, &row) {
         Err(Trouble::OtherSystem) => menus::add(0u32, Menu::Message, &row),
         placed => placed,
      }
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn row_fits(_tag: u32, _target: On, id: u64) -> bool {
      app::me() != Some(id)
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      let author = message.at("author");
      author
         .as_ref()
         .is_some_and(|author| !author.truth("bot").unwrap_or(false))
         && author.and_then(|author| author.id("id")) != app::me()
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      report(id).await;
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(author) = message.author() else {
         screen::toast("Couldn't tell who sent this message");
         return;
      };
      report(author).await;
   }
}
