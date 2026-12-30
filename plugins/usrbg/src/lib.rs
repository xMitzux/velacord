use std::collections::HashMap;

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   app,
   build,
   screen,
   screen::{
      Shown,
      Tab,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   web,
};

const VIOLET: u32 = 0x7C5CF6;
const RED: u32 = 0xED4245;
const LIST_URL: &str = "https://usrbg.is-hardly.online/users";
const HOW_TO_URL: &str = "https://github.com/AutumnVN/usrbg#how-to-request-your-own-usrbg-banner";
const FRESH_FOR: u64 = 60 * 60_000;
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

velacord_sdk::memory! {
   TAB: Option<Tab>;
   BANNERS: Option<Banners>;
   SHOWN: Option<Shown>;
   LAST_USER: Option<u64>;
}

fn parse_banners(body: &[u8]) -> Option<Banners> {
   let list = Tree::parse(std::str::from_utf8(body).ok()?)?;
   let field = |key: &str| list.field(key).and_then(|value| value.as_text());
   let base = format!(
      "{}/{}/{}",
      field("endpoint")?.trim_end_matches('/'),
      field("bucket")?,
      field("prefix").unwrap_or_default()
   );
   let tags = list
      .at("users")?
      .entries()
      .into_iter()
      .filter_map(|(id, tag)| Some((id.parse().ok()?, tag.as_text()?)))
      .collect();
   Some(Banners {
      base,
      tags,
      loaded: app::clock(),
   })
}

async fn load_banners() -> Result<(), String> {
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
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
         .is_some_and(|banners| app::clock().saturating_sub(banners.loaded) < FRESH_FOR)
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

fn banner_page(user: u64, problem: Option<&str>) -> Option<Node> {
   let link = banner_url(user).filter(|_| problem.is_none());
   let (title, edge, about) = match (problem, &link) {
      (Some(problem), _) => ("Banners unavailable", RED, problem),
      (None, Some(_)) => ("USRBG banner", VIOLET, "This banner comes from USRBG."),
      (None, None) => ("No banner yet", VIOLET, "This person has no USRBG banner."),
   };
   let card = build::card(Some(title), Some(edge))?;
   if let Some(link) = link {
      card.put(&build::picture(&link, BANNER_WIDTH, BANNER_HEIGHT)?, None);
   }
   card.put(&build::text(about, Lettering::Quiet)?, None);
   if problem.is_some() {
      let again = build::button(Hook::Reload.into(), "Try again", ButtonLook::Second);
      build::add(&card, again);
   }
   let page = build::column(Hook::Part.into(), Gap::Medium)?;
   page.put(&card, None);
   let how_to = build::button(
      Hook::HowTo.into(),
      "Get your own banner",
      ButtonLook::Second,
   );
   page.put(&how_to?, None);
   Some(page)
}

fn show(user: u64, problem: Option<&str>) -> Result<(), String> {
   let page = banner_page(user, problem).ok_or("no part of the page can be drawn")?;
   let shown = TAB.with_borrow(|tab| Some(tab.as_ref()?.show(user, &page)));
   let shown = shown.ok_or("the banner tab is missing")?;
   SHOWN.set(Some(shown.map_err(|err| err.name().to_owned())?));
   Ok(())
}

async fn open_for(user: u64) {
   let problem = ensure_banners().await.err().map(|err| {
      app::warn(&format!("usrbg: {err}"));
      "Banners could not be loaded right now."
   });
   if let Err(err) = show(user, problem) {
      app::warn(&format!("usrbg: {err}"));
      screen::toast("The banner didn't open");
   }
}

struct Usrbg;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Shows free profile banners from USRBG. On a computer, right-click a message and pick Banner. On a phone, open the Banner tab on a profile",
   warning: "When you open Banner, loads the banner list and that person's banner from USRBG, which can see whose banner you look at",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for Usrbg {
   async fn start() -> Result<(), String> {
      let tab = screen::add_tab(Hook::Tab, "Banner", 0).map_err(|err| err.name().to_owned())?;
      if let Err(err) = tab.icon(&Icon::Named("Image".to_owned())) {
         app::note(&format!(
            "usrbg: no icon for the Banner row: {}",
            err.name()
         ));
      }
      TAB.set(Some(tab));
      Ok(())
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (_, Touch::Opened(user)) => {
            LAST_USER.set(Some(user));
            open_for(user).await;
         },
         (Hook::HowTo, Touch::Pressed) => {
            match screen::open_link(HOW_TO_URL) {
               Ok(()) => screen::toast("Opening the USRBG banner request page"),
               Err(_) => screen::toast("The page could not be opened"),
            }
         },
         (Hook::Reload, Touch::Pressed) => {
            BANNERS.set(None);
            if let Some(user) = LAST_USER.with_borrow(|user| *user) {
               screen::toast("Loading banners again");
               open_for(user).await;
            }
         },
         _ => {},
      }
   }
}
