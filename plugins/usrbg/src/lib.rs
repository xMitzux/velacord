use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   host::now,
   http::{
      Method,
      Request,
      fetch,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Align,
      Button,
      ButtonStyle,
      Card,
      Component,
      Image,
      Mounted,
      Node,
      ProfileTab,
      Space,
      Stack,
      Text,
      TextStyle,
      add_profile_tab,
      open_url,
      toast,
   },
};

const VIOLET: u32 = 0x7C5CF6;
const RED: u32 = 0xED4245;
const LIST_URL: &str = "https://usrbg.is-hardly.online/users";
const HOW_TO_URL: &str = "https://github.com/AutumnVN/usrbg#how-to-request-your-own-usrbg-banner";
const FRESH_MS: u64 = 60 * 60_000;
const BANNER_WIDTH: u32 = 600;
const BANNER_HEIGHT: u32 = 240;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Tab,
   Part,
   HowTo,
   Reload,
}

struct Banners {
   base:   String,
   tags:   HashMap<u64, String>,
   loaded: u64,
}

struct Shown {
   _root:    Node,
   _parts:   Vec<Node>,
   _mounted: Mounted,
}

thread_local! {
   static TAB: RefCell<Option<ProfileTab>> = const { RefCell::new(None) };
   static BANNERS: RefCell<Option<Banners>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static LAST_USER: RefCell<Option<u64>> = const { RefCell::new(None) };
}

fn parse_banners(body: &[u8]) -> Option<Banners> {
   let list = Value::parse(std::str::from_utf8(body).ok()?)?;
   let field = |key: &str| list.get(key).and_then(|value| value.text());
   let base = format!(
      "{}/{}/{}",
      field("endpoint")?.trim_end_matches('/'),
      field("bucket")?,
      field("prefix").unwrap_or_default()
   );
   let tags = list
      .get("users")?
      .entries()
      .into_iter()
      .filter_map(|(id, tag)| Some((id.parse().ok()?, tag.text()?)))
      .collect();
   Some(Banners {
      base,
      tags,
      loaded: now(),
   })
}

async fn load_banners() -> Result<(), String> {
   let response = fetch(Request {
      method:  Method::Get,
      url:     LIST_URL.to_owned(),
      headers: Vec::new(),
      body:    None,
   })
   .await
   .map_err(String::from)?;
   if response.status != 200 {
      return Err(format!("the banner list answered {}", response.status));
   }
   let banners = parse_banners(&response.body).ok_or("the banner list could not be read")?;
   BANNERS.set(Some(banners));
   Ok(())
}

async fn ensure_banners() -> Result<(), String> {
   let fresh = BANNERS.with_borrow(|banners| {
      banners
         .as_ref()
         .is_some_and(|banners| now().saturating_sub(banners.loaded) < FRESH_MS)
   });
   if fresh {
      return Ok(());
   }
   load_banners().await
}

fn banner_url(user: u64) -> Option<String> {
   BANNERS.with_borrow(|banners| {
      let banners = banners.as_ref()?;
      let tag = banners.tags.get(&user)?;
      Some(format!("{}{user}?{tag}", banners.base))
   })
}

fn text(value: &str, style: TextStyle) -> Result<Node, String> {
   Node::create(Hook::Part.into(), &Component::Text(Text {
      value: value.to_owned(),
      style,
      color: None,
   }))
   .map_err(|err| err.name().to_owned())
}

fn button(tag: Hook, label: &str) -> Result<Node, String> {
   Node::create(tag.into(), &Component::Button(Button {
      label:    label.to_owned(),
      icon:     None,
      style:    ButtonStyle::Secondary,
      active:   false,
      disabled: false,
   }))
   .map_err(|err| err.name().to_owned())
}

fn card(title: &str, accent: u32) -> Result<Node, String> {
   Node::create_card(Hook::Part.into(), &Card {
      title:  Some(title.to_owned()),
      accent: Some(accent),
   })
   .or_else(|_| {
      let fallback = Node::create(Hook::Part.into(), &Component::Column(Stack {
         gap:   Space::Sm,
         align: Align::Stretch,
         wrap:  false,
      }))
      .map_err(|err| err.name().to_owned())?;
      fallback.insert(&text(title, TextStyle::Heading)?, None);
      Ok(fallback)
   })
}

fn show(user: u64, problem: Option<&str>) -> Result<(), String> {
   let root = Node::create(Hook::Part.into(), &Component::Column(Stack {
      gap:   Space::Md,
      align: Align::Stretch,
      wrap:  false,
   }))
   .map_err(|err| err.name().to_owned())?;
   let mut parts = Vec::new();
   let section = if let Some(problem) = problem {
      let section = card("Banners unavailable", RED)?;
      parts.push(text(problem, TextStyle::Muted)?);
      parts.push(button(Hook::Reload, "Try again")?);
      section
   } else if let Some(url) = banner_url(user) {
      let section = card("USRBG banner", VIOLET)?;
      parts.push(
         Node::create(Hook::Part.into(), &Component::Image(Image {
            url,
            width: BANNER_WIDTH,
            height: BANNER_HEIGHT,
         }))
         .map_err(|err| err.name().to_owned())?,
      );
      parts.push(text("This banner comes from USRBG.", TextStyle::Muted)?);
      section
   } else {
      let section = card("No banner yet", VIOLET)?;
      parts.push(text("This person has no USRBG banner.", TextStyle::Muted)?);
      section
   };
   for part in &parts {
      section.insert(part, None);
   }
   root.insert(&section, None);
   let how_to = button(Hook::HowTo, "Get your own banner")?;
   root.insert(&how_to, None);
   parts.push(how_to);
   parts.push(section);
   let mounted = TAB
      .with_borrow(|tab| tab.as_ref().map(|tab| tab.show(user, &root)))
      .ok_or("the banner tab is missing")?
      .map_err(|err| err.name().to_owned())?;
   SHOWN.set(Some(Shown {
      _root:    root,
      _parts:   parts,
      _mounted: mounted,
   }));
   Ok(())
}

async fn open_for(user: u64) {
   let problem = ensure_banners().await.err().map(|err| {
      write(Level::Warn, &format!("usrbg: {err}"));
      "Banners could not be loaded right now."
   });
   if let Err(err) = show(user, problem) {
      write(Level::Warn, &format!("usrbg: {err}"));
      toast("The banner could not be shown");
   }
}

struct Usrbg;

#[velacord_sdk::plugin(
   tags: Hook,
   min_velacord: "2026.12.22.0400",
   grants: [http],
   description: "Shows free profile banners from USRBG. On a computer, right-click a message and pick Banner. On a phone, open the Banner tab on a profile",
   warning: "When you open Banner, loads the banner list and that person's banner from USRBG, which can see whose banner you look at",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for Usrbg {
   async fn init() -> Result<(), String> {
      let tab = add_profile_tab(Hook::Tab.into(), "Banner", 0).map_err(|err| err.name().to_owned())?;
      if let Err(err) = tab.set_icon(&Icon::Mana("Image".to_owned())) {
         write(Level::Info, &format!("usrbg: no icon for the Banner row: {}", err.name()));
      }
      TAB.set(Some(tab));
      Ok(())
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      match (tag, event) {
         (_, Event::Opened(user)) => {
            LAST_USER.set(Some(user));
            open_for(user).await;
         },
         (Hook::HowTo, Event::Press) => {
            match open_url(HOW_TO_URL) {
               Ok(()) => toast("Opening the USRBG banner request page"),
               Err(_) => toast("The page could not be opened"),
            }
         },
         (Hook::Reload, Event::Press) => {
            BANNERS.set(None);
            if let Some(user) = LAST_USER.with_borrow(|user| *user) {
               toast("Loading banners again");
               open_for(user).await;
            }
         },
         _ => {},
      }
   }
}
