use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Spot,
   app,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   rest::{
      self,
      Method,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
      Slot,
   },
   store,
   view::{
      Align,
      Badge,
      Button,
      ButtonLook,
      Card,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Part,
      Picture,
      Scroll,
      Stack,
      Touch,
      Words,
   },
};

const KEY: &str = "collections";
const PICKER_BUTTON: u32 = 1;
const GIF_ACTION: u32 = 2;
const PAGE_ROOT: u32 = 3;
const NEW_ROOT: u32 = 4;
const NEW_INPUT: u32 = 5;
const NEW_SAVE: u32 = 6;
const IMPORT: u32 = 7;
const FIRST_DYNAMIC: u32 = 1000;
const NAME_CHARS: usize = 40;

const FOLDER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M3 5.5A2.5 2.5 0 0 1 5.5 3h4.09c.66 0 1.3.26 1.77.73L12.83 5.2h5.67A2.5 2.5 0 0 1 21 7.7v10.8a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 18.5Zm6 6.5v4h1.5v-1.4h1.8v-1.2h-1.8v-.2h2V12Zm4.2 0v4h1.5v-4Zm2.6 0v4h1.5v-1.4h1.6v-1.2h-1.6v-.2h1.9V12Z"/></svg>"##;

#[derive(Clone, PartialEq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Gif {
   url:    String,
   #[json(usual)]
   src:    String,
   #[json(usual)]
   width:  u32,
   #[json(usual)]
   height: u32,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Collection {
   name: String,
   #[json(usual)]
   gifs: Vec<Gif>,
}

#[derive(Clone, Copy)]
enum Act {
   Send(usize, usize),
   CopyLink(usize, usize),
   Remove(usize, usize),
   Delete(usize),
}

struct Page {
   _mounted: Shown,
   root:     Node,
   body:     Node,
}

#[derive(Default)]
struct State {
   button: Option<(Node, Shown)>,
   action: Option<Entry>,
   page:   Option<Page>,
   acts:   HashMap<u32, Act>,
   naming: Option<(Shown, Gif, String)>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load() -> Vec<Collection> {
   store::load::<Vec<Collection>>(KEY).unwrap_or_default()
}

fn save(collections: &[Collection]) -> bool {
   match store::save(KEY, &collections.to_vec()) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("saving collections: {err:?}"));
         screen::toast("Couldn't save your GIF collections");
         false
      },
   }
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

fn node(tag: u32, component: &Part) -> Option<Node> {
   Node::new(tag, component)
      .inspect_err(|err| app::warn(&format!("building the collections page: {}", err.name())))
      .ok()
}

fn stack(gap: Gap, align: Align, wrap: bool) -> Stack {
   Stack {
      gap,
      align,
      wraps: wrap,
   }
}

fn text(value: &str, style: Lettering) -> Option<Node> {
   node(
      0,
      &Part::Words(Words {
         text:      value.to_owned(),
         lettering: style,
         color:     None,
      }),
   )
}

fn button(tag: u32, label: &str, icon: Option<&str>, style: ButtonLook) -> Option<Node> {
   node(
      tag,
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     icon.map(|name| Icon::Named(name.to_owned())),
         look:     style,
         active:   false,
         disabled: false,
      }),
   )
}

const VIOLET: u32 = 0x7C_5CF6;

fn card(title: &str, accent: Option<u32>) -> Option<Node> {
   Node::new(
      0,
      &Part::Card(Card {
         title: Some(title.to_owned()),
         edge:  accent,
      }),
   )
   .ok()
   .or_else(|| {
      let fallback = node(0, &Part::Column(stack(Gap::Small, Align::Stretch, false)))?;
      fallback.put(&text(title, Lettering::Title)?, None);
      Some(fallback)
   })
}

fn badge(value: &str, color: u32) -> Option<Node> {
   Node::new(
      0,
      &Part::Badge(Badge {
         text:  value.to_owned(),
         color: Some(color),
      }),
   )
   .ok()
   .or_else(|| text(value, Lettering::Label))
}

fn fit(gif: &Gif, width: u32, height: u32) -> (u32, u32) {
   if gif.width == 0 || gif.height == 0 {
      return (width, height);
   }
   let scale =
      (f64::from(width) / f64::from(gif.width)).min(f64::from(height) / f64::from(gif.height));
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "fits the box"
   )]
   let side = |length: u32| (f64::from(length) * scale).round().max(1.0) as u32;
   (side(gif.width), side(gif.height))
}

fn body(collections: &[Collection]) -> Option<(Node, HashMap<u32, Act>)> {
   let mut acts = HashMap::new();
   let mut next = FIRST_DYNAMIC;
   let mut tag = |act: Act| {
      next += 1;
      acts.insert(next, act);
      next
   };
   let column = node(0, &Part::Column(stack(Gap::Medium, Align::Stretch, false)))?;
   if collections.is_empty() {
      let empty = card("No collections yet", None)?;
      empty.put(
         &text(
            "Right-click a GIF in the GIF picker and pick Add to a collection",
            Lettering::Quiet,
         )?,
         None,
      );
      column.put(&empty, None);
   }
   for (index, collection) in collections.iter().enumerate() {
      let holder = card(&collection.name, Some(VIOLET))?;
      let header = node(0, &Part::Row(stack(Gap::Small, Align::Middle, false)))?;
      let count = if collection.gifs.len() == 1 {
         "1 GIF".to_owned()
      } else {
         format!("{} GIFs", collection.gifs.len())
      };
      if let Some(count) = badge(&count, VIOLET) {
         header.put(&count, None);
      }
      header.put(
         &button(
            tag(Act::Delete(index)),
            "Delete this collection",
            Some("Trash"),
            ButtonLook::Symbol,
         )?,
         None,
      );
      holder.put(&header, None);
      column.put(&holder, None);
      if collection.gifs.is_empty() {
         holder.put(&text("This collection is empty", Lettering::Quiet)?, None);
         continue;
      }
      let grid = node(
         0,
         &Part::Scroll(Scroll {
            tallest: None,
            columns: 3,
         }),
      )?;
      for (position, gif) in collection.gifs.iter().enumerate() {
         let cell = node(0, &Part::Column(stack(Gap::Tiny, Align::Middle, false)))?;
         let (width, height) = fit(gif, 160, 120);
         let shown = if gif.src.is_empty() {
            &gif.url
         } else {
            &gif.src
         };
         cell.put(
            &node(
               0,
               &Part::Picture(Picture {
                  url: shown.clone(),
                  width,
                  height,
               }),
            )?,
            None,
         );
         let tools = node(0, &Part::Row(stack(Gap::Tiny, Align::Middle, false)))?;
         tools.put(
            &button(
               tag(Act::Send(index, position)),
               "Send this GIF",
               Some("SendMessage"),
               ButtonLook::Symbol,
            )?,
            None,
         );
         tools.put(
            &button(
               tag(Act::CopyLink(index, position)),
               "Copy link",
               Some("Link"),
               ButtonLook::Symbol,
            )?,
            None,
         );
         tools.put(
            &button(
               tag(Act::Remove(index, position)),
               "Remove from collection",
               Some("Trash"),
               ButtonLook::Symbol,
            )?,
            None,
         );
         cell.put(&tools, None);
         grid.put(&cell, None);
      }
      holder.put(&grid, None);
   }
   Some((column, acts))
}

fn open_collections() -> Option<()> {
   let root = node(
      PAGE_ROOT,
      &Part::Column(stack(Gap::Medium, Align::Stretch, false)),
   )?;
   root.put(
      &button(
         IMPORT,
         "Copy my favorite GIFs into a collection",
         Some("Gif"),
         ButtonLook::Second,
      )?,
      None,
   );
   let (list, acts) = body(&load())?;
   root.put(&list, None);
   let mounted = screen::open_page("GIF collections", &root).ok()?;
   STATE.with_borrow_mut(|state| {
      state.acts = acts;
      state.page = Some(Page {
         _mounted: mounted,
         root,
         body: list,
      });
   });
   Some(())
}

fn redraw() {
   let Some((list, acts)) = body(&load()) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      let Some(page) = state.page.as_mut() else {
         return;
      };
      page.root.take(&page.body);
      page.root.put(&list, None);
      page.body = list;
      state.acts = acts;
   });
}

fn add_to(collections: &mut Vec<Collection>, index: usize, gif: Gif) -> bool {
   let Some(collection) = collections.get_mut(index) else {
      return false;
   };
   if collection.gifs.iter().any(|known| known.url == gif.url) {
      return false;
   }
   collection.gifs.push(gif);
   true
}

fn open_naming(gif: Gif) -> Option<()> {
   let root = node(
      NEW_ROOT,
      &Part::Column(stack(Gap::Medium, Align::Stretch, false)),
   )?;
   root.put(
      &node(
         NEW_INPUT,
         &Part::Input(Input {
            text:       String::new(),
            hint:       "Name, like Reactions".to_owned(),
            look:       InputLook::Normal,
            many_lines: false,
         }),
      )?,
      None,
   );
   let footer = button(NEW_SAVE, "Create and add", None, ButtonLook::Main)?;
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "New GIF collection".to_owned(),
         subtitle: None,
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )
   .ok()?;
   STATE.with_borrow_mut(|state| state.naming = Some((mounted, gif, String::new())));
   Some(())
}

fn create_from_naming() {
   let Some((gif, name)) = STATE.with_borrow(|state| {
      state
         .naming
         .as_ref()
         .map(|(_, gif, name)| (gif.clone(), name.trim().to_owned()))
   }) else {
      return;
   };
   if name.is_empty() {
      screen::toast("Give the collection a name");
      return;
   }
   let name = name.chars().take(NAME_CHARS).collect::<String>();
   let mut collections = load();
   if collections
      .iter()
      .any(|collection| collection.name.eq_ignore_ascii_case(&name))
   {
      screen::toast("You already have a collection with that name");
      return;
   }
   collections.push(Collection {
      name: name.clone(),
      gifs: vec![gif],
   });
   if save(&collections) {
      STATE.with_borrow_mut(|state| state.naming = None);
      screen::toast(&format!("Added to {name}"));
      redraw();
   }
}

async fn send_gif(channel: u64, url: &str) {
   let result = rest::send(
      Method::Post,
      format!("/channels/{channel}/messages"),
      Some(format!("{{\"content\":{}}}", quoted(url))),
   )
   .await;
   match result {
      Ok(response) if (200..300).contains(&response.status) => screen::toast("GIF sent"),
      Ok(response) => {
         app::warn(&format!("sending a GIF: status {}", response.status));
         screen::toast("Discord didn't send the GIF. You may not be allowed to post here");
      },
      Err(err) => {
         app::warn(&format!("sending a GIF: {}", err.name()));
         screen::toast("Couldn't send the GIF. Try again in a moment");
      },
   }
}

async fn import_favorites() {
   let favorites = match rest::saved_gifs().await {
      Ok(list) => list,
      Err(err) => {
         app::warn(&format!("reading favorite GIFs: {err:?}"));
         screen::toast("Couldn't read your favorite GIFs");
         return;
      },
   };
   if favorites.is_empty() {
      screen::toast("You have no favorite GIFs yet");
      return;
   }
   let mut collections = load();
   let index = match collections
      .iter()
      .position(|collection| collection.name == "Favorites")
   {
      Some(index) => index,
      None => {
         collections.push(Collection {
            name: "Favorites".to_owned(),
            gifs: Vec::new(),
         });
         collections.len() - 1
      },
   };
   let mut added = 0;
   for favorite in favorites {
      let gif = Gif {
         url:    favorite.url,
         src:    favorite.src,
         width:  favorite.width,
         height: favorite.height,
      };
      if add_to(&mut collections, index, gif) {
         added += 1;
      }
   }
   if save(&collections) {
      screen::toast(&format!("Copied {added} GIFs into Favorites"));
      redraw();
   }
}

async fn run_act(act: Act, place: &Spot) {
   let mut collections = load();
   match act {
      Act::Send(index, position) => {
         let Some(gif) = collections
            .get(index)
            .and_then(|collection| collection.gifs.get(position))
         else {
            return;
         };
         let Some(channel) = place.channel else {
            screen::toast("Open a channel first");
            return;
         };
         send_gif(channel, &gif.url).await;
      },
      Act::CopyLink(index, position) => {
         if let Some(gif) = collections
            .get(index)
            .and_then(|collection| collection.gifs.get(position))
         {
            screen::copy(&gif.url);
            screen::toast("Copied the GIF link");
         }
      },
      Act::Remove(index, position) => {
         let Some(collection) = collections.get_mut(index) else {
            return;
         };
         if position < collection.gifs.len() {
            collection.gifs.remove(position);
            if save(&collections) {
               screen::toast("Removed from the collection");
               redraw();
            }
         }
      },
      Act::Delete(index) => {
         let Some(name) = collections
            .get(index)
            .map(|collection| collection.name.clone())
         else {
            return;
         };
         let picked = screen::ask(
            Some(format!("Delete {name}?")),
            Some("The GIFs stay on the internet, only this collection goes away".to_owned()),
            screen::risky_or_cancel("Delete"),
         )
         .await;
         if picked != Some(0) {
            return;
         }
         collections.remove(index);
         if save(&collections) {
            screen::toast(&format!("Deleted {name}"));
            redraw();
         }
      },
   }
}

struct GifCollections;

#[velacord_sdk::plugin(
   web: true,
   description: "Lets you sort GIFs into your own named collections and send them from the GIF picker",
   warning: "Opening your collections can load the GIFs straight from the site they are on, like Tenor or Giphy. Saves your collections with the GIF links on this PC",
   version: "1.1.4",
   author: "Velacord",
   enabled: false,
   platform: "desktop",
)]
impl Plugin for GifCollections {
   async fn start() -> Result<(), String> {
      let action = menus::add(
         GIF_ACTION,
         Menu::Gif,
         &Row::of(Choice {
            label:  "Add to a collection".to_owned(),
            icon:   Some(Icon::Drawn(FOLDER.to_owned())),
            danger: false,
         }),
      )
      .map_err(|err| format!("no GIF menu: {}", err.name()))?;
      let picker = Node::new(
         PICKER_BUTTON,
         &Part::Button(Button {
            label:    "Open GIF collections".to_owned(),
            icon:     Some(Icon::Drawn(FOLDER.to_owned())),
            look:     ButtonLook::Symbol,
            active:   false,
            disabled: false,
         }),
      )?;
      let mounted = screen::place(Slot::GifPicker, &picker)
         .inspect_err(|err| app::note(&format!("no GIF picker button: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.action = Some(action);
         state.button = mounted.map(|mounted| (picker, mounted));
      });
      Ok(())
   }

   async fn gif_chosen(_tag: u32, picked: menus::Gif) {
      let gif = Gif {
         url:    picked.url,
         src:    picked.src.unwrap_or_default(),
         width:  picked.width,
         height: picked.height,
      };
      let mut collections = load();
      let mut options = collections
         .iter()
         .map(|collection| {
            Choice {
               label:  collection.name.clone(),
               icon:   None,
               danger: false,
            }
         })
         .collect::<Vec<_>>();
      options.push(Choice {
         label:  "New collection".to_owned(),
         icon:   None,
         danger: false,
      });
      let Some(picked) =
         screen::ask(Some("Add to which collection?".to_owned()), None, options).await
      else {
         return;
      };
      let index = usize::try_from(picked).unwrap_or(usize::MAX);
      if index >= collections.len() {
         if open_naming(gif).is_none() {
            screen::toast("Couldn't open the new collection box");
         }
         return;
      }
      let name = collections[index].name.clone();
      if !add_to(&mut collections, index, gif) {
         screen::toast(&format!("Already in {name}"));
         return;
      }
      if save(&collections) {
         screen::toast(&format!("Added to {name}"));
         redraw();
      }
   }

   async fn touched(tag: u32, event: Touch, place: Spot) {
      match (tag, event) {
         (PICKER_BUTTON, Touch::Pressed) => {
            if open_collections().is_none() {
               screen::toast("Couldn't open your GIF collections");
            }
         },
         (PAGE_ROOT, Touch::Closed) => {
            STATE.with_borrow_mut(|state| {
               state.page = None;
               state.acts.clear();
            });
         },
         (NEW_ROOT, Touch::Closed) => STATE.with_borrow_mut(|state| state.naming = None),
         (NEW_INPUT, Touch::Typed(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some((_, _, name)) = state.naming.as_mut() {
                  *name = value;
               }
            });
         },
         (NEW_INPUT, Touch::Entered(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some((_, _, name)) = state.naming.as_mut() {
                  *name = value;
               }
            });
            create_from_naming();
         },
         (NEW_SAVE, Touch::Pressed) => create_from_naming(),
         (IMPORT, Touch::Pressed) => import_favorites().await,
         (tag, Touch::Pressed) => {
            if let Some(act) = STATE.with_borrow(|state| state.acts.get(&tag).copied()) {
               run_act(act, &place).await;
            }
         },
         _ => {},
      }
   }
}
