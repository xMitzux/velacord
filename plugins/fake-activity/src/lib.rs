use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::{
   gateway_send_handler::Verdict,
   ui_handler::Event as UiEvent,
};
use velacord::plugin::{
   gateway_send::{
      SendHook,
      intercept,
      resend_presence,
   },
   json::Value as Json,
   log::{
      Level,
      write,
   },
   settings::{
      Choice as SettingChoice,
      Kind,
      Select,
      Spec,
      SwitchSpec,
      Value,
      define,
      get,
   },
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      mount,
      toast,
   },
};
use velacord_sdk::{
   SendOp,
   Slot,
};

const KIND: &str = "kind";
const NAME: &str = "name";
const DETAILS: &str = "details";
const URL: &str = "url";
const SHOW_BUTTON: &str = "showButton";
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

struct PanelButton {
   node:     Node,
   _mounted: Mounted,
}

thread_local! {
   static ACTIVE: Cell<bool> = const { Cell::new(true) };
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
   static BUTTON: RefCell<Option<PanelButton>> = const { RefCell::new(None) };
}

fn choice(value: &str, label: &str) -> SettingChoice {
   SettingChoice {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn text_spec(key: &str, title: &str, description: &str) -> Spec {
   Spec {
      key:         key.to_owned(),
      title:       title.to_owned(),
      description: Some(description.to_owned()),
      kind:        Kind::Text(String::new()),
   }
}

fn define_settings() {
   define(&[
      Spec {
         key:         KIND.to_owned(),
         title:       "Activity type".to_owned(),
         description: Some("What others see in front of the name".to_owned()),
         kind:        Kind::Select(Select {
            options: vec![
               choice("playing", "Playing"),
               choice("streaming", "Streaming"),
               choice("listening", "Listening to"),
               choice("watching", "Watching"),
               choice("competing", "Competing in"),
            ],
            default: "playing".to_owned(),
         }),
      },
      text_spec(NAME, "Name", "The game, show or thing others see, like Minecraft. Nothing is shown while this is empty"),
      text_spec(DETAILS, "Details", "An optional second line under the name"),
      text_spec(
         URL,
         "Stream link",
         "A Twitch or YouTube link, only used for Streaming. Discord ignores other links",
      ),
      Spec {
         key:         SHOW_BUTTON.to_owned(),
         title:       "Button next to your mic".to_owned(),
         description: Some("Show a button to turn the fake activity on or off".to_owned()),
         kind:        Kind::Switch(SwitchSpec {
            default: true,
            holds:   None,
         }),
      },
   ]);
}

fn text(key: &str) -> String {
   match get(key) {
      Value::Text(text) => text.trim().chars().take(LONGEST_TEXT).collect(),
      _ => String::new(),
   }
}

fn flag(key: &str, default: bool) -> bool {
   match get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

fn kind() -> Activity {
   Activity::parse(&text(KIND))
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn stream_url(url: &str) -> Option<&str> {
   let lower = url.to_ascii_lowercase();
   let allowed = ["https://twitch.tv/", "https://www.twitch.tv/", "https://youtube.com/", "https://www.youtube.com/", "https://youtu.be/"];
   allowed.iter().any(|prefix| lower.starts_with(prefix)).then_some(url)
}

fn activity_json() -> Option<String> {
   let name = text(NAME);
   if name.is_empty() {
      return None;
   }
   let kind = kind();
   let mut fields = vec![
      format!("\"name\":{}", quoted(&name)),
      format!("\"type\":{}", kind.code()),
   ];
   let details = text(DETAILS);
   if !details.is_empty() {
      fields.push(format!("\"details\":{}", quoted(&details)));
   }
   if kind == Activity::Streaming {
      let url = text(URL);
      if let Some(url) = stream_url(&url) {
         fields.push(format!("\"url\":{}", quoted(url)));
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
   let Some(presence) = Json::parse(d) else {
      return Verdict::Keep;
   };
   let name = text(NAME);
   let mut kept = presence
      .get("activities")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .filter(|activity| {
         let same_name = activity.get("name").and_then(|value| value.text()).as_deref() == Some(name.as_str());
         let same_kind = activity.get("type").and_then(|value| value.unsigned()) == Some(u64::from(kind().code()));
         !(same_name && same_kind)
      })
      .map(Json::to_text)
      .collect::<Vec<_>>();
   kept.push(fake);
   if presence.set("activities", &format!("[{}]", kept.join(","))) {
      Verdict::Replace(presence.to_text())
   } else {
      Verdict::Keep
   }
}

fn icon() -> Icon {
   Icon::Svg(
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M7 7h10a5 5 0 0 1 4.9 6l-.8 3.9a2.6 2.6 0 0 1-4.6 1.1L14.8 16H9.2l-1.7 2a2.6 2.6 0 0 1-4.6-1.1L2.1 13A5 5 0 0 1 7 7Zm1 3v1.5H6.5v1.5H8v1.5h1.5V13H11v-1.5H9.5V10H8Zm7.5 1a1 1 0 1 0 0 2 1 1 0 0 0 0-2Zm2.5-1a1 1 0 1 0 0 2 1 1 0 0 0 0-2Z"/></svg>"##
         .to_owned(),
   )
}

fn look(on: bool) -> Component {
   Component::Button(Button {
      label:    if on { "Fake activity: on".to_owned() } else { "Fake activity: off".to_owned() },
      icon:     Some(icon()),
      style:    ButtonStyle::Icon,
      active:   on,
      disabled: false,
   })
}

fn redraw() {
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.update(&look(ACTIVE.get()));
      }
   });
}

fn show_button(on: bool) {
   if !on {
      BUTTON.set(None);
      return;
   }
   if BUTTON.with_borrow(Option::is_some) {
      return;
   }
   let made = Node::create(Hook::Button.into(), &look(ACTIVE.get()))
      .and_then(|node| Ok((mount(Slot::AccountActions.name(), &node)?, node)));
   match made {
      Ok((mounted, node)) => {
         BUTTON.set(Some(PanelButton {
            node,
            _mounted: mounted,
         }));
      },
      Err(err) => write(Level::Info, &format!("no account button: {}", err.name())),
   }
}

fn describe() -> String {
   let name = text(NAME);
   format!("{} {name}", kind().phrase())
}

fn set_active(on: bool) {
   ACTIVE.set(on);
   if let Err(err) = storage::set(ACTIVE_KEY, if on { "true" } else { "false" }) {
      write(Level::Warn, &format!("saving {ACTIVE_KEY}: {}", err.name()));
   }
   redraw();
   let sent = resend();
   let when = if sent { "now" } else { "the next time Discord sends your status" };
   if !on {
      toast(if sent {
         "Fake activity is off. It is gone now"
      } else {
         "Fake activity is off. It goes away the next time Discord sends your status"
      });
   } else if text(NAME).is_empty() {
      toast("Fake activity is on, but it has no name yet. Add one in the plugin settings");
   } else if kind() == Activity::Streaming && stream_url(&text(URL)).is_none() {
      toast(&format!(
         "Fake activity is on. Others see \"{}\" {when}. Add a Twitch or YouTube link to show it as a stream",
         describe()
      ));
   } else {
      toast(&format!("Fake activity is on. Others see \"{}\" {when}", describe()));
   }
}

fn resend() -> bool {
   match resend_presence() {
      Ok(()) => true,
      Err(err) => {
         write(Level::Info, &format!("presence not resent: {}", err.name()));
         false
      },
   }
}

struct FakeActivity;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "desktop",
   grants: [gateway_send],
   description: "Shows others an activity you pick, like playing a game or watching something, next to your real ones",
   warning: "Shows others an activity you are not really doing",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FakeActivity {
   async fn init() -> Result<(), String> {
      define_settings();
      let hook = intercept(Hook::PresenceSend.into(), SendOp::PresenceUpdate.op())?;
      HOOK.set(Some(hook));
      ACTIVE.set(storage::get(ACTIVE_KEY).as_deref() != Some("false"));
      show_button(flag(SHOW_BUTTON, true));
      Ok(())
   }

   fn gateway_send(tag: Hook, op: u32, d: String) -> Verdict {
      if tag == Hook::PresenceSend && op == SendOp::PresenceUpdate.op() {
         rewrite(&d)
      } else {
         Verdict::Keep
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      if tag == Hook::Button && matches!(event, UiEvent::Press) {
         set_active(!ACTIVE.get());
      }
   }

   async fn setting_changed(key: String, _value: Value) {
      match key.as_str() {
         SHOW_BUTTON => show_button(flag(SHOW_BUTTON, true)),
         KIND => {
            if !ACTIVE.get() {
               toast("Saved");
            } else if resend() {
               toast("Saved. Others now see it");
            } else {
               toast("Saved. Others see it the next time Discord sends your status");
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
