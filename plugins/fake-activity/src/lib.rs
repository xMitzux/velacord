use velacord_sdk::{
   Hold,
   Icon,
   Spot,
   ToJson,
   Tree,
   Verdict,
   app,
   options,
   options::{
      OptionRow,
      Value,
   },
   screen,
   screen::{
      Fixed,
      Fixture,
      Slot,
   },
   store,
   view,
   view::{
      Button,
      ButtonLook,
      Part,
   },
   wire,
   wire::{
      Op,
      State,
   },
};

const KIND: &str = "kind";
const NAME: &str = "name";
const DETAILS: &str = "details";
const URL: &str = "url";
const PLACE_BUTTON: &str = "showButton";
const ACTIVE_KEY: &str = "active";
const LONGEST_TEXT: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   PresenceSend,
   Button,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
   Playing,
   Streaming,
   Listening,
   Watching,
   Competing,
}

impl Activity {
   fn parse(value: &str) -> Self {
      match value {
         "streaming" => Self::Streaming,
         "listening" => Self::Listening,
         "watching" => Self::Watching,
         "competing" => Self::Competing,
         _ => Self::Playing,
      }
   }

   const fn code(self) -> u32 {
      match self {
         Self::Playing => 0,
         Self::Streaming => 1,
         Self::Listening => 2,
         Self::Watching => 3,
         Self::Competing => 5,
      }
   }

   const fn phrase(self) -> &'static str {
      match self {
         Self::Playing => "Playing",
         Self::Streaming => "Streaming",
         Self::Listening => "Listening to",
         Self::Watching => "Watching",
         Self::Competing => "Competing in",
      }
   }
}

velacord_sdk::memory! {
   ACTIVE: Cell<bool> = true;
   static BUTTON: Fixture = Fixture::new(Slot::AccountActions, Hook::Button as u32);
}

fn set_up_settings() {
   options::show(&[
      OptionRow::one_of(
         [
            KIND,
            "Activity type",
            "What others see in front of the name",
         ],
         "playing",
         &[
            ["playing", "Playing"],
            ["streaming", "Streaming"],
            ["listening", "Listening to"],
            ["watching", "Watching"],
            ["competing", "Competing in"],
         ],
      ),
      OptionRow::line(
         [
            NAME,
            "Name",
            "The game, show or thing others see, like Minecraft. Nothing is shown while this is empty",
         ],
         "",
      ),
      OptionRow::line(
         [DETAILS, "Details", "An optional second line under the name"],
         "",
      ),
      OptionRow::line(
         [
            URL,
            "Stream link",
            "A Twitch or YouTube link, only used for Streaming. Discord ignores other links",
         ],
         "",
      ),
      OptionRow::switch(
         [
            PLACE_BUTTON,
            "Button next to your mic",
            "Show a button to turn the fake activity on or off",
         ],
         true,
      ),
   ]);
}

fn text(key: &str) -> String {
   match options::read(key) {
      Value::Text(text) => text.trim().chars().take(LONGEST_TEXT).collect(),
      _ => String::new(),
   }
}

fn flag(key: &str, default: bool) -> bool {
   match options::read(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn kind() -> Activity {
   Activity::parse(&text(KIND))
}

fn stream_url(url: &str) -> Option<&str> {
   let lower = url.to_ascii_lowercase();
   let allowed = [
      "https://twitch.tv/",
      "https://www.twitch.tv/",
      "https://youtube.com/",
      "https://www.youtube.com/",
      "https://youtu.be/",
   ];
   allowed
      .iter()
      .any(|prefix| lower.starts_with(prefix))
      .then_some(url)
}

fn activity_json() -> Option<String> {
   let name = text(NAME);
   if name.is_empty() {
      return None;
   }
   let kind = kind();
   let mut fields = vec![
      format!("\"name\":{}", name.to_json()),
      format!("\"type\":{}", kind.code()),
   ];
   let details = text(DETAILS);
   if !details.is_empty() {
      fields.push(format!("\"details\":{}", details.to_json()));
   }
   if kind == Activity::Streaming {
      let url = text(URL);
      if let Some(url) = stream_url(&url) {
         fields.push(format!("\"url\":{}", url.to_json()));
      }
   }
   Some(format!("{{{}}}", fields.join(",")))
}

fn rewrite(d: &str) -> Verdict {
   if !ACTIVE.get() {
      return Verdict::Keep;
   }
   let Some(fake) = activity_json() else {
      return Verdict::Keep;
   };
   let Some(presence) = Tree::parse(d) else {
      return Verdict::Keep;
   };
   let name = text(NAME);
   let mut kept = presence
      .list("activities")
      .iter()
      .filter(|activity| {
         let same_name = activity.text("name").as_deref() == Some(name.as_str());
         let same_kind = activity.id("type") == Some(u64::from(kind().code()));
         !(same_name && same_kind)
      })
      .map(|it| it.json(false))
      .collect::<Vec<_>>();
   kept.push(fake);
   if presence.change("activities", &format!("[{}]", kept.join(","))) {
      Verdict::Swap(presence.json(false))
   } else {
      Verdict::Keep
   }
}

fn icon() -> Icon {
   Icon::Drawn(
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M7 7h10a5 5 0 0 1 4.9 6l-.8 3.9a2.6 2.6 0 0 1-4.6 1.1L14.8 16H9.2l-1.7 2a2.6 2.6 0 0 1-4.6-1.1L2.1 13A5 5 0 0 1 7 7Zm1 3v1.5H6.5v1.5H8v1.5h1.5V13H11v-1.5H9.5V10H8Zm7.5 1a1 1 0 1 0 0 2 1 1 0 0 0 0-2Zm2.5-1a1 1 0 1 0 0 2 1 1 0 0 0 0-2Z"/></svg>"##
         .to_owned(),
   )
}

fn look(on: bool) -> Part {
   Part::from(
      Button::new(
         if on {
            "Fake activity: on".to_owned()
         } else {
            "Fake activity: off".to_owned()
         },
         ButtonLook::Symbol,
      )
      .with(icon())
      .lit(on),
   )
}

fn redraw() {
   BUTTON.draw(|| look(ACTIVE.get()));
}

fn describe() -> String {
   let name = text(NAME);
   format!("{} {name}", kind().phrase())
}

fn make_active(on: bool) {
   ACTIVE.set(on);
   if let Err(err) = store::write(ACTIVE_KEY, if on { "true" } else { "false" }) {
      app::warn(&format!("saving {ACTIVE_KEY}: {}", err.name()));
   }
   redraw();
   let sent = resend();
   let when = if sent {
      "now"
   } else {
      "the next time Discord sends your status"
   };
   if !on {
      screen::toast(if sent {
         "Fake activity is off. It is gone now"
      } else {
         "Fake activity is off. It goes away the next time Discord sends your status"
      });
   } else if text(NAME).is_empty() {
      screen::toast("Fake activity is on, but it has no name yet. Add one in the plugin settings");
   } else if kind() == Activity::Streaming && stream_url(&text(URL)).is_none() {
      screen::toast(&format!(
         "Fake activity is on. Others see \"{}\" {when}. Add a Twitch or YouTube link to show it as a stream",
         describe()
      ));
   } else {
      screen::toast(&format!(
         "Fake activity is on. Others see \"{}\" {when}",
         describe()
      ));
   }
}

fn resend() -> bool {
   match wire::repeat(State::Presence) {
      Ok(()) => true,
      Err(err) => {
         app::note(&format!("presence not resent: {}", err.name()));
         false
      },
   }
}

struct FakeActivity;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   description: "Shows others an activity you pick, like playing a game or watching something, next to your real ones",
   warning: "Shows others an activity you are not really doing",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FakeActivity {
   async fn start() -> Result<(), String> {
      set_up_settings();
      wire::follow(Hook::PresenceSend, Op::Presence).hold()?;
      ACTIVE.set(store::read(ACTIVE_KEY).as_deref() != Some("false"));
      BUTTON.show(flag(PLACE_BUTTON, true), || look(ACTIVE.get()));
      Ok(())
   }

   fn leaving(tag: Hook, op: u32, d: String) -> Verdict {
      if tag == Hook::PresenceSend && op == Op::Presence.number() {
         rewrite(&d)
      } else {
         Verdict::Keep
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      if tag == Hook::Button && matches!(event, view::Touch::Pressed) {
         make_active(!ACTIVE.get());
      }
   }

   async fn changed(key: String, _value: Value) {
      match key.as_str() {
         PLACE_BUTTON => BUTTON.show(flag(PLACE_BUTTON, true), || look(ACTIVE.get())),
         KIND => {
            if !ACTIVE.get() {
               screen::toast("Saved");
            } else if resend() {
               screen::toast("Saved. Others now see it");
            } else {
               screen::toast("Saved. Others see it the next time Discord sends your status");
            }
         },
         NAME | DETAILS | URL => {
            if ACTIVE.get() {
               resend();
            }
         },
         _ => {},
      }
   }
}
