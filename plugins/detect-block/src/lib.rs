use std::cell::RefCell;

use velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   entities::Message,
   host::current_user,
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
      UiError,
      add_menu_action,
      add_message_action,
      toast,
   },
};

enum Verdict {
   Blocked,
   NotBlocked,
   Unknown(&'static str),
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}

async fn check(user: u64) -> Verdict {
   let path = format!("/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends_count=false");
   let response = match get(path).await {
      Ok(response) => response,
      Err(RequestError::NoSessionYet) => return Verdict::Unknown("Discord is still starting. Try again in a moment."),
      Err(err) => {
         write(Level::Info, &format!("detect-block: {err:?}"));
         return Verdict::Unknown("Couldn't reach Discord. Please try again.");
      },
   };
   if response.status != 200 {
      return Verdict::Unknown("Couldn't check this person right now. Please try again.");
   }
   let Some(profile) = Value::parse(&response.body) else {
      return Verdict::Unknown("Couldn't read the answer from Discord");
   };
   match profile.get("user_profile") {
      None => Verdict::Blocked,
      Some(found) if found.kind() == Kind::Null => Verdict::Blocked,
      Some(_) => Verdict::NotBlocked,
   }
}

async fn report(user: u64) {
   if current_user() == Some(user) {
      toast("That's you, so there is nothing to check");
      return;
   }
   match check(user).await {
      Verdict::Blocked => toast("It looks like they blocked you"),
      Verdict::NotBlocked => toast("It doesn't look like they blocked you"),
      Verdict::Unknown(problem) => toast(problem),
   }
}

struct DetectBlock;

#[velacord_sdk::plugin(
   grants: [discord_read],
   description: "Adds a row to someone's menu that tells you whether they seem to have blocked you",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for DetectBlock {
   async fn init() -> Result<(), String> {
      let row = MenuAction {
         row:         Choice {
            label:  "Check if they blocked you".to_owned(),
            icon:   Some(Icon::Mana("EyeSlash".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      };
      let action = match add_menu_action(0, MenuTarget::User, &row) {
         Err(UiError::NotOnThisPlatform) => add_message_action(0, &row),
         placed => placed,
      }
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn menu_action_visible(_tag: u32, _target: MenuTarget, id: u64) -> bool {
      current_user() != Some(id)
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      let author = message.author();
      author.as_ref().is_some_and(|author| !author.bot())
         && author.and_then(|author| author.id()) != current_user()
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      report(id).await;
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(author) = message.author().and_then(|author| author.id()) else {
         toast("Couldn't tell who sent this message");
         return;
      };
      report(author).await;
   }
}
