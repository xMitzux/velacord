use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::favorite_gifs,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   log::{
      Level,
      write,
   },
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Align,
      Badge,
      Button,
      ButtonStyle,
      Card,
      Choice,
      Component,
      Dialog,
      DialogSize,
      GifAction,
      Image,
      Input,
      InputStyle,
      Mounted,
      Node,
      PickedGif,
      Scroll,
      Space,
      Stack,
      Text,
      TextStyle,
      add_gif_action,
      choose,
      copy,
      mount,
      open_dialog,
      open_page,
      toast,
   },
};
use velacord_sdk::Slot;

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
   #[json(default)]
   src:    String,
   #[json(default)]
   width:  u32,
   #[json(default)]
   height: u32,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Collection {
   name: String,
   #[json(default)]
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
   _mounted: Mounted,
   root:     Node,
   body:     Node,
}

#[derive(Default)]
struct State {
   button:   Option<(Node, Mounted)>,
   action:   Option<GifAction>,
   page:     Option<Page>,
   acts:     HashMap<u32, Act>,
   naming:   Option<(Mounted, Gif, String)>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load() -> Vec<Collection> {
   storage::get(KEY).and_then(|text| Vec::<Collection>::parse(&text)).unwrap_or_default()
}

fn save(collections: &[Collection]) -> bool {
   match storage::set(KEY, &collections.to_vec().to_json()) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("saving collections: {err:?}"));
         toast("Couldn't save your GIF collections");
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

fn node(tag: u32, component: &Component) -> Option<Node> {
   Node::create(tag, component)
      .inspect_err(|err| write(Level::Warn, &format!("building the collections page: {}", err.name())))
      .ok()
}

fn stack(gap: Space, align: Align, wrap: bool) -> Stack {
   Stack { gap, align, wrap }
}

fn text(value: &str, style: TextStyle) -> Option<Node> {
   node(
      0,
      &Component::Text(Text {
         value: value.to_owned(),
         style,
         color: None,
      }),
   )
}

fn button(tag: u32, label: &str, icon: Option<&str>, style: ButtonStyle) -> Option<Node> {
   node(
      tag,
      &Component::Button(Button {
         label:    label.to_owned(),
         icon:     icon.map(|name| Icon::Mana(name.to_owned())),
         style,
         active:   false,
         disabled: false,
      }),
   )
}

const VIOLET: u32 = 0x7C_5CF6;

fn card(title: &str, accent: Option<u32>) -> Option<Node> {
   Node::create_card(0, &Card {
      title: Some(title.to_owned()),
      accent,
   })
   .ok()
   .or_else(|| {
      let fallback = node(0, &Component::Column(stack(Space::Sm, Align::Stretch, false)))?;
      fallback.insert(&text(title, TextStyle::Heading)?, None);
      Some(fallback)
   })
}

fn badge(value: &str, color: u32) -> Option<Node> {
   Node::create_badge(0, &Badge {
      text:  value.to_owned(),
      color: Some(color),
   })
   .ok()
   .or_else(|| text(value, TextStyle::Label))
}

fn fit(gif: &Gif, width: u32, height: u32) -> (u32, u32) {
   if gif.width == 0 || gif.height == 0 {
      return (width, height);
   }
   let scale = (f64::from(width) / f64::from(gif.width)).min(f64::from(height) / f64::from(gif.height));
   #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "fits the box")]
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
   let column = node(0, &Component::Column(stack(Space::Md, Align::Stretch, false)))?;
   if collections.is_empty() {
      let empty = card("No collections yet", None)?;
      empty.insert(
         &text(
            "Right-click a GIF in the GIF picker and pick Add to a collection",
            TextStyle::Muted,
         )?,
         None,
      );
      column.insert(&empty, None);
   }
   for (index, collection) in collections.iter().enumerate() {
      let holder = card(&collection.name, Some(VIOLET))?;
      let header = node(0, &Component::Row(stack(Space::Sm, Align::Center, false)))?;
      let count = if collection.gifs.len() == 1 {
         "1 GIF".to_owned()
      } else {
         format!("{} GIFs", collection.gifs.len())
      };
      if let Some(count) = badge(&count, VIOLET) {
         header.insert(&count, None);
      }
      header.insert(
         &button(tag(Act::Delete(index)), "Delete this collection", Some("Trash"), ButtonStyle::Icon)?,
         None,
      );
      holder.insert(&header, None);
      column.insert(&holder, None);
      if collection.gifs.is_empty() {
         holder.insert(&text("This collection is empty", TextStyle::Muted)?, None);
         continue;
      }
      let grid = node(
         0,
         &Component::Scroll(Scroll {
            max_height: None,
            columns:    3,
         }),
      )?;
      for (position, gif) in collection.gifs.iter().enumerate() {
         let cell = node(0, &Component::Column(stack(Space::Xs, Align::Center, false)))?;
         let (width, height) = fit(gif, 160, 120);
         let shown = if gif.src.is_empty() { &gif.url } else { &gif.src };
         cell.insert(
            &node(
               0,
               &Component::Image(Image {
                  url: shown.clone(),
                  width,
                  height,
               }),
            )?,
            None,
         );
         let tools = node(0, &Component::Row(stack(Space::Xs, Align::Center, false)))?;
         tools.insert(
            &button(tag(Act::Send(index, position)), "Send this GIF", Some("SendMessage"), ButtonStyle::Icon)?,
            None,
         );
         tools.insert(
            &button(tag(Act::CopyLink(index, position)), "Copy link", Some("Link"), ButtonStyle::Icon)?,
            None,
         );
         tools.insert(
            &button(
               tag(Act::Remove(index, position)),
               "Remove from collection",
               Some("Trash"),
               ButtonStyle::Icon,
            )?,
            None,
         );
         cell.insert(&tools, None);
         grid.insert(&cell, None);
      }
      holder.insert(&grid, None);
   }
   Some((column, acts))
}

fn open_collections() -> Option<()> {
   let root = node(PAGE_ROOT, &Component::Column(stack(Space::Md, Align::Stretch, false)))?;
   root.insert(
      &button(IMPORT, "Copy my favorite GIFs into a collection", Some("Gif"), ButtonStyle::Secondary)?,
      None,
   );
   let (list, acts) = body(&load())?;
   root.insert(&list, None);
   let mounted = open_page("GIF collections", &root).ok()?;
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
      page.root.remove(&page.body);
      page.root.insert(&list, None);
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
   let root = node(NEW_ROOT, &Component::Column(stack(Space::Md, Align::Stretch, false)))?;
   root.insert(
      &node(
         NEW_INPUT,
         &Component::Input(Input {
            initial:     String::new(),
            placeholder: "Name, like Reactions".to_owned(),
            style:       InputStyle::Plain,
            multiline:   false,
         }),
      )?,
      None,
   );
   let footer = button(NEW_SAVE, "Create and add", None, ButtonStyle::Primary)?;
   let mounted = open_dialog(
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
      state.naming.as_ref().map(|(_, gif, name)| (gif.clone(), name.trim().to_owned()))
   }) else {
      return;
   };
   if name.is_empty() {
      toast("Give the collection a name");
      return;
   }
   let name = name.chars().take(NAME_CHARS).collect::<String>();
   let mut collections = load();
   if collections.iter().any(|collection| collection.name.eq_ignore_ascii_case(&name)) {
      toast("You already have a collection with that name");
      return;
   }
   collections.push(Collection {
      name: name.clone(),
      gifs: vec![gif],
   });
   if save(&collections) {
      STATE.with_borrow_mut(|state| state.naming = None);
      toast(&format!("Added to {name}"));
      redraw();
   }
}

async fn send_gif(channel: u64, url: &str) {
   let result = send(Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{channel}/messages"),
      body:   Some(format!("{{\"content\":{}}}", quoted(url))),
   })
   .await;
   match result {
      Ok(response) if (200..300).contains(&response.status) => toast("GIF sent"),
      Ok(response) => {
         write(Level::Warn, &format!("sending a GIF: status {}", response.status));
         toast("Discord didn't send the GIF. You may not be allowed to post here");
      },
      Err(err) => {
         write(Level::Warn, &format!("sending a GIF: {}", err.name()));
         toast("Couldn't send the GIF. Try again in a moment");
      },
   }
}

async fn import_favorites() {
   let favorites = match favorite_gifs().await {
      Ok(list) => list,
      Err(err) => {
         write(Level::Warn, &format!("reading favorite GIFs: {err:?}"));
         toast("Couldn't read your favorite GIFs");
         return;
      },
   };
   if favorites.is_empty() {
      toast("You have no favorite GIFs yet");
      return;
   }
   let mut collections = load();
   let index = match collections.iter().position(|collection| collection.name == "Favorites") {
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
      toast(&format!("Copied {added} GIFs into Favorites"));
      redraw();
   }
}

async fn run_act(act: Act, place: &Place) {
   let mut collections = load();
   match act {
      Act::Send(index, position) => {
         let Some(gif) = collections.get(index).and_then(|collection| collection.gifs.get(position)) else {
            return;
         };
         let Some(channel) = place.channel else {
            toast("Open a channel first");
            return;
         };
         send_gif(channel, &gif.url).await;
      },
      Act::CopyLink(index, position) => {
         if let Some(gif) = collections.get(index).and_then(|collection| collection.gifs.get(position)) {
            copy(&gif.url);
            toast("Copied the GIF link");
         }
      },
      Act::Remove(index, position) => {
         let Some(collection) = collections.get_mut(index) else {
            return;
         };
         if position < collection.gifs.len() {
            collection.gifs.remove(position);
            if save(&collections) {
               toast("Removed from the collection");
               redraw();
            }
         }
      },
      Act::Delete(index) => {
         let Some(name) = collections.get(index).map(|collection| collection.name.clone()) else {
            return;
         };
         let picked = choose(
            Some(format!("Delete {name}?")),
            Some("The GIFs stay on the internet, only this collection goes away".to_owned()),
            vec![
               Choice {
                  label:  "Delete".to_owned(),
                  icon:   None,
                  danger: true,
               },
               Choice {
                  label:  "Cancel".to_owned(),
                  icon:   None,
                  danger: false,
               },
            ],
         )
         .await;
         if picked != Some(0) {
            return;
         }
         collections.remove(index);
         if save(&collections) {
            toast(&format!("Deleted {name}"));
            redraw();
         }
      },
   }
}

struct GifCollections;

#[velacord_sdk::plugin(
   grants: [discord_write, http],
   description: "Lets you sort GIFs into your own named collections and send them from the GIF picker",
   warning: "Opening your collections can load the GIFs straight from the site they are on, like Tenor or Giphy. Saves your collections with the GIF links on this PC",
   version: "1.1.3",
   author: "Velacord",
   enabled: false,
   platform: "desktop",
)]
impl Plugin for GifCollections {
   async fn init() -> Result<(), String> {
      let action = add_gif_action(GIF_ACTION, &Choice {
         label:  "Add to a collection".to_owned(),
         icon:   Some(Icon::Svg(FOLDER.to_owned())),
         danger: false,
      })
      .map_err(|err| format!("no GIF menu: {}", err.name()))?;
      let picker = Node::create(
         PICKER_BUTTON,
         &Component::Button(Button {
            label:    "Open GIF collections".to_owned(),
            icon:     Some(Icon::Svg(FOLDER.to_owned())),
            style:    ButtonStyle::Icon,
            active:   false,
            disabled: false,
         }),
      )?;
      let mounted = mount(Slot::GifPicker.name(), &picker)
         .inspect_err(|err| write(Level::Info, &format!("no GIF picker button: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.action = Some(action);
         state.button = mounted.map(|mounted| (picker, mounted));
      });
      Ok(())
   }

   async fn gif_action(_tag: u32, picked: PickedGif) {
      let gif = Gif {
         url:    picked.url,
         src:    picked.src.unwrap_or_default(),
         width:  picked.width,
         height: picked.height,
      };
      let mut collections = load();
      let mut options = collections
         .iter()
         .map(|collection| Choice {
            label:  collection.name.clone(),
            icon:   None,
            danger: false,
         })
         .collect::<Vec<_>>();
      options.push(Choice {
         label:  "New collection".to_owned(),
         icon:   None,
         danger: false,
      });
      let Some(picked) = choose(Some("Add to which collection?".to_owned()), None, options).await else {
         return;
      };
      let index = usize::try_from(picked).unwrap_or(usize::MAX);
      if index >= collections.len() {
         if open_naming(gif).is_none() {
            toast("Couldn't open the new collection box");
         }
         return;
      }
      let name = collections[index].name.clone();
      if !add_to(&mut collections, index, gif) {
         toast(&format!("Already in {name}"));
         return;
      }
      if save(&collections) {
         toast(&format!("Added to {name}"));
         redraw();
      }
   }

   async fn ui_event(tag: u32, event: Event, place: Place) {
      match (tag, event) {
         (PICKER_BUTTON, Event::Press) => {
            if open_collections().is_none() {
               toast("Couldn't open your GIF collections");
            }
         },
         (PAGE_ROOT, Event::Dismissed) => {
            STATE.with_borrow_mut(|state| {
               state.page = None;
               state.acts.clear();
            });
         },
         (NEW_ROOT, Event::Dismissed) => STATE.with_borrow_mut(|state| state.naming = None),
         (NEW_INPUT, Event::Input(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some((_, _, name)) = state.naming.as_mut() {
                  *name = value;
               }
            });
         },
         (NEW_INPUT, Event::Submit(value)) => {
            STATE.with_borrow_mut(|state| {
               if let Some((_, _, name)) = state.naming.as_mut() {
                  *name = value;
               }
            });
            create_from_naming();
         },
         (NEW_SAVE, Event::Press) => create_from_naming(),
         (IMPORT, Event::Press) => import_favorites().await,
         (tag, Event::Press) => {
            if let Some(act) = STATE.with_borrow(|state| state.acts.get(&tag).copied()) {
               run_act(act, &place).await;
            }
         },
         _ => {},
      }
   }
}
