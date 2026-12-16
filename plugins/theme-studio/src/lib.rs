mod color;
mod design;
mod kit;

use std::cell::RefCell;

use design::{
   Area,
   BLUR_MOST,
   Background,
   Design,
   EDGES_MOST,
   WIDTH_LEAST,
   WIDTH_MOST,
   GAP_MOST,
   PRESETS,
   Preset,
   ROUND_MOST,
   ZOOM_MOST,
};
use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   appearance::{
      Arrangement,
      Look,
      LookError,
      Picture,
      Side,
      Surfaces,
      arrange,
      fonts,
      pick_picture,
      set_fonts,
      theme_css,
   },
   commands::{
      Command,
      Outcome,
      register,
   },
   host::sleep,
   json::Value,
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      define,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Component,
      Dialog,
      DialogSize,
      Input,
      InputStyle,
      Mounted,
      Node,
      Select,
      SelectEntry,
      Slider,
      Space,
      TextStyle,
      copy,
      open_dialog,
      toast,
   },
};

use crate::color::Hsl;

const COMMAND: u32 = 1;
const ROOT: u32 = 2;
const START_FROM: u32 = 3;
const AREA: u32 = 4;
const HUE: u32 = 5;
const SATURATION: u32 = 6;
const LIGHTNESS: u32 = 7;
const HEX: u32 = 8;
const ROUND: u32 = 9;
const FIX_TEXT: u32 = 10;
const UNDO: u32 = 11;
const NAME: u32 = 12;
const SAVE: u32 = 13;
const DELETE: u32 = 14;
const COPY: u32 = 15;
const CODE: u32 = 16;
const USE_CODE: u32 = 17;
const TURN_OFF: u32 = 18;
const SOLID: u32 = 19;
const SERVERS_SIDE: u32 = 20;
const CHANNELS_SIDE: u32 = 21;
const MEMBERS_SIDE: u32 = 22;
const PANEL_SIDE: u32 = 23;
const GAP: u32 = 24;
const EDGES: u32 = 25;
const WIDTH: u32 = 40;
const FONT: u32 = 26;
const CHOOSE_PICTURE: u32 = 27;
const REMOVE_PICTURE: u32 = 28;
const STRENGTH: u32 = 29;
const BLUR: u32 = 30;
const ZOOM: u32 = 31;
const ACROSS: u32 = 32;
const DOWN: u32 = 33;

const CURRENT_KEY: &str = "current";
const SAVED_KEY: &str = "saved";
const OPEN_KEY: &str = "open";
const PRESET: &str = "preset:";
const OWN: &str = "own:";
const NOTHING: &str = "none";
const UNSAVED: &str = "unsaved";
const MOST_SAVED: usize = 50;
const NAME_LENGTH: usize = 40;
const REDRAW_MS: u32 = 60;
const PICTURE_MS: u32 = 400;
const LEFT: &str = "left";
const RIGHT: &str = "right";
const TOP: &str = "top";
const BOTTOM: &str = "bottom";
const DISCORD_FONT: &str = "discord";

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Saved {
   name: String,
   code: String,
}

struct Field {
   place: Node,
   input: Node,
}

struct Studio {
   _mounted:  Mounted,
   start:     Node,
   sliders:   Vec<(u32, Node)>,
   sides:     Vec<(u32, Node)>,
   font:      Node,
   hex:       Field,
   hex_shown: u32,
   readable:  Node,
   picture:   Node,
   name:      Field,
   code:      Field,
}

struct Looks {
   _colors:  Look,
   _places:  Look,
   _font:    Option<Look>,
}

struct State {
   design:   Design,
   on:       bool,
   before:   Option<(Design, bool)>,
   sliding:  Option<(u32, Area)>,
   area:     Area,
   sliders:  Hsl,
   name:     String,
   code:     String,
   saved:    Vec<Saved>,
   families: Vec<String>,
   looks:    Option<Looks>,
   steady:   Option<Background>,
   studio:   Option<Studio>,
   command:  Option<Command>,
   drawing:  bool,
   waiting:  bool,
   moving:   u32,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State {
      design:  PRESETS[0].design(),
      on:      false,
      before:  None,
      sliding: None,
      area:    Area::Chat,
      sliders: color::to_hsl(PRESETS[0].design().color(Area::Chat)),
      name:    String::new(),
      code:    String::new(),
      saved:   Vec::new(),
      families: Vec::new(),
      looks:   None,
      steady:  None,
      studio:  None,
      command: None,
      drawing: false,
      waiting: false,
      moving:  0,
   });
}

fn warn(what: &str, why: &str) {
   write(Level::Warn, &format!("theme-studio: {what}: {why}"));
}

fn load_saved() -> Vec<Saved> {
   storage::get(SAVED_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| Saved::parse(&item.to_text()))
            .filter(|saved| Design::from_code(&saved.code).is_some())
            .collect()
      })
      .unwrap_or_default()
}

fn store_saved(saved: &[Saved]) -> bool {
   let items = saved.iter().map(Saved::to_json).collect::<Vec<_>>();
   match storage::set(SAVED_KEY, &format!("[{}]", items.join(","))) {
      Ok(()) => true,
      Err(err) => {
         warn("saving your themes", err.name());
         false
      },
   }
}

fn store_current() {
   let code = STATE.with_borrow(|state| state.on.then(|| state.design.code_with_background()));
   let Some(code) = code else {
      storage::delete(CURRENT_KEY);
      return;
   };
   if let Err(err) = storage::set(CURRENT_KEY, &format!("\"{code}\"")) {
      warn("saving the current theme", err.name());
   }
}

fn side(right: bool) -> Side {
   if right {
      Side::Right
   } else {
      Side::Left
   }
}

fn arrangement(design: &Design, picture: Option<&Background>) -> Arrangement {
   Arrangement {
      servers:      side(design.servers_right),
      channels:     side(design.channels_right),
      members:      side(!design.members_left),
      panel_on_top: design.panel_on_top,
      channels_width: design.width / 100.0,
      surfaces:     Some(Surfaces {
         gap:      design.gap,
         round:    design.edges,
         frame:    design.paint(Area::Frame),
         servers:  design.paint(Area::Servers),
         channels: design.paint(Area::Channels),
         chat:     design.paint(Area::Chat),
         members:  design.paint(Area::Members),
         panel:    design.paint(Area::Panel),
         menus:    design.paint(Area::Menus),
         windows:  design.paint(Area::Settings),
         profile:  design.paint(Area::Profile),
         call:     design.paint(Area::Call),
      }),
      picture:      picture.map(|picture| {
         Picture {
            file:     picture.file.clone(),
            strength: picture.strength / 100.0,
            blur:     picture.blur,
            zoom:     picture.zoom / 100.0,
            across:   picture.across / 100.0,
            down:     picture.down / 100.0,
         }
      }),
   }
}

fn looks(design: &Design, picture: Option<&Background>) -> Result<Looks, LookError> {
   Ok(Looks {
      _colors: theme_css(&design.css())?,
      _places: arrange(&arrangement(design, picture))?,
      _font:   if design.font.is_empty() {
         None
      } else {
         Some(set_fonts(&design.font, "")?)
      },
   })
}

fn draw() {
   let fresh = STATE.with_borrow_mut(|state| {
      if state.moving == 0 {
         state.steady.clone_from(&state.design.background);
      }
      state
         .on
         .then(|| looks(&state.design, state.steady.as_ref()))
   });
   let Some(fresh) = fresh else {
      let old = STATE.with_borrow_mut(|state| state.looks.take());
      drop(old);
      return;
   };
   match fresh {
      Ok(looks) => {
         let old = STATE.with_borrow_mut(|state| state.looks.replace(looks));
         drop(old);
      },
      Err(LookError::NotOnThisPlatform) => toast("Themes only work in the desktop app"),
      Err(LookError::Failed(why)) => {
         warn("applying the theme", &why);
         toast("This theme couldn't be turned on");
      },
   }
}

async fn draw_picture_soon() {
   let turn = STATE.with_borrow_mut(|state| {
      state.moving = state.moving.wrapping_add(1).max(1);
      state.moving
   });
   sleep(PICTURE_MS).await;
   let rested = STATE.with_borrow_mut(|state| {
      let rested = state.moving == turn;
      if rested {
         state.moving = 0;
      }
      rested
   });
   if rested {
      draw_soon().await;
   }
}

async fn draw_soon() {
   let busy = STATE.with_borrow_mut(|state| {
      let busy = state.drawing;
      state.drawing = true;
      state.waiting = busy;
      busy
   });
   if busy {
      return;
   }
   loop {
      draw();
      sleep(REDRAW_MS).await;
      let again = STATE.with_borrow_mut(|state| {
         let again = state.waiting;
         state.waiting = false;
         state.drawing = again;
         again
      });
      if !again {
         break;
      }
   }
   store_current();
}

fn slider(value: f32, least: f32, most: f32) -> Slider {
   Slider {
      min:   least,
      max:   most,
      step:  1.0,
      value: value.round().clamp(least, most),
      marks: Vec::new(),
   }
}

fn hex_input(color: u32) -> Option<Node> {
   input(HEX, &color::hex(color), "#8b5cf6")
}

impl Field {
   fn new(input: Node) -> Option<Self> {
      let place = kit::column(0, Space::None)?;
      place.insert(&input, None);
      Some(Self { place, input })
   }

   fn replace(&mut self, fresh: Option<Node>) {
      let Some(fresh) = fresh else { return };
      self.place.remove(&self.input);
      self.place.insert(&fresh, None);
      self.input = fresh;
   }
}

fn name_input() -> Option<Node> {
   input(NAME, "", "Name of your theme")
}

fn code_input() -> Option<Node> {
   input(CODE, "", "Paste a theme code")
}

fn area_picker(area: Area) -> Select {
   Select {
      entries:  Area::ALL
         .into_iter()
         .map(|area| {
            SelectEntry {
               value: area.key().to_owned(),
               label: area.label().to_owned(),
            }
         })
         .collect(),
      selected: Some(area.key().to_owned()),
   }
}

fn own_theme(state: &State) -> Option<&Saved> {
   let code = state.design.code_with_background();
   state.saved.iter().find(|saved| saved.code == code)
}

fn selected(state: &State) -> String {
   if !state.on {
      return NOTHING.to_owned();
   }
   if let Some(saved) = own_theme(state) {
      return format!("{OWN}{}", saved.name);
   }
   PRESETS
      .iter()
      .find(|preset| preset.design() == state.design)
      .map_or_else(
         || UNSAVED.to_owned(),
         |preset| format!("{PRESET}{}", preset.name),
      )
}

fn start_picker(state: &State) -> Select {
   let entry = |value: String, label: String| SelectEntry { value, label };
   let selected = selected(state);
   let mut entries = vec![entry(NOTHING.to_owned(), "No theme".to_owned())];
   if selected == UNSAVED {
      entries.push(entry(UNSAVED.to_owned(), "Your changes, not saved yet".to_owned()));
   }
   entries.extend(
      state
         .saved
         .iter()
         .map(|saved| entry(format!("{OWN}{}", saved.name), format!("{} (yours)", saved.name))),
   );
   entries.extend(
      PRESETS
         .iter()
         .map(|preset| entry(format!("{PRESET}{}", preset.name), preset.label())),
   );
   Select {
      entries,
      selected: Some(selected),
   }
}

fn readable_line(design: &Design) -> Component {
   design.hard_to_read().map_or_else(
      || kit::line("Your text is easy to read on every area.", TextStyle::Muted, None),
      |area| {
         kit::line(
            &format!("Your text is hard to read here: {}.", area.label()),
            TextStyle::Body,
            None,
         )
      },
   )
}

fn report(result: Result<(), velacord::plugin::ui::UiError>) {
   if let Err(err) = result {
      warn("updating the window", err.name());
   }
}

fn slider_for(state: &State, tag: u32) -> Slider {
   let design = &state.design;
   let picture = |read: fn(&Background) -> f32, unset: f32| {
      design.background.as_ref().map_or(unset, read)
   };
   match tag {
      HUE => slider(state.sliders.hue, 0.0, 360.0),
      SATURATION => slider(state.sliders.saturation, 0.0, 100.0),
      LIGHTNESS => slider(state.sliders.lightness, 0.0, 100.0),
      SOLID => slider(design.solid(state.area), 0.0, 100.0),
      ROUND => slider(design.round, 0.0, ROUND_MOST),
      GAP => slider(design.gap, 0.0, GAP_MOST),
      EDGES => slider(design.edges, 0.0, EDGES_MOST),
      WIDTH => slider(design.width, WIDTH_LEAST, WIDTH_MOST),
      STRENGTH => slider(picture(|picture| picture.strength, 100.0), 0.0, 100.0),
      BLUR => slider(picture(|picture| picture.blur, 0.0), 0.0, BLUR_MOST),
      ZOOM => slider(picture(|picture| picture.zoom, 100.0), 100.0, ZOOM_MOST),
      ACROSS => slider(picture(|picture| picture.across, 50.0), 0.0, 100.0),
      _ => slider(picture(|picture| picture.down, 50.0), 0.0, 100.0),
   }
}

fn side_for(design: &Design, tag: u32) -> Select {
   let sides = [(LEFT, "Left"), (RIGHT, "Right")];
   let (places, second) = match tag {
      SERVERS_SIDE => (sides, design.servers_right),
      CHANNELS_SIDE => (sides, design.channels_right),
      MEMBERS_SIDE => (sides, !design.members_left),
      _ => ([(TOP, "Top"), (BOTTOM, "Bottom")], !design.panel_on_top),
   };
   Select {
      entries:  places
         .iter()
         .map(|(value, label)| {
            SelectEntry {
               value: (*value).to_owned(),
               label: (*label).to_owned(),
            }
         })
         .collect(),
      selected: Some(places[usize::from(second)].0.to_owned()),
   }
}

fn font_picker(state: &State) -> Select {
   let font = &state.design.font;
   let mut entries = vec![SelectEntry {
      value: DISCORD_FONT.to_owned(),
      label: "Discord's own".to_owned(),
   }];
   if !font.is_empty() && !state.families.contains(font) {
      entries.push(SelectEntry {
         value: font.clone(),
         label: format!("{font} (not on this PC)"),
      });
   }
   entries.extend(state.families.iter().map(|family| {
      SelectEntry {
         value: family.clone(),
         label: family.clone(),
      }
   }));
   Select {
      entries,
      selected: Some(if font.is_empty() {
         DISCORD_FONT.to_owned()
      } else {
         font.clone()
      }),
   }
}

fn picture_line(design: &Design) -> Component {
   kit::line(
      if design.background.is_some() {
         "Your picture shows through every area that is not fully solid."
      } else {
         "No picture yet. It stays on this PC and is never part of a shared code."
      },
      TextStyle::Muted,
      None,
   )
}

fn refresh(sliders: bool) {
   STATE.with_borrow_mut(|state| {
      let Some(mut studio) = state.studio.take() else {
         return;
      };
      let color = state.design.color(state.area);
      report(studio.start.update_select(&start_picker(state)));
      report(studio.readable.update(&readable_line(&state.design)));
      report(studio.picture.update(&picture_line(&state.design)));
      if studio.hex_shown != color {
         studio.hex.replace(hex_input(color));
         studio.hex_shown = color;
      }
      if sliders {
         for (tag, node) in &studio.sliders {
            report(node.update_slider(&slider_for(state, *tag)));
         }
         for (tag, node) in &studio.sides {
            report(node.update_segmented(&side_for(&state.design, *tag)));
         }
         report(studio.font.update_select(&font_picker(state)));
      }
      state.studio = Some(studio);
   });
}

fn follow_area(state: &mut State) {
   state.sliders = color::to_hsl(state.design.color(state.area));
}

async fn type_color(color: u32) {
   let known = STATE.with_borrow_mut(|state| {
      if let Some(studio) = &mut state.studio {
         studio.hex_shown = color;
      }
      state.design.color(state.area) == color
   });
   if !known {
      change(|state| state.design.set_color(state.area, color)).await;
   }
}

async fn change(change: impl FnOnce(&mut State)) {
   STATE.with_borrow_mut(|state| {
      state.before = Some((state.design.clone(), state.on));
      state.sliding = None;
      change(state);
      state.on = true;
      follow_area(state);
   });
   refresh(true);
   draw_soon().await;
}

fn input(tag: u32, initial: &str, placeholder: &str) -> Option<Node> {
   Node::create(
      tag,
      &Component::Input(Input {
         initial:     initial.to_owned(),
         placeholder: placeholder.to_owned(),
         style:       InputStyle::Plain,
         multiline:   false,
      }),
   )
   .ok()
}

fn labelled(parent: &Node, label: &str, control: &Node) {
   let Some(group) = kit::column(0, Space::Xs) else {
      return;
   };
   kit::add(&group, kit::text(label, TextStyle::Label));
   group.insert(control, None);
   parent.insert(&group, None);
}

struct Builder {
   sliders: Vec<(u32, Node)>,
   sides:   Vec<(u32, Node)>,
}

impl Builder {
   fn slider(&mut self, state: &State, card: &Node, label: &str, tag: u32) -> Option<()> {
      let node = Node::create_slider(tag, &slider_for(state, tag)).ok()?;
      labelled(card, label, &node);
      self.sliders.push((tag, node));
      Some(())
   }

   fn side(&mut self, state: &State, card: &Node, label: &str, tag: u32) -> Option<()> {
      let node = Node::create_segmented(tag, &side_for(&state.design, tag)).ok()?;
      labelled(card, label, &node);
      self.sides.push((tag, node));
      Some(())
   }
}

fn build(state: &State) -> Option<Studio> {
   let mut builder = Builder {
      sliders: Vec::new(),
      sides:   Vec::new(),
   };
   let root = kit::column(ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let page = kit::column(0, Space::Md)?;

   let look = kit::card(Some("Start from"), None)?;
   let start = Node::create_select(START_FROM, &start_picker(state)).ok()?;
   look.insert(&start, None);
   let quick = kit::row(0, Space::Sm)?;
   kit::add(&quick, kit::button(UNDO, "Undo", ButtonStyle::Secondary));
   kit::add(&quick, kit::button(TURN_OFF, "Turn theme off", ButtonStyle::Secondary));
   look.insert(&quick, None);
   page.insert(&look, None);

   let colors = kit::card(Some("Colors"), None)?;
   let areas = Node::create_select(AREA, &area_picker(state.area)).ok()?;
   labelled(&colors, "What do you want to color?", &areas);
   builder.slider(state, &colors, "Color", HUE)?;
   builder.slider(state, &colors, "Strength", SATURATION)?;
   builder.slider(state, &colors, "Brightness", LIGHTNESS)?;
   builder.slider(state, &colors, "Solid, 0 is see-through", SOLID)?;
   let hex_shown = state.design.color(state.area);
   let hex = Field::new(hex_input(hex_shown)?)?;
   labelled(&colors, "Color code, like #8b5cf6", &hex.place);
   let readable = Node::create(0, &readable_line(&state.design)).ok()?;
   colors.insert(&readable, None);
   let fixing = kit::row(0, Space::Sm)?;
   kit::add(&fixing, kit::button(FIX_TEXT, "Make text readable", ButtonStyle::Secondary));
   colors.insert(&fixing, None);
   page.insert(&colors, None);

   let places = kit::card(Some("Where things go"), None)?;
   builder.side(state, &places, "Server bar", SERVERS_SIDE)?;
   builder.side(state, &places, "Channel list", CHANNELS_SIDE)?;
   builder.side(state, &places, "Member list", MEMBERS_SIDE)?;
   builder.side(state, &places, "Your panel", PANEL_SIDE)?;
   builder.slider(state, &places, "Width of the channel list, 100 is your own", WIDTH)?;
   builder.slider(state, &places, "Space between areas", GAP)?;
   builder.slider(state, &places, "Round corners of the areas", EDGES)?;
   page.insert(&places, None);

   let background = kit::card(Some("Background picture"), None)?;
   let picture = Node::create(0, &picture_line(&state.design)).ok()?;
   background.insert(&picture, None);
   let picking = kit::row(0, Space::Sm)?;
   kit::add(&picking, kit::button(CHOOSE_PICTURE, "Choose picture", ButtonStyle::Primary));
   kit::add(&picking, kit::button(REMOVE_PICTURE, "Remove picture", ButtonStyle::Secondary));
   background.insert(&picking, None);
   builder.slider(state, &background, "Visibility", STRENGTH)?;
   builder.slider(state, &background, "Blur", BLUR)?;
   builder.slider(state, &background, "Zoom", ZOOM)?;
   builder.slider(state, &background, "Move left and right", ACROSS)?;
   builder.slider(state, &background, "Move up and down", DOWN)?;
   page.insert(&background, None);

   let shape = kit::card(Some("Buttons and font"), None)?;
   builder.slider(state, &shape, "Round corners, 100 is Discord's own", ROUND)?;
   let font = Node::create_select(FONT, &font_picker(state)).ok()?;
   labelled(&shape, "Font", &font);
   page.insert(&shape, None);

   let keep = kit::card(Some("Save and share"), None)?;
   let name = Field::new(name_input()?)?;
   keep.insert(&name.place, None);
   let saving = kit::row(0, Space::Sm)?;
   kit::add(&saving, kit::button(SAVE, "Save", ButtonStyle::Primary));
   kit::add(&saving, kit::button(DELETE, "Delete chosen theme", ButtonStyle::Danger));
   keep.insert(&saving, None);
   let code = Field::new(code_input()?)?;
   keep.insert(&code.place, None);
   let sharing = kit::row(0, Space::Sm)?;
   kit::add(&sharing, kit::button(USE_CODE, "Use code", ButtonStyle::Secondary));
   kit::add(&sharing, kit::button(COPY, "Copy my code", ButtonStyle::Secondary));
   keep.insert(&sharing, None);
   page.insert(&keep, None);

   body.insert(&page, None);
   root.insert(&body, None);
   let dialog = Dialog {
      title:    "Theme Studio".to_owned(),
      subtitle: Some("Every change shows right away".to_owned()),
      size:     DialogSize::Side,
   };
   let mounted = open_dialog(&dialog, &root, None)
      .inspect_err(|err| warn("opening the window", err.name()))
      .ok()?;
   Some(Studio {
      _mounted: mounted,
      start,
      sliders: builder.sliders,
      sides: builder.sides,
      font,
      hex,
      hex_shown,
      readable,
      picture,
      name,
      code,
   })
}

fn open() {
   STATE.with_borrow_mut(|state| {
      follow_area(state);
      state.name.clear();
      state.code.clear();
      if state.families.is_empty() {
         match fonts() {
            Ok(families) => state.families = families,
            Err(LookError::Failed(why)) => warn("reading your fonts", &why),
            Err(LookError::NotOnThisPlatform) => {},
         }
      }
   });
   match STATE.with_borrow(build) {
      Some(studio) => {
         let old = STATE.with_borrow_mut(|state| state.studio.replace(studio));
         drop(old);
      },
      None => toast("Theme Studio couldn't be opened"),
   }
}

async fn start_from(choice: String) {
   if choice == NOTHING {
      turn_off();
      return;
   }
   if choice == UNSAVED {
      return;
   }
   let design = STATE.with_borrow(|state| {
      if let Some(name) = choice.strip_prefix(PRESET) {
         return PRESETS.iter().find(|preset| preset.name == name).map(Preset::design);
      }
      let name = choice.strip_prefix(OWN)?;
      let saved = state.saved.iter().find(|saved| saved.name == name)?;
      Design::from_code(&saved.code)
   });
   let Some(design) = design else {
      toast("That theme is no longer there");
      return;
   };
   change(|state| state.design = design).await;
}

fn save() {
   let outcome = STATE.with_borrow_mut(|state| {
      let name = state.name.trim().chars().take(NAME_LENGTH).collect::<String>();
      if name.is_empty() {
         return "Type a name for your theme first".to_owned();
      }
      let mut saved = state.saved.clone();
      saved.retain(|theme| theme.name != name);
      if saved.len() >= MOST_SAVED {
         return format!("You can keep {MOST_SAVED} themes. Delete one first");
      }
      saved.push(Saved {
         name: name.clone(),
         code: state.design.code_with_background(),
      });
      if !store_saved(&saved) {
         return "Your theme couldn't be saved".to_owned();
      }
      state.saved = saved;
      state.name.clear();
      format!("Saved {name}")
   });
   STATE.with_borrow_mut(|state| {
      let done = state.name.is_empty();
      if let Some(studio) = state.studio.as_mut().filter(|_| done) {
         studio.name.replace(name_input());
      }
   });
   refresh(true);
   toast(&outcome);
}

fn delete() {
   let outcome = STATE.with_borrow_mut(|state| {
      let Some(name) = own_theme(state).filter(|_| state.on).map(|saved| saved.name.clone()) else {
         return "Choose one of your own themes first".to_owned();
      };
      let mut saved = state.saved.clone();
      saved.retain(|theme| theme.name != name);
      if !store_saved(&saved) {
         return "Your theme couldn't be deleted".to_owned();
      }
      state.saved = saved;
      format!("Deleted {name}. Its colors stay until you change them")
   });
   refresh(true);
   toast(&outcome);
}

async fn make_readable() {
   change(|state| state.design.fix_text()).await;
   let left = STATE.with_borrow(|state| state.design.hard_to_read());
   if let Some(area) = left {
      toast(&format!(
         "Some areas are light and some are dark, so one text color can't fit all. Change this one: {}",
         area.label()
      ));
   }
}

fn forget_pictures() {
   let used = STATE.with_borrow(|state| {
      let saved = state.saved.iter().filter_map(|saved| Design::from_code(&saved.code));
      let before = state.before.iter().map(|(design, _)| design.clone());
      saved
         .chain(before)
         .chain([state.design.clone()])
         .filter_map(|design| design.background.map(|picture| picture.file))
         .collect::<Vec<_>>()
   });
   for file in storage::list_files() {
      if !used.contains(&file) {
         storage::remove_file(&file);
      }
   }
}

async fn choose_picture() {
   match pick_picture().await {
      Ok(Some(file)) => {
         change(|state| {
            if state.design.background.is_none() {
               state.design.let_picture_through();
            }
            state.design.background = Some(Background::new(file));
         })
         .await;
         forget_pictures();
      },
      Ok(None) => {},
      Err(LookError::Failed(why)) => {
         warn("using your picture", &why);
         toast("This picture couldn't be used. Try a JPG, PNG or WebP file");
      },
      Err(LookError::NotOnThisPlatform) => toast("Pictures only work in the desktop app"),
   }
}

async fn remove_picture() {
   if STATE.with_borrow(|state| state.design.background.is_none()) {
      toast("There is no picture to remove");
      return;
   }
   change(|state| state.design.background = None).await;
}

fn move_area(design: &mut Design, tag: u32, place: &str) {
   match tag {
      SERVERS_SIDE => design.servers_right = place == RIGHT,
      CHANNELS_SIDE => design.channels_right = place == RIGHT,
      MEMBERS_SIDE => design.members_left = place == LEFT,
      _ => design.panel_on_top = place == TOP,
   }
}

async fn use_code() {
   let design = STATE.with_borrow(|state| {
      let mut design = Design::from_code(&state.code)?;
      design.background.clone_from(&state.design.background);
      Some(design)
   });
   let Some(design) = design else {
      toast("That is not a Theme Studio code");
      return;
   };
   change(|state| {
      state.design = design;
      state.code.clear();
   })
   .await;
   STATE.with_borrow_mut(|state| {
      if let Some(studio) = &mut state.studio {
         studio.code.replace(code_input());
      }
   });
   toast("Theme code used");
}

async fn undo() {
   let back = STATE.with_borrow_mut(|state| {
      let Some((design, on)) = state.before.take() else {
         return false;
      };
      state.before = Some((state.design.clone(), state.on));
      state.design = design;
      state.on = on;
      state.sliding = None;
      follow_area(state);
      true
   });
   if !back {
      toast("Nothing to undo yet");
      return;
   }
   refresh(true);
   draw_soon().await;
}

fn turn_off() {
   let was_on = STATE.with_borrow_mut(|state| {
      let was_on = state.on;
      if was_on {
         state.before = Some((state.design.clone(), true));
      }
      state.on = false;
      was_on
   });
   refresh(true);
   draw();
   store_current();
   toast(if was_on { "Theme turned off" } else { "No theme is on" });
}

async fn slide(tag: u32, text: &str) {
   let Ok(value) = text.parse::<f32>() else {
      return;
   };
   if !value.is_finite() {
      return;
   }
   STATE.with_borrow_mut(|state| {
      let sliding = Some((tag, state.area));
      if state.sliding != sliding {
         state.before = Some((state.design.clone(), state.on));
         state.sliding = sliding;
      }
      state.on = true;
      match tag {
         HUE => state.sliders.hue = value,
         SATURATION => state.sliders.saturation = value,
         LIGHTNESS => state.sliders.lightness = value,
         SOLID => state.design.set_solid(state.area, value),
         ROUND => state.design.set_round(value),
         GAP => state.design.set_gap(value),
         EDGES => state.design.set_edges(value),
         WIDTH => state.design.set_width(value),
         _ => {
            if let Some(picture) = &mut state.design.background {
               picture.set(tag, value);
            }
         },
      }
      if matches!(tag, HUE | SATURATION | LIGHTNESS) {
         state.design.set_color(state.area, color::from_hsl(state.sliders));
      }
   });
   refresh(false);
   if matches!(tag, STRENGTH | BLUR | ZOOM | ACROSS | DOWN) {
      draw_picture_soon().await;
   } else {
      draw_soon().await;
   }
}

impl Background {
   fn set(&mut self, tag: u32, value: f32) {
      match tag {
         STRENGTH => self.strength = value.clamp(0.0, 100.0),
         BLUR => self.blur = value.clamp(0.0, BLUR_MOST),
         ZOOM => self.zoom = value.clamp(100.0, ZOOM_MOST),
         ACROSS => self.across = value.clamp(0.0, 100.0),
         _ => self.down = value.clamp(0.0, 100.0),
      }
   }
}

struct ThemeStudio;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   description: "Make your own Discord theme: colors, background picture, font and where the lists go. Every change shows right away, also with /theme",
   warning: "Saves your themes and a copy of your background picture on this PC and sends nothing. Turn off other theme and font plugins first, the last one that changes something wins",
   version: "0.1.0",
   author: "Velacord",
)]
impl Plugin for ThemeStudio {
   async fn init() -> Result<(), String> {
      define(&[Spec {
         key:         OPEN_KEY.to_owned(),
         title:       "Open Theme Studio".to_owned(),
         description: Some("Change colors, picture, font and where things go".to_owned()),
         kind:        Kind::Button(None),
      }]);
      let command = register(COMMAND, "theme", "Open Theme Studio", None)
         .inspect_err(|err| warn("adding /theme", err.name()))
         .ok();
      let current = storage::get(CURRENT_KEY)
         .and_then(|text| String::parse(&text))
         .and_then(|code| Design::from_code(&code));
      STATE.with_borrow_mut(|state| {
         state.saved = load_saved();
         state.command = command;
         if let Some(design) = current {
            state.design = design;
            state.on = true;
         }
      });
      let start = STATE.with_borrow(|state| state.on);
      if start {
         draw();
      }
      Ok(())
   }

   async fn setting_pressed(key: String) {
      if key == OPEN_KEY {
         open();
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (ROOT, Event::Dismissed) => {
            let studio = STATE.with_borrow_mut(|state| state.studio.take());
            drop(studio);
         },
         (START_FROM, Event::Input(choice)) => start_from(choice).await,
         (AREA, Event::Input(key)) => {
            if let Some(area) = Area::from_key(&key) {
               STATE.with_borrow_mut(|state| {
                  state.area = area;
                  follow_area(state);
               });
               refresh(true);
            }
         },
         (
            HUE | SATURATION | LIGHTNESS | SOLID | ROUND | GAP | EDGES | WIDTH | STRENGTH | BLUR | ZOOM
            | ACROSS | DOWN,
            Event::Input(value),
         ) => slide(tag, &value).await,
         (SERVERS_SIDE | CHANNELS_SIDE | MEMBERS_SIDE | PANEL_SIDE, Event::Input(place)) => {
            change(|state| move_area(&mut state.design, tag, &place)).await;
         },
         (FONT, Event::Input(font)) => {
            change(|state| {
               state.design.font = if font == DISCORD_FONT { String::new() } else { font };
            })
            .await;
         },
         (CHOOSE_PICTURE, Event::Press) => choose_picture().await,
         (REMOVE_PICTURE, Event::Press) => remove_picture().await,
         (HEX, Event::Input(text) | Event::Submit(text)) => {
            if let Some(color) = color::parse(&text) {
               type_color(color).await;
            }
         },
         (NAME, Event::Input(text)) => STATE.with_borrow_mut(|state| state.name = text),
         (CODE, Event::Input(text)) => STATE.with_borrow_mut(|state| state.code = text),
         (NAME, Event::Submit(text)) => {
            STATE.with_borrow_mut(|state| state.name = text);
            save();
         },
         (CODE, Event::Submit(text)) => {
            STATE.with_borrow_mut(|state| state.code = text);
            use_code().await;
         },
         (FIX_TEXT, Event::Press) => make_readable().await,
         (UNDO, Event::Press) => undo().await,
         (SAVE, Event::Press) => save(),
         (DELETE, Event::Press) => delete(),
         (USE_CODE, Event::Press) => use_code().await,
         (COPY, Event::Press) => {
            copy(&STATE.with_borrow(|state| state.design.code()));
            toast("Copied your theme code");
         },
         (TURN_OFF, Event::Press) => turn_off(),
         _ => {},
      }
   }
}
