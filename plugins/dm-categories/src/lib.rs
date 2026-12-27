mod color;
mod kit;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use color::Hsl;
use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   host::{
      current_user,
      defer,
      sleep,
   },
   json::Value,
   lists::{
      DmHeading,
      DmLayout,
      DmList,
      HeadingAction,
      dm_list_for,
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
      Action,
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Slider,
      Space,
      TextStyle,
      UiError,
      add_menu_action,
      choose,
      open_dialog,
      toast,
   },
};

const PLUGIN: &str = "dm-categories";
const ADD: u32 = 1;
const REMOVE: u32 = 2;
const UP: u32 = 3;
const DOWN: u32 = 4;
const MOVE: u32 = 5;
const GROUP: u32 = 10;
const FIELD: u32 = 20;
const SAVE: u32 = 21;
const CANCEL: u32 = 22;
const DIALOG_ROOT: u32 = 23;
const HUE: u32 = 24;
const SATURATION: u32 = 25;
const LIGHTNESS: u32 = 26;
const HEX: u32 = 27;
const RESET: u32 = 28;
const COLOR_ROOT: u32 = 29;
const WAIT_FOR_ACCOUNT: u32 = 30;
const LIST_ROOT: u32 = 31;
const NEW_CATEGORY: u32 = 32;
const FIRST_ROW: u32 = 100;
const LIST_HEIGHT: u32 = 360;
const START_COLOR: u32 = 0x58_65F2;
const ACCOUNT_RETRY_MS: u32 = 2000;
const MOST_CATEGORIES: usize = 30;
const MOST_DMS: usize = 2000;
const LONGEST_NAME: usize = 40;

#[derive(Clone)]
struct Category {
   id:        u64,
   name:      String,
   color:     Option<u32>,
   collapsed: bool,
   channels:  Vec<u64>,
}

#[derive(Clone, Copy)]
enum Naming {
   Create(u64),
   Rename(u64),
}

struct Editing {
   naming:   Naming,
   draft:    String,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

struct Field {
   place: Node,
   input: Node,
}

struct Coloring {
   id:        u64,
   name:      String,
   color:     Option<u32>,
   sliders:   Hsl,
   preview:   Node,
   handles:   Vec<(u32, Node)>,
   hex:       Field,
   hex_shown: Option<u32>,
   _nodes:    Vec<Node>,
   _mounted:  Mounted,
}

struct Sorting {
   channel:  u64,
   ids:      Vec<u64>,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

enum Window {
   Naming(Editing),
   Coloring(Coloring),
   Sorting(Sorting),
}

#[derive(Default)]
struct State {
   user:       Option<u64>,
   next:       u64,
   categories: Vec<Category>,
   list:       Option<DmList>,
   menus:      Vec<Action>,
   offered:    HashMap<(u32, u64), Vec<Option<u64>>>,
   window:     Option<Window>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         _ => " ".to_owned(),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn key(user: u64) -> String {
   format!("categories:{user}")
}

fn clean_name(text: &str) -> String {
   let name = text
      .chars()
      .filter(|letter| !letter.is_control())
      .collect::<String>();
   name.trim().chars().take(LONGEST_NAME).collect()
}

fn load(user: u64) -> (u64, Vec<Category>) {
   let Some(saved) = storage::get(&key(user)).and_then(|text| Value::parse(&text)) else {
      return (1, Vec::new());
   };
   let categories = saved
      .get("categories")
      .map(|list| list.items())
      .unwrap_or_default()
      .into_iter()
      .filter_map(|item| {
         Some(Category {
            id:        item.get("id")?.unsigned()?,
            name:      clean_name(&item.get("name")?.text()?),
            color:     item
               .get("color")
               .and_then(|color| color.unsigned())
               .and_then(|color| u32::try_from(color).ok()),
            collapsed: item
               .get("collapsed")
               .and_then(|flag| flag.boolean())
               .unwrap_or(false),
            channels:  item
               .get("channels")
               .map(|channels| channels.items())
               .unwrap_or_default()
               .into_iter()
               .filter_map(|channel| channel.text()?.parse().ok())
               .collect(),
         })
      })
      .take(MOST_CATEGORIES)
      .collect::<Vec<_>>();
   let highest = categories
      .iter()
      .map(|category| category.id)
      .max()
      .unwrap_or(0);
   let next = saved
      .get("next")
      .and_then(|next| next.unsigned())
      .unwrap_or(1)
      .max(highest + 1);
   (next, categories)
}

fn body(next: u64, categories: &[Category]) -> String {
   let items = categories
      .iter()
      .map(|category| {
         let channels = category
            .channels
            .iter()
            .map(|channel| format!("\"{channel}\""))
            .collect::<Vec<_>>()
            .join(",");
         let color = category
            .color
            .map_or_else(|| "null".to_owned(), |color| color.to_string());
         format!(
            "{{\"id\":{},\"name\":{},\"color\":{color},\"collapsed\":{},\"channels\":\
             [{channels}]}}",
            category.id,
            quoted(&category.name),
            category.collapsed
         )
      })
      .collect::<Vec<_>>()
      .join(",");
   format!("{{\"next\":{next},\"categories\":[{items}]}}")
}

fn layout(categories: &[Category]) -> DmLayout {
   let mut order = Vec::new();
   let mut headings = Vec::with_capacity(categories.len());
   for category in categories {
      headings.push(DmHeading {
         id:        category.id,
         at:        u32::try_from(order.len()).unwrap_or(u32::MAX),
         title:     category.name.clone(),
         color:     category.color,
         collapsed: category.collapsed,
      });
      order.extend(category.channels.iter().copied());
   }
   DmLayout {
      hidden: Vec::new(),
      order,
      headings,
   }
}

fn apply() {
   STATE.with_borrow(|state| {
      let Some(list) = state.list.as_ref() else {
         return;
      };
      if state.categories.is_empty() {
         list.clear();
      } else if let Err(err) = list.set(&layout(&state.categories)) {
         write(
            Level::Warn,
            &format!("{PLUGIN}: showing the categories: {}", err.name()),
         );
      }
   });
}

fn save_and_apply() -> bool {
   let saved = STATE.with_borrow(|state| {
      let Some(user) = state.user else {
         return false;
      };
      match storage::set(&key(user), &body(state.next, &state.categories)) {
         Ok(()) => true,
         Err(err) => {
            write(Level::Warn, &format!("{PLUGIN}: saving: {err:?}"));
            false
         },
      }
   });
   apply();
   if !saved {
      toast("Couldn't save your categories");
   }
   saved
}

fn switch_account() -> bool {
   let user = current_user();
   let (next, categories) = user.map_or_else(|| (1, Vec::new()), load);
   STATE.with_borrow_mut(|state| {
      state.user = user;
      state.next = next;
      state.categories = categories;
      state.offered.clear();
      state.window = None;
   });
   apply();
   user.is_some()
}

fn home(state: &State, channel: u64) -> Option<(usize, usize)> {
   state
      .categories
      .iter()
      .enumerate()
      .find_map(|(at, category)| {
         category
            .channels
            .iter()
            .position(|id| *id == channel)
            .map(|spot| (at, spot))
      })
}

fn total(state: &State) -> usize {
   state
      .categories
      .iter()
      .map(|category| category.channels.len())
      .sum()
}

fn choice(label: &str, icon: Option<&str>) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   icon.map(|name| Icon::Mana(name.to_owned())),
      danger: false,
   }
}

fn row(tag: u32, label: &str, icon: &str) -> MenuAction {
   let children = match tag {
      ADD | MOVE => vec![choice(&format!("{label}\u{2026}"), None)],
      _ => Vec::new(),
   };
   MenuAction {
      row: choice(label, Some(icon)),
      priority: 0,
      conditional: true,
      children,
   }
}

fn add_menus() -> Vec<Action> {
   let rows = [
      (ADD, "Add to category", "FolderPlus"),
      (MOVE, "Move to category", "Folder"),
      (REMOVE, "Remove from category", "CircleMinus"),
      (UP, "Move up", "ArrowSmallUp"),
      (DOWN, "Move down", "ArrowSmallDown"),
   ];
   let mut menus = Vec::new();
   for (target, offset) in [(MenuTarget::User, 0), (MenuTarget::Channel, GROUP)] {
      for (tag, label, icon) in rows {
         match add_menu_action(tag + offset, target, &row(tag, label, icon)) {
            Ok(action) => menus.push(action),
            Err(err) => {
               write(
                  Level::Info,
                  &format!("{PLUGIN}: no menu row: {}", err.name()),
               )
            },
         }
      }
   }
   menus
}

fn fits(target: MenuTarget, id: u64, channel: u64) -> bool {
   match target {
      MenuTarget::Channel => channel == id,
      MenuTarget::User => current_user() != Some(id),
      MenuTarget::Guild => false,
   }
}

fn picked_for(target: MenuTarget, id: u64) -> Option<u64> {
   STATE
      .with_borrow(|state| state.list.as_ref().and_then(DmList::menu_channel))
      .filter(|&channel| fits(target, id, channel))
}

fn visible(tag: u32, target: MenuTarget, id: u64) -> bool {
   let Some(channel) = picked_for(target, id) else {
      return false;
   };
   STATE.with_borrow(|state| {
      let found = home(state, channel);
      match tag % GROUP {
         ADD => found.is_none(),
         MOVE | REMOVE => found.is_some(),
         UP => found.is_some_and(|(_, spot)| spot > 0),
         DOWN => found.is_some_and(|(at, spot)| spot + 1 < state.categories[at].channels.len()),
         _ => false,
      }
   })
}

fn category_rows(tag: u32, target: MenuTarget, id: u64) -> Vec<Choice> {
   if !matches!(tag % GROUP, ADD | MOVE) {
      return Vec::new();
   }
   let Some(channel) = picked_for(target, id) else {
      return Vec::new();
   };
   STATE.with_borrow_mut(|state| {
      let current = home(state, channel).map(|(at, _)| state.categories[at].id);
      let mut offered = Vec::with_capacity(state.categories.len() + 1);
      let mut rows = Vec::with_capacity(state.categories.len() + 1);
      for category in &state.categories {
         let mark = (Some(category.id) == current).then_some("CheckmarkLarge");
         let label = format!("{} ({})", category.name, category.channels.len());
         rows.push(choice(&label, mark));
         offered.push(Some(category.id));
      }
      rows.push(choice("New category", Some("FolderPlus")));
      offered.push(None);
      state.offered.retain(|key, _| key.1 == id);
      state.offered.insert((tag, id), offered);
      rows
   })
}

fn pick_row(tag: u32, id: u64, channel: u64, child: Option<u32>) {
   let Some(row) = child.and_then(|child| child.checked_sub(1)) else {
      add_to_category(channel);
      return;
   };
   let offered = STATE.with_borrow(|state| {
      state
         .offered
         .get(&(tag, id))
         .and_then(|offered| offered.get(usize::try_from(row).ok()?).copied())
   });
   match offered {
      Some(Some(category)) => {
         let already = STATE.with_borrow(|state| {
            home(state, channel).is_some_and(|(at, _)| state.categories[at].id == category)
         });
         match name_of(category) {
            Some(name) if already => toast(&format!("Already in {name}")),
            _ => put(channel, category),
         }
      },
      Some(None) => ask_name(Naming::Create(channel), ""),
      None => add_to_category(channel),
   }
}

fn report(result: Result<(), UiError>) {
   if let Err(err) = result {
      write(
         Level::Info,
         &format!("{PLUGIN}: updating the dialog: {}", err.name()),
      );
   }
}

fn close_window() {
   let window = STATE.with_borrow_mut(|state| state.window.take());
   drop(window);
}

fn show(title: String, root: &Node, footer: &Node) -> Option<Mounted> {
   let dialog = Dialog {
      title,
      subtitle: None,
      size: DialogSize::Small,
   };
   match open_dialog(&dialog, root, Some(footer)) {
      Ok(mounted) => Some(mounted),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: dialog: {}", err.name()));
         toast("The dialog could not be opened");
         None
      },
   }
}

fn footer(confirm: Option<&str>) -> Option<Node> {
   let footer = kit::row(0, Space::Sm)?;
   kit::add(
      &footer,
      kit::button(CANCEL, "Cancel", ButtonStyle::Secondary),
   );
   if let Some(confirm) = confirm {
      kit::add(&footer, kit::button(SAVE, confirm, ButtonStyle::Primary));
   }
   Some(footer)
}

fn rgb(color: u32) -> u32 {
   color & 0x00FF_FFFF
}

fn dm_count(count: usize) -> String {
   match count {
      0 => "Empty".to_owned(),
      1 => "1 DM".to_owned(),
      count => format!("{count} DMs"),
   }
}

struct Entry {
   id:      u64,
   name:    String,
   color:   Option<u32>,
   count:   usize,
   current: bool,
}

fn entry_row(tag: u32, entry: &Entry) -> Option<Node> {
   let row = kit::row(0, Space::Sm)?;
   let dot_style = if entry.color.is_some() {
      TextStyle::Body
   } else {
      TextStyle::Muted
   };
   kit::add(
      &row,
      kit::text("\u{25cf}", dot_style, entry.color.map(rgb)),
   );
   kit::add(&row, kit::ghost(tag, &entry.name, None, entry.current));
   let count = if entry.current {
      format!("Current, {}", dm_count(entry.count))
   } else {
      dm_count(entry.count)
   };
   kit::add(&row, kit::text(&count, TextStyle::Muted, None));
   Some(row)
}

fn add_to_category(channel: u64) {
   close_window();
   let entries = STATE.with_borrow(|state| {
      let current = home(state, channel).map(|(at, _)| state.categories[at].id);
      state
         .categories
         .iter()
         .map(|category| {
            Entry {
               id:      category.id,
               name:    category.name.clone(),
               color:   category.color,
               count:   category.channels.len(),
               current: Some(category.id) == current,
            }
         })
         .collect::<Vec<_>>()
   });
   if entries.is_empty() {
      ask_name(Naming::Create(channel), "");
      return;
   }
   let title = if entries.iter().any(|entry| entry.current) {
      "Move to category"
   } else {
      "Add to category"
   };
   let built = (|| {
      let root = kit::column(LIST_ROOT, Space::Sm)?;
      let scroll = kit::scroll(LIST_HEIGHT)?;
      let list = kit::column(0, Space::Xs)?;
      for (tag, entry) in (FIRST_ROW..).zip(&entries) {
         kit::add(&list, entry_row(tag, entry));
      }
      scroll.insert(&list, None);
      root.insert(&scroll, None);
      kit::add(
         &root,
         kit::ghost(
            NEW_CATEGORY,
            "New category",
            Some(Icon::Mana("FolderPlus".to_owned())),
            false,
         ),
      );
      let footer = footer(None)?;
      Some((root, scroll, list, footer))
   })();
   let Some((root, scroll, list, footer)) = built else {
      toast("The dialog could not be opened");
      return;
   };
   let Some(mounted) = show(title.to_owned(), &root, &footer) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      state.window = Some(Window::Sorting(Sorting {
         channel,
         ids: entries.iter().map(|entry| entry.id).collect(),
         _nodes: vec![root, scroll, list, footer],
         _mounted: mounted,
      }));
   });
}

fn sorting_event(tag: u32, event: Event) {
   let Some((channel, ids)) = STATE.with_borrow(|state| {
      match state.window.as_ref() {
         Some(Window::Sorting(sorting)) => Some((sorting.channel, sorting.ids.clone())),
         _ => None,
      }
   }) else {
      return;
   };
   if !matches!(event, Event::Press) {
      return;
   }
   match tag {
      CANCEL => close_window(),
      NEW_CATEGORY => {
         close_window();
         ask_name(Naming::Create(channel), "");
      },
      tag => {
         let picked = tag
            .checked_sub(FIRST_ROW)
            .and_then(|at| usize::try_from(at).ok())
            .and_then(|at| ids.get(at).copied());
         if let Some(category) = picked {
            close_window();
            put(channel, category);
         }
      },
   }
}

fn put(channel: u64, category: u64) {
   let outcome = STATE.with_borrow_mut(|state| {
      let moving = home(state, channel).is_some();
      if !moving && total(state) >= MOST_DMS {
         return Err("You have reached 2000 DMs in categories. Remove some first");
      }
      for each in &mut state.categories {
         each.channels.retain(|id| *id != channel);
      }
      let Some(target) = state.categories.iter_mut().find(|each| each.id == category) else {
         return Err("That category is gone");
      };
      target.channels.push(channel);
      Ok(format!("Moved to {}", target.name))
   });
   match outcome {
      Ok(done) => {
         if save_and_apply() {
            toast(&done);
         }
      },
      Err(why) => toast(why),
   }
}

fn create(channel: u64, name: String) {
   let outcome = STATE.with_borrow_mut(|state| {
      if state.categories.len() >= MOST_CATEGORIES {
         return Err("You have reached 30 categories. Delete one first");
      }
      if home(state, channel).is_none() && total(state) >= MOST_DMS {
         return Err("You have reached 2000 DMs in categories. Remove some first");
      }
      for each in &mut state.categories {
         each.channels.retain(|id| *id != channel);
      }
      let id = state.next;
      state.next += 1;
      state.categories.push(Category {
         id,
         name: name.clone(),
         color: None,
         collapsed: false,
         channels: vec![channel],
      });
      Ok(())
   });
   match outcome {
      Ok(()) => {
         if save_and_apply() {
            toast(&format!("Created {name}"));
         }
      },
      Err(why) => toast(why),
   }
}

fn remove(channel: u64) {
   let removed = STATE.with_borrow_mut(|state| {
      let (at, spot) = home(state, channel)?;
      state.categories[at].channels.remove(spot);
      Some(state.categories[at].name.clone())
   });
   if let Some(name) = removed
      && save_and_apply()
   {
      toast(&format!("Removed from {name}"));
   }
}

fn shift_dm(channel: u64, up: bool) {
   let moved = STATE.with_borrow_mut(|state| {
      let (at, spot) = home(state, channel)?;
      let channels = &mut state.categories[at].channels;
      let other = if up { spot.checked_sub(1)? } else { spot + 1 };
      if other >= channels.len() {
         return None;
      }
      channels.swap(spot, other);
      Some(())
   });
   if moved.is_some() {
      save_and_apply();
   }
}

fn shift_category(id: u64, up: bool) {
   let moved = STATE.with_borrow_mut(|state| {
      let at = state
         .categories
         .iter()
         .position(|category| category.id == id)?;
      let other = if up { at.checked_sub(1)? } else { at + 1 };
      if other >= state.categories.len() {
         return None;
      }
      state.categories.swap(at, other);
      Some(())
   });
   match moved {
      Some(()) => {
         save_and_apply();
      },
      None if up => toast("This category is already at the top"),
      None => toast("This category is already at the bottom"),
   }
}

fn name_of(id: u64) -> Option<String> {
   STATE.with_borrow(|state| {
      state
         .categories
         .iter()
         .find(|category| category.id == id)
         .map(|category| category.name.clone())
   })
}

impl Field {
   fn new(input: Node) -> Option<Self> {
      let place = kit::column(0, Space::None)?;
      place.insert(&input, None);
      Some(Self { place, input })
   }

   fn replace(&mut self, fresh: Option<Node>) {
      let Some(fresh) = fresh else {
         return;
      };
      self.place.remove(&self.input);
      self.place.insert(&fresh, None);
      self.input = fresh;
   }
}

fn hex_input(color: Option<u32>) -> Option<Node> {
   let shown = color.map(color::hex).unwrap_or_default();
   kit::field(HEX, &shown, &color::hex(START_COLOR), false)
}

fn slider(value: f32, most: f32) -> Slider {
   Slider {
      min:   0.0,
      max:   most,
      step:  1.0,
      value: value.round().clamp(0.0, most),
      marks: Vec::new(),
   }
}

fn slider_for(sliders: Hsl, tag: u32) -> Slider {
   match tag {
      HUE => slider(sliders.hue, 360.0),
      SATURATION => slider(sliders.saturation, 100.0),
      _ => slider(sliders.lightness, 100.0),
   }
}

fn preview(name: &str, color: Option<u32>) -> Component {
   kit::line(name, TextStyle::Heading, color)
}

impl Coloring {
   fn show_preview(&self) {
      report(self.preview.update(&preview(&self.name, self.color)));
   }

   fn show_sliders(&self) {
      for (tag, node) in &self.handles {
         report(node.update_slider(&slider_for(self.sliders, *tag)));
      }
   }

   fn show_hex(&mut self) {
      if self.hex_shown == self.color {
         return;
      }
      self.hex.replace(hex_input(self.color));
      self.hex_shown = self.color;
   }
}

fn pick_color(id: u64) {
   close_window();
   let Some((name, saved)) = STATE.with_borrow(|state| {
      state
         .categories
         .iter()
         .find(|category| category.id == id)
         .map(|category| (category.name.clone(), category.color.map(rgb)))
   }) else {
      return;
   };
   let sliders = color::to_hsl(saved.unwrap_or(START_COLOR));
   let built = (|| {
      let root = kit::column(COLOR_ROOT, Space::Md)?;
      let preview = Node::create(0, &preview(&name, saved)).ok()?;
      kit::labelled(&root, "Preview", &preview);
      let mut handles = Vec::new();
      for (tag, label) in [
         (HUE, "Color"),
         (SATURATION, "Strength"),
         (LIGHTNESS, "Brightness"),
      ] {
         let handle = Node::create_slider(tag, &slider_for(sliders, tag)).ok()?;
         kit::labelled(&root, label, &handle);
         handles.push((tag, handle));
      }
      let hex = Field::new(hex_input(saved)?)?;
      kit::labelled(&root, "Color code, like #5865f2", &hex.place);
      let reset = kit::row(0, Space::Sm)?;
      kit::add(
         &reset,
         kit::button(RESET, "Default", ButtonStyle::Secondary),
      );
      root.insert(&reset, None);
      let footer = footer(Some("Save"))?;
      Some((root, preview, handles, hex, reset, footer))
   })();
   let Some((root, preview, handles, hex, reset, footer)) = built else {
      toast("The dialog could not be opened");
      return;
   };
   let Some(mounted) = show(format!("Color for {name}"), &root, &footer) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      state.window = Some(Window::Coloring(Coloring {
         id,
         name,
         color: saved,
         sliders,
         preview,
         handles,
         hex,
         hex_shown: saved,
         _nodes: vec![root, reset, footer],
         _mounted: mounted,
      }));
   });
}

fn with_coloring(change: impl FnOnce(&mut Coloring)) {
   STATE.with_borrow_mut(|state| {
      if let Some(Window::Coloring(coloring)) = state.window.as_mut() {
         change(coloring);
      }
   });
}

fn slide(tag: u32, text: &str) {
   let Ok(value) = text.parse::<f32>() else {
      return;
   };
   if !value.is_finite() {
      return;
   }
   with_coloring(|coloring| {
      match tag {
         HUE => coloring.sliders.hue = value,
         SATURATION => coloring.sliders.saturation = value,
         _ => coloring.sliders.lightness = value,
      }
      coloring.color = Some(color::from_hsl(coloring.sliders));
      coloring.show_preview();
      coloring.show_hex();
   });
}

fn type_color(text: &str) {
   let Some(typed) = color::parse(text) else {
      return;
   };
   with_coloring(|coloring| {
      coloring.hex_shown = Some(typed);
      if coloring.color == Some(typed) {
         return;
      }
      coloring.color = Some(typed);
      coloring.sliders = color::to_hsl(typed);
      coloring.show_sliders();
      coloring.show_preview();
   });
}

fn reset_color() {
   with_coloring(|coloring| {
      coloring.color = None;
      coloring.show_preview();
      coloring.show_hex();
   });
}

fn save_color() {
   let chosen = STATE.with_borrow_mut(|state| {
      let Some(Window::Coloring(coloring)) = state.window.take() else {
         return None;
      };
      let color = coloring.color.map(|color| 0xFF00_0000 | color);
      let category = state
         .categories
         .iter_mut()
         .find(|category| category.id == coloring.id)?;
      category.color = color;
      Some(())
   });
   if chosen.is_some() {
      save_and_apply();
   }
}

fn coloring_event(tag: u32, event: Event) {
   match (tag, event) {
      (HUE | SATURATION | LIGHTNESS, Event::Input(value)) => slide(tag, &value),
      (HEX, Event::Input(text)) => type_color(&text),
      (HEX, Event::Submit(text)) => {
         type_color(&text);
         save_color();
      },
      (RESET, Event::Press) => reset_color(),
      (SAVE, Event::Press) => save_color(),
      (CANCEL, Event::Press) => close_window(),
      _ => {},
   }
}

async fn delete(id: u64) {
   let Some(name) = name_of(id) else {
      return;
   };
   let rows = vec![
      Choice {
         label:  "Delete category".to_owned(),
         icon:   None,
         danger: true,
      },
      Choice {
         label:  "Cancel".to_owned(),
         icon:   None,
         danger: false,
      },
   ];
   let picked = choose(
      Some(format!("Delete \u{201c}{name}\u{201d}?")),
      Some("The DMs in it stay in your list.".to_owned()),
      rows,
   )
   .await;
   if picked != Some(0) {
      return;
   }
   STATE.with_borrow_mut(|state| state.categories.retain(|category| category.id != id));
   if save_and_apply() {
      toast(&format!("Deleted {name}"));
   }
}

fn ask_name(naming: Naming, current: &str) {
   close_window();
   let (title, confirm) = match naming {
      Naming::Create(_) => ("New category", "Create"),
      Naming::Rename(_) => ("Rename category", "Save"),
   };
   let built = (|| {
      let root = kit::column(DIALOG_ROOT, Space::Md)?;
      let field = kit::field(FIELD, current, "Category name", false)?;
      root.insert(&field, None);
      let footer = footer(Some(confirm))?;
      Some((root, field, footer))
   })();
   let Some((root, field, footer)) = built else {
      toast("The dialog could not be opened");
      return;
   };
   let Some(mounted) = show(title.to_owned(), &root, &footer) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      state.window = Some(Window::Naming(Editing {
         naming,
         draft: current.to_owned(),
         _nodes: vec![root, field, footer],
         _mounted: mounted,
      }));
   });
}

fn finish_name(naming: Naming, draft: &str) {
   let name = clean_name(draft);
   if name.is_empty() {
      toast("Type a name first");
      return;
   }
   close_window();
   match naming {
      Naming::Create(channel) => create(channel, name),
      Naming::Rename(id) => {
         let found = STATE.with_borrow_mut(|state| {
            let category = state
               .categories
               .iter_mut()
               .find(|category| category.id == id)?;
            category.name = name;
            Some(())
         });
         if found.is_some() {
            save_and_apply();
         }
      },
   }
}

fn naming_event(tag: u32, event: Event) {
   let Some((naming, draft)) = STATE.with_borrow(|state| {
      match state.window.as_ref() {
         Some(Window::Naming(editing)) => Some((editing.naming, editing.draft.clone())),
         _ => None,
      }
   }) else {
      return;
   };
   match (tag, event) {
      (FIELD, Event::Input(text)) => {
         STATE.with_borrow_mut(|state| {
            if let Some(Window::Naming(editing)) = state.window.as_mut() {
               editing.draft = text;
            }
         });
      },
      (FIELD, Event::Submit(text)) => finish_name(naming, &text),
      (SAVE, Event::Press) => finish_name(naming, &draft),
      (CANCEL, Event::Press) => close_window(),
      _ => {},
   }
}

impl Window {
   const fn root(&self) -> u32 {
      match self {
         Self::Naming(_) => DIALOG_ROOT,
         Self::Coloring(_) => COLOR_ROOT,
         Self::Sorting(_) => LIST_ROOT,
      }
   }
}

struct DmCategories;

#[velacord_sdk::plugin(
   description: "Sorts your DMs into categories you can collapse. Right-click a DM to add it to a category, right-click a category to rename, color, move or delete it",
   version: "1.0.1",
   author: "Velacord",
   warning: "Saves your categories, with the IDs of the DMs in them, on this PC",
   platform: ["windows-x86_64"],
   enabled: false,
)]
impl Plugin for DmCategories {
   async fn init() -> Result<(), String> {
      let list = dm_list_for().map_err(|err| format!("DM list: {}", err.name()))?;
      let menus = add_menus();
      STATE.with_borrow_mut(|state| {
         state.list = Some(list);
         state.menus = menus;
      });
      if !switch_account() {
         defer(WAIT_FOR_ACCOUNT, 0);
      }
      Ok(())
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag != WAIT_FOR_ACCOUNT {
         return;
      }
      while !switch_account() {
         sleep(ACCOUNT_RETRY_MS).await;
      }
   }

   async fn account_switched(_user: u64) {
      switch_account();
   }

   fn menu_action_visible(tag: u32, target: MenuTarget, id: u64) -> bool {
      visible(tag, target, id)
   }

   fn menu_children(tag: u32, target: MenuTarget, id: u64) -> Vec<Choice> {
      category_rows(tag, target, id)
   }

   async fn menu_action(tag: u32, child: Option<u32>, target: MenuTarget, id: u64) {
      let Some(channel) = picked_for(target, id) else {
         write(Level::Info, &format!("{PLUGIN}: no DM known for this menu"));
         toast("Right-click the chat in your DM list first");
         return;
      };
      match tag % GROUP {
         ADD | MOVE => pick_row(tag, id, channel, child),
         REMOVE => remove(channel),
         UP => shift_dm(channel, true),
         DOWN => shift_dm(channel, false),
         _ => {},
      }
   }

   async fn heading_toggled(id: u64, collapsed: bool) {
      let found = STATE.with_borrow_mut(|state| {
         let category = state
            .categories
            .iter_mut()
            .find(|category| category.id == id)?;
         category.collapsed = collapsed;
         Some(())
      });
      if found.is_some() {
         save_and_apply();
      }
   }

   async fn heading_action(id: u64, action: HeadingAction) {
      match action {
         HeadingAction::Rename => {
            if let Some(name) = name_of(id) {
               ask_name(Naming::Rename(id), &name);
            }
         },
         HeadingAction::ChangeColor => pick_color(id),
         HeadingAction::MoveUp => shift_category(id, true),
         HeadingAction::MoveDown => shift_category(id, false),
         HeadingAction::Delete => delete(id).await,
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      let Some(root) = STATE.with_borrow(|state| state.window.as_ref().map(Window::root)) else {
         return;
      };
      if matches!(event, Event::Dismissed) {
         if tag == root {
            close_window();
         }
         return;
      }
      match root {
         DIALOG_ROOT => naming_event(tag, event),
         COLOR_ROOT => coloring_event(tag, event),
         _ => sorting_event(tag, event),
      }
   }
}
