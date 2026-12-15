use std::cell::RefCell;

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
};
use velacord::plugin::{
   appearance::{
      Look,
      LookError,
      theme_css,
   },
   commands::{
      Command,
      register,
   },
   http::{
      Method,
      Request,
      fetch,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Kind as SettingKind,
      Spec,
      define,
   },
   storage,
   types::Place,
   ui::{
      Align,
      Badge,
      Button,
      ButtonStyle,
      Card,
      Component,
      Image,
      Input,
      InputStyle,
      Mounted,
      Node,
      Scroll,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      open_page,
      open_url,
      toast,
   },
};

const GREEN: u32 = 0x57F287;
const BLUE: u32 = 0x5B8DEF;
const GOLD: u32 = 0xF6C453;
const API: &str = "https://themes.equicord.org/api";
const ACTIVE_CSS: &str = "active_css";
const ACTIVE_NAME: &str = "active_name";
const ACTIVE_ID: &str = "active_id";
const MAX_SHOWN: usize = 40;
const MAX_IMPORTS: usize = 6;
const ROOT: u32 = 1;
const SEARCH: u32 = 2;
const STOP: u32 = 3;
const FIRST_ROW: u32 = 100;
const ROW_TAGS: u32 = 2;

#[derive(Clone)]
struct Theme {
   id:          String,
   name:        String,
   description: String,
   authors:     String,
   likes:       u64,
   kind:        String,
   thumbnail:   Option<String>,
   source:      Option<String>,
}

struct Library {
   _mounted: Mounted,
   scroll:   Node,
   list:     Node,
   status:   Node,
   search:   String,
   shown:    Vec<Theme>,
}

#[derive(Default)]
struct Held {
   look:    Option<Look>,
   command: Option<Command>,
   themes:  Vec<Theme>,
}

thread_local! {
   static HELD: RefCell<Held> = RefCell::default();
   static LIBRARY: RefCell<Option<Library>> = const { RefCell::new(None) };
}

fn text_of(value: Option<Value>) -> Option<String> {
   value
      .and_then(|value| value.text())
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

fn author_names(value: Option<Value>) -> String {
   let Some(value) = value else {
      return "someone".to_owned();
   };
   let one = |author: &Value| {
      text_of(author.get("discord_name")).or_else(|| text_of(author.get("github_name")))
   };
   let names = match value.kind() {
      Kind::Array => value.items().iter().filter_map(one).collect::<Vec<_>>(),
      Kind::Object => one(&value).into_iter().collect(),
      _ => Vec::new(),
   };
   if names.is_empty() {
      "someone".to_owned()
   } else {
      names.join(", ")
   }
}

fn read_theme(value: &Value) -> Option<Theme> {
   let id = value
      .get("id")
      .and_then(|id| id.text().or_else(|| id.unsigned().map(|number| number.to_string())))?;
   let name = text_of(value.get("name"))?;
   let https = |url: String| url.starts_with("https://").then_some(url);
   Some(Theme {
      id,
      name,
      description: text_of(value.get("description")).unwrap_or_default(),
      authors: author_names(value.get("author")),
      likes: value.get("likes").and_then(|likes| likes.unsigned()).unwrap_or(0),
      kind: text_of(value.get("type")).unwrap_or_else(|| "theme".to_owned()),
      thumbnail: text_of(value.get("thumbnail_url")).and_then(https),
      source: text_of(value.get("source")).and_then(https),
   })
}

async fn get_text(url: &str) -> Result<String, String> {
   let response = fetch(Request {
      method:  Method::Get,
      url:     url.to_owned(),
      headers: vec![("Accept".to_owned(), "*/*".to_owned())],
      body:    None,
   })
   .await
   .map_err(|err| {
      write(Level::Warn, &format!("theme library request failed: {err:?}"));
      "The theme library can't be reached right now".to_owned()
   })?;
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("theme library answered {}", response.status));
      return Err("The theme library isn't answering right now. Try again later".to_owned());
   }
   String::from_utf8(response.body).map_err(|_| "The theme library sent something unreadable".to_owned())
}

async fn load_themes() -> Result<Vec<Theme>, String> {
   let body = get_text(&format!("{API}/themes")).await?;
   let root = Value::parse(&body).ok_or_else(|| "The theme list couldn't be read".to_owned())?;
   let items = match root.kind() {
      Kind::Array => root.items(),
      Kind::Object => root.entries().into_iter().map(|(_, value)| value).collect(),
      _ => Vec::new(),
   };
   let mut themes = items.iter().filter_map(read_theme).collect::<Vec<_>>();
   themes.sort_by(|a, b| b.likes.cmp(&a.likes));
   Ok(themes)
}

fn import_target(line: &str) -> Option<String> {
   let rest = line.trim().strip_prefix("@import")?.trim();
   let rest = rest.strip_prefix("url(").unwrap_or(rest);
   let quote = rest.chars().next()?;
   let inner = if quote == '"' || quote == '\'' {
      let body = &rest[1..];
      &body[..body.find(quote)?]
   } else {
      &rest[..rest.find(')')?]
   };
   let url = inner.trim();
   url.starts_with("https://").then(|| url.to_owned())
}

async fn inline_imports(css: &str) -> String {
   let mut out = String::with_capacity(css.len());
   let mut fetched = 0;
   for line in css.lines() {
      let target = import_target(line).filter(|_| fetched < MAX_IMPORTS);
      match target {
         Some(url) => {
            fetched += 1;
            match get_text(&url).await {
               Ok(imported) => out.push_str(&imported),
               Err(why) => write(Level::Info, &format!("skipped import {url}: {why}")),
            }
         },
         None => out.push_str(line),
      }
      out.push('\n');
   }
   out
}

fn apply_css(css: &str) -> Result<(), String> {
   match theme_css(css) {
      Ok(look) => {
         HELD.with_borrow_mut(|held| held.look = Some(look));
         Ok(())
      },
      Err(LookError::NotOnThisPlatform) => Err("Themes only work in the desktop app".to_owned()),
      Err(LookError::Failed(why)) => {
         write(Level::Info, &format!("theme refused: {why}"));
         if why.contains("no colors") {
            Err("This theme has no colors Velacord can use".to_owned())
         } else {
            Err("This theme couldn't be turned on".to_owned())
         }
      },
   }
}

fn remember(theme: &Theme, css: &str) {
   let saved = [
      storage::set(ACTIVE_CSS, &css.to_json()),
      storage::set(ACTIVE_NAME, &theme.name.to_json()),
      storage::set(ACTIVE_ID, &theme.id.to_json()),
   ];
   if let Some(err) = saved.into_iter().find_map(Result::err) {
      write(Level::Warn, &format!("theme-library: saving the theme: {}", err.name()));
      toast("The theme is on, but it couldn't be saved for next time");
   }
}

fn stored(key: &str) -> Option<String> {
   storage::get(key).and_then(|json| String::parse(&json))
}

fn turn_off() {
   let had = HELD.with_borrow_mut(|held| held.look.take().is_some());
   for key in [ACTIVE_CSS, ACTIVE_NAME, ACTIVE_ID] {
      storage::delete(key);
   }
   if had {
      toast("Library theme turned off");
   } else {
      toast("No library theme is on");
   }
   redraw();
}

async fn use_theme(theme: Theme) {
   toast(&format!("Downloading {}", theme.name));
   let url = format!("{API}/download/{}", theme.id);
   let css = match get_text(&url).await {
      Ok(css) => css,
      Err(why) => {
         toast(&why);
         return;
      },
   };
   let css = inline_imports(&css).await;
   match apply_css(&css) {
      Ok(()) => {
         remember(&theme, &css);
         toast(&format!("Theme on: {}", theme.name));
         redraw();
      },
      Err(why) => toast(&why),
   }
}

fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

fn text(value: String, style: TextStyle) -> Result<Node, UiError> {
   Node::create(
      ROOT,
      &Component::Text(Text {
         value,
         style,
         color: None,
      }),
   )
}

fn button(tag: u32, label: &str, style: ButtonStyle) -> Result<Node, UiError> {
   Node::create(
      tag,
      &Component::Button(Button {
         label: label.to_owned(),
         icon: None,
         style,
         active: false,
         disabled: false,
      }),
   )
}

fn badge(value: String, color: u32) -> Result<Node, UiError> {
   Node::create_badge(ROOT, &Badge {
      text:  value.clone(),
      color: Some(color),
   })
   .or_else(|_| {
      Node::create(
         ROOT,
         &Component::Text(Text {
            value,
            style: TextStyle::Label,
            color: Some(color),
         }),
      )
   })
}

fn card(accent: Option<u32>) -> Result<Node, UiError> {
   Node::create_card(ROOT, &Card {
      title: None,
      accent,
   })
   .or_else(|_| Node::create(ROOT, &Component::Column(stack(Space::Sm, Align::Stretch))))
}

fn matches(theme: &Theme, search: &str) -> bool {
   if search.is_empty() {
      return true;
   }
   let search = search.to_lowercase();
   [&theme.name, &theme.description, &theme.authors, &theme.kind]
      .iter()
      .any(|field| field.to_lowercase().contains(&search))
}

fn theme_row(index: u32, theme: &Theme, active: Option<&str>) -> Result<Node, UiError> {
   let in_use = active == Some(theme.id.as_str());
   let shell = card(in_use.then_some(GREEN))?;
   let row = Node::create(ROOT, &Component::Row(stack(Space::Md, Align::Start)))?;
   if let Some(url) = &theme.thumbnail {
      row.insert(
         &Node::create(
            ROOT,
            &Component::Image(Image {
               url:    url.clone(),
               width:  160,
               height: 90,
            }),
         )?,
         None,
      );
   }
   let details = Node::create(ROOT, &Component::Column(stack(Space::Xs, Align::Stretch)))?;
   details.insert(&text(theme.name.clone(), TextStyle::Heading)?, None);
   let likes = match theme.likes {
      1 => "1 like".to_owned(),
      count => format!("{count} likes"),
   };
   let chips = Node::create(ROOT, &Component::Row(Stack {
      gap:   Space::Xs,
      align: Align::Center,
      wrap:  true,
   }))?;
   if in_use {
      chips.insert(&badge("In use".to_owned(), GREEN)?, None);
   }
   if !theme.kind.is_empty() {
      chips.insert(&badge(theme.kind.clone(), BLUE)?, None);
   }
   chips.insert(&badge(likes, GOLD)?, None);
   details.insert(&chips, None);
   if !theme.authors.is_empty() {
      details.insert(&text(format!("by {}", theme.authors), TextStyle::Muted)?, None);
   }
   if !theme.description.is_empty() {
      details.insert(&text(theme.description.clone(), TextStyle::Body)?, None);
   }
   let buttons = Node::create(ROOT, &Component::Row(stack(Space::Sm, Align::Center)))?;
   let first = FIRST_ROW + index * ROW_TAGS;
   if in_use {
      buttons.insert(&button(STOP, "Turn this theme off", ButtonStyle::Secondary)?, None);
   } else {
      buttons.insert(&button(first, "Use this theme", ButtonStyle::Primary)?, None);
   }
   if theme.source.is_some() {
      buttons.insert(&button(first + 1, "Open theme page", ButtonStyle::Ghost)?, None);
   }
   details.insert(&buttons, None);
   row.insert(&details, None);
   shell.insert(&row, None);
   Ok(shell)
}

fn build_list(search: &str) -> Result<(Node, Vec<Theme>, usize), UiError> {
   let active = stored(ACTIVE_ID);
   let found = HELD.with_borrow(|held| {
      held
         .themes
         .iter()
         .filter(|theme| matches(theme, search))
         .cloned()
         .collect::<Vec<_>>()
   });
   let total = found.len();
   let shown = found.into_iter().take(MAX_SHOWN).collect::<Vec<_>>();
   let list = Node::create(ROOT, &Component::Column(stack(Space::Md, Align::Stretch)))?;
   for (index, theme) in (0u32..).zip(&shown) {
      list.insert(&theme_row(index, theme, active.as_deref())?, None);
   }
   Ok((list, shown, total))
}

fn status_line(total: usize, shown: usize) -> String {
   let active = stored(ACTIVE_NAME).map_or_else(String::new, |name| format!(" Using: {name}."));
   match total {
      0 => format!("No themes match your search.{active}"),
      _ if total > shown => format!("Showing {shown} of {total} themes. Search to narrow it down.{active}"),
      1 => format!("1 theme.{active}"),
      _ => format!("{total} themes.{active}"),
   }
}

async fn open_library() -> Result<(), String> {
   let empty = HELD.with_borrow(|held| held.themes.is_empty());
   if empty {
      toast("Loading the theme library");
      let themes = load_themes().await?;
      HELD.with_borrow_mut(|held| held.themes = themes);
   }
   let ui = |err: UiError| {
      write(Level::Warn, &format!("theme library page: {}", err.name()));
      "Couldn't open the theme library".to_owned()
   };
   let root = Node::create(ROOT, &Component::Column(stack(Space::Md, Align::Stretch))).map_err(ui)?;
   let top = Node::create(ROOT, &Component::Row(stack(Space::Sm, Align::Center))).map_err(ui)?;
   top.insert(
      &Node::create(
         SEARCH,
         &Component::Input(Input {
            initial:     String::new(),
            placeholder: "Search themes".to_owned(),
            style:       InputStyle::Search,
            multiline:   false,
         }),
      )
      .map_err(ui)?,
      None,
   );
   top.insert(
      &button(STOP, "Turn library theme off", ButtonStyle::Secondary).map_err(ui)?,
      None,
   );
   root.insert(&top, None);
   let (list, shown, total) = build_list("").map_err(ui)?;
   let status = text(status_line(total, shown.len()), TextStyle::Muted).map_err(ui)?;
   root.insert(&status, None);
   let scroll = Node::create(
      ROOT,
      &Component::Scroll(Scroll {
         max_height: None,
         columns:    1,
      }),
   )
   .map_err(ui)?;
   scroll.insert(&list, None);
   root.insert(&scroll, None);
   let mounted = open_page("Theme library", &root).map_err(ui)?;
   LIBRARY.set(Some(Library {
      _mounted: mounted,
      scroll,
      list,
      status,
      search: String::new(),
      shown,
   }));
   Ok(())
}

fn redraw() {
   LIBRARY.with_borrow_mut(|library| {
      let Some(library) = library.as_mut() else {
         return;
      };
      let Ok((list, shown, total)) = build_list(&library.search) else {
         return;
      };
      library.scroll.remove(&library.list);
      library.scroll.insert(&list, None);
      let _ = library.status.update(&Component::Text(Text {
         value: status_line(total, shown.len()),
         style: TextStyle::Muted,
         color: None,
      }));
      library.list = list;
      library.shown = shown;
   });
}

async fn show_library() {
   if let Err(why) = open_library().await {
      write(Level::Warn, &format!("theme library: {why}"));
      toast(&why);
   }
}

fn define_settings() {
   define(&[
      Spec {
         key:         "open_library".to_owned(),
         title:       "Open theme library".to_owned(),
         description: Some("Browse community themes and turn one on".to_owned()),
         kind:        SettingKind::Button(None),
      },
      Spec {
         key:         "turn_off".to_owned(),
         title:       "Turn library theme off".to_owned(),
         description: Some("Go back to Discord's own colors".to_owned()),
         kind:        SettingKind::Button(None),
      },
   ]);
}

struct ThemeLibrary;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [http],
   description: "Lets you browse community themes and turn one on with a click, also with /themes",
   warning: "When you open it, loads the theme list and pictures from an outside theme website. Using a theme downloads it from there and can load parts of it from other websites",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for ThemeLibrary {
   async fn init() -> Result<(), String> {
      define_settings();
      if let Some(css) = stored(ACTIVE_CSS)
         && let Err(why) = apply_css(&css)
      {
         write(Level::Warn, &format!("saved library theme not applied: {why}"));
      }
      match register(1, "themes", "Browse community themes", None) {
         Ok(command) => HELD.with_borrow_mut(|held| held.command = Some(command)),
         Err(err) => write(Level::Info, &format!("no /themes command: {err:?}")),
      }
      Ok(())
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "open_library" => show_library().await,
         "turn_off" => turn_off(),
         _ => {},
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      show_library().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (ROOT, Event::Dismissed) => LIBRARY.set(None),
         (SEARCH, Event::Input(search) | Event::Submit(search)) => {
            LIBRARY.with_borrow_mut(|library| {
               if let Some(library) = library.as_mut() {
                  library.search = search.trim().to_owned();
               }
            });
            redraw();
         },
         (STOP, Event::Press) => turn_off(),
         (tag, Event::Press) if tag >= FIRST_ROW => {
            let offset = tag - FIRST_ROW;
            let index = usize::try_from(offset / ROW_TAGS).unwrap_or(usize::MAX);
            let Some(theme) = LIBRARY.with_borrow(|library| {
               library.as_ref().and_then(|library| library.shown.get(index).cloned())
            }) else {
               return;
            };
            if offset % ROW_TAGS == 0 {
               use_theme(theme).await;
            } else if let Some(source) = &theme.source {
               match open_url(source) {
                  Ok(()) => toast("Opened the theme page in your browser"),
                  Err(_) => toast("Couldn't open the theme page"),
               }
            }
         },
         _ => {},
      }
   }
}
