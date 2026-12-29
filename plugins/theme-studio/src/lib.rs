use velacord_sdk::{
   FromJson as _,
   ToJson as _,
   build,
};
mod color;
mod design;
mod layout;
#[path = "../../desktop-themes/src/on_light.rs"]
mod on_light;

use std::cell::RefCell;

use design::{
   Area,
   BLUR_MOST,
   Background,
   Button,
   Design,
   EDGES_MOST,
   GAP_MOST,
   ICONS_LEAST,
   ICONS_MOST,
   PRESETS,
   Place as Spot,
   ROUND_MOST,
   SPACING_MOST,
   WIDTH_LEAST,
   WIDTH_MOST,
   ZOOM_MOST,
};
use velacord_sdk::{
   Tree,
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   looks::{
      self,
      Backdrop,
      Docked,
      Edge,
      Frame,
      Lean,
      Look,
      LookTrouble,
      Room,
      Seat,
      ServerBar,
      Side,
      Surfaces,
      Tile,
   },
   options::{
      self,
      Control,
      OptionRow,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   store,
   view::{
      self,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Offer,
      Pick,
      Slider,
      Touch,
   },
};

use crate::{
   color::Hsl,
   layout::{
      CORNERS_MOST,
      Hold,
      Part,
      Piece,
      Position,
      SHARE_LEAST,
      SHARE_MOST,
   },
};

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
const ICONS: u32 = 41;
const SPACING: u32 = 42;
const SHAPE: u32 = 43;
const ALIGN: u32 = 44;
const SEARCH: u32 = 45;
const EDIT: u32 = 46;
const PART: u32 = 47;
const PART_PLACE: u32 = 48;
const PART_HOLD: u32 = 49;
const PART_SHOWN: u32 = 50;
const PART_SIZE: u32 = 51;
const PART_LENGTH: u32 = 52;
const PART_ACROSS: u32 = 53;
const PART_DOWN: u32 = 54;
const PART_WIDE: u32 = 55;
const PART_TALL: u32 = 56;
const PART_ROUND: u32 = 57;
const PART_RESET: u32 = 58;
const PICTURE_OF: u32 = 59;
const EXPORT: u32 = 60;
const IMPORT: u32 = 61;
const DISCORD_BUTTON: u32 = 62;
const PLUS_BUTTON: u32 = 63;
const COMPASS_BUTTON: u32 = 64;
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
const START: &str = "start";
const MIDDLE: &str = "middle";
const ROUND_ICONS: &str = "round";
const USUAL_ICONS: &str = "usual";
const SHOWN: &str = "shown";
const HIDDEN: &str = "hidden";
const WITH_SEARCH: &str = "search";
const WITHOUT_SEARCH: &str = "no-search";
const WITH_BACKGROUND: &str = "background";
const WITHOUT_BACKGROUND: &str = "no-background";
const USUAL: &str = "usual";
const FREE: &str = "free";
const DOCK: &str = "dock:";
const WHOLE_WINDOW: &str = "window";
const DOCK_MOST: f32 = 600.0;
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
   _mounted:  Shown,
   start:     Node,
   sliders:   Vec<(u32, Node)>,
   sides:     Vec<(u32, Node)>,
   font:      Node,
   hex:       Field,
   hex_shown: u32,
   readable:  Node,
   picture:   Node,
   details:   Node,
   detail:    Node,
   name:      Field,
   code:      Field,
}

struct Looks {
   _colors:  Option<Look>,
   _places:  Look,
   _servers: Option<Look>,
   _font:    Option<Look>,
   _layout:  Option<Look>,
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
   steady:   Option<Design>,
   part:     Part,
   pictured: Option<Part>,
   editing:  bool,
   studio:   Option<Studio>,
   command:  Option<Command>,
   drawing:  bool,
   waiting:  bool,
   moving:   u32,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State {
      design:  Design::stock(),
      on:      false,
      before:  None,
      sliding: None,
      area:    Area::Chat,
      sliders: color::to_hsl(Design::stock().color(Area::Chat)),
      name:    String::new(),
      code:    String::new(),
      saved:   Vec::new(),
      families: Vec::new(),
      looks:   None,
      steady:  None,
      part:    Part::Servers,
      pictured: None,
      editing: false,
      studio:  None,
      command: None,
      drawing: false,
      waiting: false,
      moving:  0,
   });
}

fn warn(what: &str, why: &str) {
   app::warn(&format!("theme-studio: {what}: {why}"));
}

fn load_saved() -> Vec<Saved> {
   store::load::<Tree>(SAVED_KEY)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| Saved::parse(&item.json(false)))
            .filter(|saved| Design::from_code(&saved.code).is_some())
            .collect()
      })
      .unwrap_or_default()
}

fn store_saved(saved: &[Saved]) -> bool {
   let items = saved.iter().map(Saved::to_json).collect::<Vec<_>>();
   match store::write(SAVED_KEY, &format!("[{}]", items.join(","))) {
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
      store::forget(CURRENT_KEY);
      return;
   };
   if let Err(err) = store::write(CURRENT_KEY, &format!("\"{code}\"")) {
      warn("saving the current theme", err.name());
   }
}

fn side(right: bool) -> Side {
   if right { Side::Right } else { Side::Left }
}

fn shown_picture(picture: &Background) -> Backdrop {
   Backdrop {
      file:     picture.file.clone(),
      strength: picture.strength / 100.0,
      blur:     picture.blur,
      zoom:     picture.zoom / 100.0,
      right:    picture.across / 100.0,
      down:     picture.down / 100.0,
   }
}

fn kept_picture(picture: Backdrop) -> Background {
   Background {
      file:     picture.file,
      strength: (picture.strength * 100.0).round(),
      blur:     picture.blur.round(),
      zoom:     (picture.zoom * 100.0).round(),
      across:   (picture.right * 100.0).round(),
      down:     (picture.down * 100.0).round(),
   }
}

const fn edge(place: Spot) -> Edge {
   match place {
      Spot::Left => Edge::Left,
      Spot::Right => Edge::Right,
      Spot::Top => Edge::Top,
      Spot::Bottom => Edge::Bottom,
   }
}

const fn edge_back(edge: Edge) -> Spot {
   match edge {
      Edge::Left => Spot::Left,
      Edge::Right => Spot::Right,
      Edge::Top => Spot::Top,
      Edge::Bottom => Spot::Bottom,
   }
}

fn sent_piece(piece: &Piece) -> Tile {
   Tile {
      area:     match piece.part {
         Part::Servers => looks::Area::Servers,
         Part::Channels => looks::Area::Channels,
         Part::Chat => looks::Area::Chat,
         Part::Members => looks::Area::Members,
         Part::Panel => looks::Area::Panel,
         Part::TitleBar => looks::Area::TitleBar,
         Part::MessageBox => looks::Area::MessageBox,
      },
      seat:     match piece.position {
         Position::Usual => Seat::Usual,
         Position::Docked {
            edge: side,
            hold,
            size,
            length,
         } => {
            Seat::Docked(Docked {
               edge:  edge(side),
               lean:  match hold {
                  Hold::Fill => Lean::Fill,
                  Hold::Start => Lean::Start,
                  Hold::Center => Lean::Middle,
                  Hold::End => Lean::End,
               },
               thick: size,
               long:  length,
            })
         },
         Position::Free {
            across,
            down,
            wide,
            tall,
         } => {
            Seat::Free(Frame {
               left:   across,
               top:    down,
               width:  wide,
               height: tall,
            })
         },
      },
      hidden:   piece.hidden,
      corners:  piece.round,
      backdrop: piece.picture.as_ref().map(shown_picture),
   }
}

fn kept_piece(piece: Tile) -> Piece {
   Piece {
      part:     match piece.area {
         looks::Area::Servers => Part::Servers,
         looks::Area::Channels => Part::Channels,
         looks::Area::Chat => Part::Chat,
         looks::Area::Members => Part::Members,
         looks::Area::Panel => Part::Panel,
         looks::Area::TitleBar => Part::TitleBar,
         looks::Area::MessageBox => Part::MessageBox,
      },
      position: match piece.seat {
         Seat::Usual => Position::Usual,
         Seat::Docked(dock) => {
            Position::Docked {
               edge:   edge_back(dock.edge),
               hold:   match dock.lean {
                  Lean::Fill => Hold::Fill,
                  Lean::Start => Hold::Start,
                  Lean::Middle => Hold::Center,
                  Lean::End => Hold::End,
               },
               size:   dock.thick,
               length: dock.long,
            }
         },
         Seat::Free(spot) => {
            Position::Free {
               across: spot.left,
               down:   spot.top,
               wide:   spot.width,
               tall:   spot.height,
            }
         },
      },
      hidden:   piece.hidden,
      round:    piece.corners,
      picture:  piece.backdrop.map(kept_picture),
   }
}

fn sent_pieces(design: &Design) -> Vec<Tile> {
   design.pieces.iter().map(sent_piece).collect()
}

fn arrangement(design: &Design) -> Room {
   Room {
      servers:       side(design.servers_place() == Spot::Right),
      channels:      side(design.channels_right),
      members:       side(!design.members_left),
      panel_above:   design.panel_on_top,
      channel_width: design.width / 100.0,
      surfaces:      design.paints().then(|| {
         Surfaces {
            gap:      design.gap,
            corners:  design.edges,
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
         }
      }),
      backdrop:      design.background.as_ref().map(shown_picture),
   }
}

fn server_bar(design: &Design) -> ServerBar {
   let servers = design.servers;
   ServerBar {
      at:        edge(design.servers_place()),
      icon_size: servers.icons / 100.0,
      gap:       servers.spacing,
      circles:   servers.round,
      middle:    servers.centered,
      search:    servers.search,
   }
}

fn where_possible(look: Result<Look, LookTrouble>) -> Result<Option<Look>, LookTrouble> {
   match look {
      Ok(look) => Ok(Some(look)),
      Err(LookTrouble::OtherSystem) => Ok(None),
      Err(err) => Err(err),
   }
}

fn looks(design: &Design) -> Result<Looks, LookTrouble> {
   Ok(Looks {
      _colors:  design.css().map(|css| looks::style(&css)).transpose()?,
      _places:  looks::furnish(&arrangement(design))?,
      _servers: where_possible(looks::set_server_bar(server_bar(design)))?,
      _layout:  if design.pieces.is_empty() {
         None
      } else {
         where_possible(looks::lay_out(&sent_pieces(design)))?
      },
      _font:    if design.font.is_empty() {
         None
      } else {
         Some(looks::use_fonts(&design.font, "")?)
      },
   })
}

fn draw() {
   let fresh = STATE.with_borrow_mut(|state| {
      let mut shown = state.design.clone();
      match &state.steady {
         Some(steady) if state.moving != 0 => shown.keep_pictures_of(steady),
         _ => state.steady = Some(shown.clone()),
      }
      state.on.then(|| looks(&shown))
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
      Err(LookTrouble::OtherSystem) => screen::toast("Themes only work in the desktop app"),
      Err(LookTrouble::Failed(why)) => {
         warn("applying the theme", &why);
         screen::toast("This theme couldn't be turned on");
      },
   }
}

async fn draw_picture_soon() {
   let turn = STATE.with_borrow_mut(|state| {
      state.moving = state.moving.wrapping_add(1).max(1);
      state.moving
   });
   app::sleep(PICTURE_MS).await;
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
      app::sleep(REDRAW_MS).await;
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
      least:   least,
      most:    most,
      step:    1.0,
      at:      value.round().clamp(least, most),
      notches: Vec::new(),
   }
}

fn hex_input(color: u32) -> Option<Node> {
   input(HEX, &color::hex(color), "#8b5cf6")
}

impl Field {
   fn new(input: Node) -> Option<Self> {
      let place = build::column(0, Gap::None)?;
      place.put(&input, None);
      Some(Self { place, input })
   }

   fn replace(&mut self, fresh: Option<Node>) {
      let Some(fresh) = fresh else { return };
      self.place.take(&self.input);
      self.place.put(&fresh, None);
      self.input = fresh;
   }
}

fn name_input() -> Option<Node> {
   input(NAME, "", "Name of your theme")
}

fn code_input() -> Option<Node> {
   input(CODE, "", "Paste a theme code")
}

fn area_picker(area: Area) -> Pick {
   Pick {
      offers: Area::ALL
         .into_iter()
         .map(|area| {
            Offer {
               value: area.key().to_owned(),
               label: area.label().to_owned(),
            }
         })
         .collect(),
      chosen: Some(area.key().to_owned()),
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

fn start_picker(state: &State) -> Pick {
   let entry = |value: String, label: String| Offer { value, label };
   let selected = selected(state);
   let mut entries = vec![entry(NOTHING.to_owned(), "No theme".to_owned())];
   if selected == UNSAVED {
      entries.push(entry(
         UNSAVED.to_owned(),
         "Your changes, not saved yet".to_owned(),
      ));
   }
   entries.extend(state.saved.iter().map(|saved| {
      entry(
         format!("{OWN}{}", saved.name),
         format!("{} (yours)", saved.name),
      )
   }));
   entries.extend(
      PRESETS
         .iter()
         .map(|preset| entry(format!("{PRESET}{}", preset.name), preset.label())),
   );
   Pick {
      offers: entries,
      chosen: Some(selected),
   }
}

fn readable_line(design: &Design) -> view::Part {
   design.hard_to_read().map_or_else(
      || {
         build::words(
            "Your text is easy to read on every area.",
            Lettering::Quiet,
            None,
         )
      },
      |area| {
         build::words(
            &format!("Your text is hard to read here: {}.", area.label()),
            Lettering::Normal,
            None,
         )
      },
   )
}

fn report(result: Result<(), Trouble>) {
   if let Err(err) = result {
      warn("updating the window", err.name());
   }
}

fn slider_for(state: &State, tag: u32) -> Slider {
   let design = &state.design;
   let picture = |read: fn(&Background) -> f32, unset: f32| {
      design.picture(state.pictured).as_ref().map_or(unset, read)
   };
   let piece = design.piece(state.part);
   match tag {
      HUE => slider(state.sliders.hue, 0.0, 360.0),
      SATURATION => slider(state.sliders.saturation, 0.0, 100.0),
      LIGHTNESS => slider(state.sliders.lightness, 0.0, 100.0),
      SOLID => slider(design.solid(state.area), 0.0, 100.0),
      ROUND => slider(design.round, 0.0, ROUND_MOST),
      GAP => slider(design.gap, 0.0, GAP_MOST),
      EDGES => slider(design.edges, 0.0, EDGES_MOST),
      ICONS => slider(design.servers.icons, ICONS_LEAST, ICONS_MOST),
      SPACING => slider(design.servers.spacing, 0.0, SPACING_MOST),
      WIDTH => slider(design.width, WIDTH_LEAST, WIDTH_MOST),
      PART_SIZE | PART_LENGTH | PART_ACROSS | PART_DOWN | PART_WIDE | PART_TALL => {
         let (size, length, free) = match piece.position {
            Position::Docked { size, length, .. } => (size, length, [0.0; 4]),
            Position::Free {
               across,
               down,
               wide,
               tall,
            } => (0.0, 0.0, [across, down, wide, tall]),
            Position::Usual => (0.0, 0.0, [0.0; 4]),
         };
         match tag {
            PART_SIZE => slider(size, 0.0, DOCK_MOST),
            PART_LENGTH => slider(length, SHARE_LEAST, SHARE_MOST),
            PART_ACROSS => slider(free[0], 0.0, SHARE_MOST),
            PART_DOWN => slider(free[1], 0.0, SHARE_MOST),
            PART_WIDE => slider(free[2], SHARE_LEAST, SHARE_MOST),
            _ => slider(free[3], SHARE_LEAST, SHARE_MOST),
         }
      },
      PART_ROUND => slider(piece.round.unwrap_or(design.edges), 0.0, CORNERS_MOST),
      STRENGTH => slider(picture(|picture| picture.strength, 100.0), 0.0, 100.0),
      BLUR => slider(picture(|picture| picture.blur, 0.0), 0.0, BLUR_MOST),
      ZOOM => slider(picture(|picture| picture.zoom, 100.0), 100.0, ZOOM_MOST),
      ACROSS => slider(picture(|picture| picture.across, 50.0), 0.0, 100.0),
      _ => slider(picture(|picture| picture.down, 50.0), 0.0, 100.0),
   }
}

fn moved_to(design: &Design, part: Part) -> Option<&'static str> {
   match design.piece(part).position {
      Position::Usual => None,
      Position::Docked { edge, .. } => Some(edge.key()),
      Position::Free { .. } => Some(FREE),
   }
}

const fn button_of(tag: u32) -> Button {
   match tag {
      PLUS_BUTTON => Button::Plus,
      COMPASS_BUTTON => Button::Compass,
      _ => Button::Discord,
   }
}

fn side_for(design: &Design, tag: u32) -> Pick {
   let sides = [(LEFT, "Left"), (RIGHT, "Right")];
   let servers = design.servers;
   let (places, chosen) = match tag {
      SERVERS_SIDE => {
         (
            Spot::ALL.map(|spot| (spot.key(), spot.label())).to_vec(),
            moved_to(design, Part::Servers).unwrap_or(servers.place.key()),
         )
      },
      SHAPE => {
         (
            vec![(USUAL_ICONS, "Usual"), (ROUND_ICONS, "Circles")],
            if servers.round {
               ROUND_ICONS
            } else {
               USUAL_ICONS
            },
         )
      },
      ALIGN => {
         (
            vec![(START, "Start"), (MIDDLE, "Middle")],
            if servers.centered { MIDDLE } else { START },
         )
      },
      SEARCH => {
         (
            vec![(WITHOUT_SEARCH, "Off"), (WITH_SEARCH, "On")],
            if servers.search {
               WITH_SEARCH
            } else {
               WITHOUT_SEARCH
            },
         )
      },
      DISCORD_BUTTON | PLUS_BUTTON | COMPASS_BUTTON => {
         (
            vec![(WITHOUT_BACKGROUND, "Off"), (WITH_BACKGROUND, "On")],
            if servers.is_bare(button_of(tag)) {
               WITHOUT_BACKGROUND
            } else {
               WITH_BACKGROUND
            },
         )
      },
      CHANNELS_SIDE => {
         (
            sides.to_vec(),
            moved_to(design, Part::Channels).unwrap_or(if design.channels_right {
               RIGHT
            } else {
               LEFT
            }),
         )
      },
      MEMBERS_SIDE => {
         (
            sides.to_vec(),
            moved_to(design, Part::Members).unwrap_or(if design.members_left {
               LEFT
            } else {
               RIGHT
            }),
         )
      },
      _ => {
         (
            vec![(TOP, "Top"), (BOTTOM, "Bottom")],
            moved_to(design, Part::Panel).unwrap_or(if design.panel_on_top { TOP } else { BOTTOM }),
         )
      },
   };
   choices(&places, chosen)
}

fn choices(places: &[(&str, &str)], chosen: &str) -> Pick {
   let known = places.iter().any(|(value, _)| *value == chosen);
   let moved = (!known).then_some((chosen, "Moved by hand"));
   Pick {
      offers: places
         .iter()
         .chain(&moved)
         .map(|(value, label)| {
            Offer {
               value: (*value).to_owned(),
               label: (*label).to_owned(),
            }
         })
         .collect(),
      chosen: Some(chosen.to_owned()),
   }
}

fn font_picker(state: &State) -> Pick {
   let font = &state.design.font;
   let mut entries = vec![Offer {
      value: DISCORD_FONT.to_owned(),
      label: "Discord's own".to_owned(),
   }];
   if !font.is_empty() && !state.families.contains(font) {
      entries.push(Offer {
         value: font.clone(),
         label: format!("{font} (not on this PC)"),
      });
   }
   entries.extend(state.families.iter().map(|family| {
      Offer {
         value: family.clone(),
         label: family.clone(),
      }
   }));
   Pick {
      offers: entries,
      chosen: Some(if font.is_empty() {
         DISCORD_FONT.to_owned()
      } else {
         font.clone()
      }),
   }
}

fn part_place(piece: &Piece) -> String {
   match piece.position {
      Position::Usual => USUAL.to_owned(),
      Position::Docked { edge, .. } => format!("{DOCK}{}", edge.key()),
      Position::Free { .. } => FREE.to_owned(),
   }
}

fn part_picker(part: Part) -> Pick {
   choices(
      &Part::ALL.map(|part| (part.key(), part.label())),
      part.key(),
   )
}

fn pictured_picker(pictured: Option<Part>) -> Pick {
   let mut places = vec![(WHOLE_WINDOW, "The whole window")];
   places.extend(Part::ALL.map(|part| (part.key(), part.label())));
   choices(&places, pictured.map_or(WHOLE_WINDOW, Part::key))
}

fn details(state: &State) -> Option<Node> {
   let piece = state.design.piece(state.part);
   let card = build::column(0, Gap::Small)?;
   let places = [
      (USUAL, "Not moved by hand"),
      ("dock:left", "Docked to the left edge"),
      ("dock:right", "Docked to the right edge"),
      ("dock:top", "Docked to the top edge"),
      ("dock:bottom", "Docked to the bottom edge"),
      (FREE, "Anywhere, floating"),
   ];
   let place = Node::new(
      PART_PLACE,
      &view::Part::Dropdown(choices(&places, &part_place(&piece))),
   )
   .ok()?;
   labelled(&card, "Where it goes", &place);
   let shown = choices(
      &[(SHOWN, "Shown"), (HIDDEN, "Hidden")],
      if piece.hidden { HIDDEN } else { SHOWN },
   );
   labelled(
      &card,
      "Show this area",
      &Node::new(PART_SHOWN, &view::Part::Segments(shown)).ok()?,
   );
   let mut sliders = Vec::new();
   match piece.position {
      Position::Usual => {},
      Position::Docked { edge, hold, .. } => {
         let (start, middle, end) = if matches!(edge, Spot::Left | Spot::Right) {
            ("Top", "Middle", "Bottom")
         } else {
            ("Left", "Middle", "Right")
         };
         let holds = [
            (Hold::Fill.key(), "Whole edge"),
            (Hold::Start.key(), start),
            (Hold::Center.key(), middle),
            (Hold::End.key(), end),
         ];
         let along = Node::new(
            PART_HOLD,
            &view::Part::Segments(choices(&holds, hold.key())),
         )
         .ok()?;
         labelled(&card, "Where on that edge", &along);
         sliders.push((PART_SIZE, "Thickness in pixels, 0 is Discord's own"));
         if hold != Hold::Fill {
            sliders.push((PART_LENGTH, "Length, 100 is the whole edge"));
         }
      },
      Position::Free { .. } => {
         sliders.extend([
            (PART_ACROSS, "From the left, in percent of the window"),
            (PART_DOWN, "From the top, in percent of the window"),
            (PART_WIDE, "Width, in percent of the window"),
            (PART_TALL, "Height, in percent of the window"),
         ]);
      },
   }
   sliders.push((PART_ROUND, "Round corners of this area"));
   for (tag, label) in sliders {
      labelled(
         &card,
         label,
         &Node::new(tag, &view::Part::Slider(slider_for(state, tag))).ok()?,
      );
   }
   let buttons = build::row(0, Gap::Small)?;
   build::add(
      &buttons,
      build::button(PART_RESET, "Reset this area", ButtonLook::Second),
   );
   card.put(&buttons, None);
   Some(card)
}

fn picture_line(state: &State) -> view::Part {
   build::words(
      if state.design.picture(state.pictured).is_some() {
         "Your picture shows through every area that is not fully solid."
      } else {
         "No picture here yet. Pictures are never part of a shared code, only of a theme file."
      },
      Lettering::Quiet,
      None,
   )
}

fn refresh(sliders: bool) {
   STATE.with_borrow_mut(|state| {
      let Some(mut studio) = state.studio.take() else {
         return;
      };
      let color = state.design.color(state.area);
      report(
         studio
            .start
            .change(&view::Part::Dropdown(start_picker(state))),
      );
      report(studio.readable.change(&readable_line(&state.design)));
      report(studio.picture.change(&picture_line(state)));
      if studio.hex_shown != color {
         studio.hex.replace(hex_input(color));
         studio.hex_shown = color;
      }
      if sliders {
         for (tag, node) in &studio.sliders {
            report(node.change(&view::Part::Slider(slider_for(state, *tag))));
         }
         for (tag, node) in &studio.sides {
            report(node.change(&view::Part::Segments(side_for(&state.design, *tag))));
         }
         report(
            studio
               .font
               .change(&view::Part::Dropdown(font_picker(state))),
         );
         if let Some(fresh) = details(state) {
            studio.details.take(&studio.detail);
            studio.details.put(&fresh, None);
            studio.detail = fresh;
         }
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
      state.on = !state.design.changes_nothing();
      follow_area(state);
   });
   refresh(true);
   draw_soon().await;
}

fn input(tag: u32, initial: &str, placeholder: &str) -> Option<Node> {
   Node::new(
      tag,
      &view::Part::Input(Input {
         text:       initial.to_owned(),
         hint:       placeholder.to_owned(),
         look:       InputLook::Normal,
         many_lines: false,
      }),
   )
   .ok()
}

fn labelled(parent: &Node, label: &str, control: &Node) {
   let Some(group) = build::column(0, Gap::Tiny) else {
      return;
   };
   build::add(&group, build::text(label, Lettering::Label));
   group.put(control, None);
   parent.put(&group, None);
}

struct Builder {
   sliders: Vec<(u32, Node)>,
   sides:   Vec<(u32, Node)>,
}

impl Builder {
   fn slider(&mut self, state: &State, card: &Node, label: &str, tag: u32) -> Option<()> {
      let node = Node::new(tag, &view::Part::Slider(slider_for(state, tag))).ok()?;
      labelled(card, label, &node);
      self.sliders.push((tag, node));
      Some(())
   }

   fn side(&mut self, state: &State, card: &Node, label: &str, tag: u32) -> Option<()> {
      let node = Node::new(tag, &view::Part::Segments(side_for(&state.design, tag))).ok()?;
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
   let root = build::column(ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let page = build::column(0, Gap::Medium)?;

   let look = build::card(Some("Start from"), None)?;
   let start = Node::new(START_FROM, &view::Part::Dropdown(start_picker(state))).ok()?;
   look.put(&start, None);
   let quick = build::row(0, Gap::Small)?;
   build::add(&quick, build::button(UNDO, "Undo", ButtonLook::Second));
   build::add(
      &quick,
      build::button(TURN_OFF, "Turn theme off", ButtonLook::Second),
   );
   look.put(&quick, None);
   page.put(&look, None);

   let by_hand = build::card(Some("Move things by hand"), None)?;
   build::add(
      &by_hand,
      build::text(
         "Drag every area where you want it, dock it to an edge or change its size.",
         Lettering::Quiet,
      ),
   );
   let editing = build::row(0, Gap::Small)?;
   build::add(
      &editing,
      build::button(EDIT, "Edit with the mouse", ButtonLook::Main),
   );
   by_hand.put(&editing, None);
   let parts = Node::new(PART, &view::Part::Dropdown(part_picker(state.part))).ok()?;
   labelled(&by_hand, "Or change one area here", &parts);
   let details_place = build::column(0, Gap::None)?;
   let detail = details(state)?;
   details_place.put(&detail, None);
   by_hand.put(&details_place, None);
   page.put(&by_hand, None);

   let colors = build::card(Some("Colors"), None)?;
   let areas = Node::new(AREA, &view::Part::Dropdown(area_picker(state.area))).ok()?;
   labelled(&colors, "What do you want to color?", &areas);
   builder.slider(state, &colors, "Color", HUE)?;
   builder.slider(state, &colors, "Strength", SATURATION)?;
   builder.slider(state, &colors, "Brightness", LIGHTNESS)?;
   builder.slider(state, &colors, "Solid, 0 is see-through", SOLID)?;
   let hex_shown = state.design.color(state.area);
   let hex = Field::new(hex_input(hex_shown)?)?;
   labelled(&colors, "Color code, like #8b5cf6", &hex.place);
   let readable = Node::new(0, &readable_line(&state.design)).ok()?;
   colors.put(&readable, None);
   let fixing = build::row(0, Gap::Small)?;
   build::add(
      &fixing,
      build::button(FIX_TEXT, "Make text readable", ButtonLook::Second),
   );
   colors.put(&fixing, None);
   page.put(&colors, None);

   let servers = build::card(Some("Server bar"), None)?;
   builder.side(state, &servers, "Place", SERVERS_SIDE)?;
   builder.slider(
      state,
      &servers,
      "Size of the icons, 100 is Discord's own",
      ICONS,
   )?;
   builder.side(state, &servers, "Shape of the icons", SHAPE)?;
   builder.side(
      state,
      &servers,
      "Background of the Discord button",
      DISCORD_BUTTON,
   )?;
   builder.side(
      state,
      &servers,
      "Background of the plus button",
      PLUS_BUTTON,
   )?;
   builder.side(
      state,
      &servers,
      "Background of the compass button",
      COMPASS_BUTTON,
   )?;
   builder.slider(state, &servers, "Space between icons", SPACING)?;
   builder.side(state, &servers, "Where the icons sit", ALIGN)?;
   builder.side(
      state,
      &servers,
      "Search field, only at the top or bottom",
      SEARCH,
   )?;
   page.put(&servers, None);

   let places = build::card(Some("Where things go"), None)?;
   builder.side(state, &places, "Channel list", CHANNELS_SIDE)?;
   builder.side(state, &places, "Member list", MEMBERS_SIDE)?;
   builder.side(state, &places, "Your panel", PANEL_SIDE)?;
   builder.slider(
      state,
      &places,
      "Width of the channel list, 100 is your own",
      WIDTH,
   )?;
   builder.slider(state, &places, "Space between areas", GAP)?;
   builder.slider(state, &places, "Round corners of the areas", EDGES)?;
   page.put(&places, None);

   let background = build::card(Some("Pictures"), None)?;
   let pictured = Node::new(
      PICTURE_OF,
      &view::Part::Dropdown(pictured_picker(state.pictured)),
   )
   .ok()?;
   labelled(&background, "Picture for", &pictured);
   let picture = Node::new(0, &picture_line(state)).ok()?;
   background.put(&picture, None);
   let picking = build::row(0, Gap::Small)?;
   build::add(
      &picking,
      build::button(CHOOSE_PICTURE, "Choose picture", ButtonLook::Main),
   );
   build::add(
      &picking,
      build::button(REMOVE_PICTURE, "Remove picture", ButtonLook::Second),
   );
   background.put(&picking, None);
   builder.slider(state, &background, "Visibility", STRENGTH)?;
   builder.slider(state, &background, "Blur", BLUR)?;
   builder.slider(state, &background, "Zoom", ZOOM)?;
   builder.slider(state, &background, "Move left and right", ACROSS)?;
   builder.slider(state, &background, "Move up and down", DOWN)?;
   page.put(&background, None);

   let shape = build::card(Some("Buttons and font"), None)?;
   builder.slider(state, &shape, "Round corners, 100 is Discord's own", ROUND)?;
   let font = Node::new(FONT, &view::Part::Dropdown(font_picker(state))).ok()?;
   labelled(&shape, "Font, shows after you restart Discord", &font);
   page.put(&shape, None);

   let keep = build::card(Some("Save and share"), None)?;
   let name = Field::new(name_input()?)?;
   keep.put(&name.place, None);
   let saving = build::row(0, Gap::Small)?;
   build::add(&saving, build::button(SAVE, "Save", ButtonLook::Main));
   build::add(
      &saving,
      build::button(DELETE, "Delete chosen theme", ButtonLook::Danger),
   );
   keep.put(&saving, None);
   build::add(
      &keep,
      build::text(
         "A theme file holds everything, also your pictures. Send it to a friend, they open it here.",
         Lettering::Quiet,
      ),
   );
   let files = build::row(0, Gap::Small)?;
   build::add(
      &files,
      build::button(EXPORT, "Save as file", ButtonLook::Second),
   );
   build::add(
      &files,
      build::button(IMPORT, "Open a file", ButtonLook::Second),
   );
   keep.put(&files, None);
   build::add(
      &keep,
      build::text(
         "A code is short and fits in a message. It holds no pictures.",
         Lettering::Quiet,
      ),
   );
   let code = Field::new(code_input()?)?;
   keep.put(&code.place, None);
   let sharing = build::row(0, Gap::Small)?;
   build::add(
      &sharing,
      build::button(USE_CODE, "Use code", ButtonLook::Second),
   );
   build::add(
      &sharing,
      build::button(COPY, "Copy my code", ButtonLook::Second),
   );
   keep.put(&sharing, None);
   page.put(&keep, None);

   body.put(&page, None);
   root.put(&body, None);
   let dialog = Dialog {
      title:    "Theme Studio".to_owned(),
      subtitle: Some("Every change shows right away".to_owned()),
      size:     DialogSize::Side,
   };
   let mounted = screen::open_dialog(&dialog, &root, None)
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
      details: details_place,
      detail,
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
         match looks::fonts() {
            Ok(families) => state.families = families,
            Err(LookTrouble::Failed(why)) => warn("reading your fonts", &why),
            Err(LookTrouble::OtherSystem) => {},
         }
      }
   });
   match STATE.with_borrow(build) {
      Some(studio) => {
         let old = STATE.with_borrow_mut(|state| state.studio.replace(studio));
         drop(old);
      },
      None => screen::toast("Theme Studio couldn't be opened"),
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
         let preset = PRESETS.iter().find(|preset| preset.name == name)?;
         let mut design = state.design.clone();
         design.dress_like(preset);
         return Some(design);
      }
      let name = choice.strip_prefix(OWN)?;
      let saved = state.saved.iter().find(|saved| saved.name == name)?;
      Design::from_code(&saved.code)
   });
   let Some(design) = design else {
      screen::toast("That theme is no longer there");
      return;
   };
   change(|state| state.design = design).await;
}

fn save() {
   let outcome = STATE.with_borrow_mut(|state| {
      let name = state
         .name
         .trim()
         .chars()
         .take(NAME_LENGTH)
         .collect::<String>();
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
   screen::toast(&outcome);
}

fn delete() {
   let outcome = STATE.with_borrow_mut(|state| {
      let Some(name) = own_theme(state)
         .filter(|_| state.on)
         .map(|saved| saved.name.clone())
      else {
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
   screen::toast(&outcome);
}

async fn make_readable() {
   change(|state| state.design.fix_text()).await;
   let left = STATE.with_borrow(|state| state.design.hard_to_read());
   if let Some(area) = left {
      screen::toast(&format!(
         "Some areas are light and some are dark, so one text color can't fit all. Change this one: {}",
         area.label()
      ));
   }
}

fn forget_pictures() {
   let used = STATE.with_borrow(|state| {
      let saved = state
         .saved
         .iter()
         .filter_map(|saved| Design::from_code(&saved.code));
      let before = state.before.iter().map(|(design, _)| design.clone());
      saved
         .chain(before)
         .chain([state.design.clone()])
         .flat_map(|design| design.picture_files())
         .collect::<Vec<_>>()
   });
   for file in store::files() {
      if !used.contains(&file) {
         store::delete_file(&file);
      }
   }
}

async fn choose_picture() {
   match looks::pick_picture().await {
      Ok(Some(file)) => {
         change(|state| {
            let part = state.pictured;
            if state.design.picture(part).is_none() {
               state.design.let_picture_through(part);
            }
            state.design.set_picture(part, Some(Background::new(file)));
         })
         .await;
         forget_pictures();
      },
      Ok(None) => {},
      Err(LookTrouble::Failed(why)) => {
         warn("using your picture", &why);
         screen::toast("This picture couldn't be used. Try a JPG, PNG or WebP file");
      },
      Err(LookTrouble::OtherSystem) => screen::toast("Pictures only work in the desktop app"),
   }
}

async fn remove_picture() {
   if STATE.with_borrow(|state| state.design.picture(state.pictured).is_none()) {
      screen::toast("There is no picture to remove");
      return;
   }
   change(|state| state.design.set_picture(state.pictured, None)).await;
}

fn move_area(design: &mut Design, tag: u32, place: &str) {
   let moved = match tag {
      SERVERS_SIDE => Some(Part::Servers),
      CHANNELS_SIDE => Some(Part::Channels),
      MEMBERS_SIDE => Some(Part::Members),
      PANEL_SIDE => Some(Part::Panel),
      _ => None,
   };
   if let Some(part) = moved {
      design.change_piece(part, |piece| piece.position = Position::Usual);
   }
   match tag {
      SERVERS_SIDE => {
         if let Some(place) = Spot::from_key(place) {
            design.servers.place = place;
         }
      },
      SHAPE => design.servers.round = place == ROUND_ICONS,
      ALIGN => design.servers.centered = place == MIDDLE,
      SEARCH => design.servers.search = place == WITH_SEARCH,
      DISCORD_BUTTON | PLUS_BUTTON | COMPASS_BUTTON => {
         design
            .servers
            .set_bare(button_of(tag), place == WITHOUT_BACKGROUND);
      },
      CHANNELS_SIDE => design.channels_right = place == RIGHT,
      MEMBERS_SIDE => design.members_left = place == LEFT,
      _ => design.panel_on_top = place == TOP,
   }
}

const fn first_spot(part: Part) -> [f32; 4] {
   match part {
      Part::Servers => [25.0, 88.0, 50.0, 9.0],
      Part::Channels | Part::Members => [4.0, 12.0, 20.0, 70.0],
      Part::Chat => [25.0, 10.0, 50.0, 75.0],
      Part::Panel => [38.0, 88.0, 24.0, 8.0],
      Part::TitleBar => [0.0, 0.0, 100.0, 4.0],
      Part::MessageBox => [30.0, 85.0, 40.0, 8.0],
   }
}

fn place_part(piece: &mut Piece, choice: &str) {
   if let Some(edge) = choice.strip_prefix(DOCK).and_then(Spot::from_key) {
      let (hold, size, length) = match piece.position {
         Position::Docked {
            hold, size, length, ..
         } => (hold, size, length),
         _ => (Hold::Fill, 0.0, 60.0),
      };
      piece.position = Position::Docked {
         edge,
         hold,
         size,
         length,
      };
   } else if choice == FREE {
      let [across, down, wide, tall] = first_spot(piece.part);
      piece.position = Position::Free {
         across,
         down,
         wide,
         tall,
      };
   } else {
      piece.position = Position::Usual;
   }
}

fn resize_part(piece: &mut Piece, tag: u32, value: f32) {
   if tag == PART_ROUND {
      piece.round = Some(value);
      return;
   }
   match &mut piece.position {
      Position::Usual => {},
      Position::Docked { size, length, .. } => {
         match tag {
            PART_SIZE => *size = value,
            PART_LENGTH => *length = value,
            _ => {},
         }
      },
      Position::Free {
         across,
         down,
         wide,
         tall,
      } => {
         match tag {
            PART_ACROSS => *across = value,
            PART_DOWN => *down = value,
            PART_WIDE => *wide = value,
            PART_TALL => *tall = value,
            _ => {},
         }
      },
   }
}

async fn change_part(with: impl FnOnce(&mut Piece)) {
   change(|state| state.design.change_piece(state.part, with)).await;
}

async fn edit_by_hand() {
   let pieces = STATE.with_borrow_mut(|state| {
      if state.editing {
         return None;
      }
      state.editing = true;
      Some(sent_pieces(&state.design))
   });
   let Some(pieces) = pieces else {
      return;
   };
   let studio = STATE.with_borrow_mut(|state| state.studio.take());
   drop(studio);
   let edited = looks::edit_tiles(pieces).await;
   STATE.with_borrow_mut(|state| state.editing = false);
   match edited {
      Ok(Some(pieces)) => {
         let pieces = pieces.into_iter().map(kept_piece).collect();
         change(|state| state.design.set_pieces(pieces)).await;
      },
      Ok(None) => {},
      Err(LookTrouble::OtherSystem) => {
         screen::toast("Editing with the mouse isn't possible on this system yet")
      },
      Err(LookTrouble::Failed(why)) => {
         warn("editing with the mouse", &why);
         screen::toast("The editor couldn't be opened");
      },
   }
   open();
}

fn file_name(state: &State) -> String {
   let typed = state.name.trim();
   if !typed.is_empty() {
      return typed.chars().take(NAME_LENGTH).collect();
   }
   own_theme(state).map_or_else(|| "My theme".to_owned(), |saved| saved.name.clone())
}

async fn save_file() {
   let (name, code, pictures) = STATE.with_borrow(|state| {
      (
         file_name(state),
         state.design.code_with_background(),
         state.design.picture_files(),
      )
   });
   match looks::save_design(name, code, pictures).await {
      Ok(true) => screen::toast("Saved. Send this file to a friend, they open it in Theme Studio"),
      Ok(false) => {},
      Err(LookTrouble::OtherSystem) => screen::toast("Theme files only work in the desktop app"),
      Err(LookTrouble::Failed(why)) => {
         warn("saving a theme file", &why);
         screen::toast(&why);
      },
   }
}

async fn open_file() {
   let found = match looks::open_design().await {
      Ok(Some(found)) => found,
      Ok(None) => return,
      Err(LookTrouble::OtherSystem) => {
         screen::toast("Theme files only work in the desktop app");
         return;
      },
      Err(LookTrouble::Failed(why)) => {
         warn("opening a theme file", &why);
         screen::toast(&why);
         return;
      },
   };
   match Design::from_code(&found.design) {
      Some(mut design) => {
         design.rename_pictures(&found.pictures);
         change(|state| state.design = design).await;
         screen::toast("Theme opened. Type a name and press Save to keep it");
      },
      None => {
         screen::toast("This file holds no theme that works here. Is your Velacord up to date?")
      },
   }
   forget_pictures();
}

async fn use_code() {
   let design = STATE.with_borrow(|state| {
      let mut design = Design::from_code(&state.code)?;
      design.keep_pictures_of(&state.design);
      Some(design)
   });
   let Some(design) = design else {
      screen::toast("That is not a Theme Studio code");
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
   screen::toast("Theme code used");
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
      screen::toast("Nothing to undo yet");
      return;
   }
   refresh(true);
   draw_soon().await;
}

fn turn_off() {
   let was_on = STATE.with_borrow_mut(|state| {
      let was_on = state.on;
      if was_on {
         state.before = Some((std::mem::replace(&mut state.design, Design::stock()), true));
         state.sliding = None;
         follow_area(state);
      }
      state.on = false;
      was_on
   });
   refresh(true);
   draw();
   store_current();
   screen::toast(if was_on {
      "Theme turned off"
   } else {
      "No theme is on"
   });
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
      match tag {
         HUE => state.sliders.hue = value,
         SATURATION => state.sliders.saturation = value,
         LIGHTNESS => state.sliders.lightness = value,
         SOLID => state.design.set_solid(state.area, value),
         ROUND => state.design.set_round(value),
         GAP => state.design.set_gap(value),
         EDGES => state.design.set_edges(value),
         WIDTH => state.design.set_width(value),
         ICONS => state.design.servers.set_icons(value),
         SPACING => state.design.servers.set_spacing(value),
         PART_SIZE | PART_LENGTH | PART_ACROSS | PART_DOWN | PART_WIDE | PART_TALL | PART_ROUND => {
            state
               .design
               .change_piece(state.part, |piece| resize_part(piece, tag, value));
         },
         _ => {
            if let Some(mut picture) = state.design.picture(state.pictured) {
               picture.set(tag, value);
               state.design.set_picture(state.pictured, Some(picture));
            }
         },
      }
      if matches!(tag, HUE | SATURATION | LIGHTNESS) {
         state
            .design
            .set_color(state.area, color::from_hsl(state.sliders));
      }
      state.on = !state.design.changes_nothing();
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
   description: "Make your own Discord theme: colors, pictures, font, and every area where you want it. Every change shows right away, also with /theme",
   warning: "Saves your themes and a copy of your pictures on this PC and sends nothing. A theme file you save to share holds your pictures too. Turn off other theme and font plugins first, the last one that changes something wins",
   version: "0.3.1",
   author: "Velacord",
)]
impl Plugin for ThemeStudio {
   async fn start() -> Result<(), String> {
      options::show(&[OptionRow {
         key:     OPEN_KEY.to_owned(),
         title:   "Open Theme Studio".to_owned(),
         about:   Some("Change colors, pictures, font and where things go".to_owned()),
         control: Control::Button(None),
      }]);
      let command = commands::add(COMMAND, "theme", "Open Theme Studio", None, &Form::Words)
         .inspect_err(|err| warn("adding /theme", err.name()))
         .ok();
      let current = store::load::<String>(CURRENT_KEY).and_then(|code| Design::from_code(&code));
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

   async fn pressed(key: String) {
      if key == OPEN_KEY {
         open();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: velacord_sdk::Spot) {
      match (tag, event) {
         (ROOT, Touch::Closed) => {
            let studio = STATE.with_borrow_mut(|state| state.studio.take());
            drop(studio);
         },
         (START_FROM, Touch::Typed(choice)) => start_from(choice).await,
         (AREA, Touch::Typed(key)) => {
            if let Some(area) = Area::from_key(&key) {
               STATE.with_borrow_mut(|state| {
                  state.area = area;
                  follow_area(state);
               });
               refresh(true);
            }
         },
         (
            HUE | SATURATION | LIGHTNESS | SOLID | ROUND | GAP | EDGES | WIDTH | ICONS | SPACING
            | STRENGTH | BLUR | ZOOM | ACROSS | DOWN | PART_SIZE | PART_LENGTH | PART_ACROSS
            | PART_DOWN | PART_WIDE | PART_TALL | PART_ROUND,
            Touch::Typed(value),
         ) => slide(tag, &value).await,
         (
            SERVERS_SIDE | SHAPE | DISCORD_BUTTON | PLUS_BUTTON | COMPASS_BUTTON | ALIGN | SEARCH
            | CHANNELS_SIDE | MEMBERS_SIDE | PANEL_SIDE,
            Touch::Typed(place),
         ) => {
            if STATE
               .with_borrow(|state| side_for(&state.design, tag).chosen.as_ref() != Some(&place))
            {
               change(|state| move_area(&mut state.design, tag, &place)).await;
            }
         },
         (EDIT, Touch::Pressed) => edit_by_hand().await,
         (EXPORT, Touch::Pressed) => save_file().await,
         (IMPORT, Touch::Pressed) => open_file().await,
         (PART, Touch::Typed(key)) => {
            if let Some(part) = Part::from_key(&key) {
               STATE.with_borrow_mut(|state| state.part = part);
               refresh(true);
            }
         },
         (PICTURE_OF, Touch::Typed(key)) => {
            STATE.with_borrow_mut(|state| state.pictured = Part::from_key(&key));
            refresh(true);
         },
         (PART_PLACE, Touch::Typed(choice)) => {
            change_part(|piece| place_part(piece, &choice)).await;
         },
         (PART_SHOWN, Touch::Typed(choice)) => {
            change_part(|piece| piece.hidden = choice == HIDDEN).await;
         },
         (PART_HOLD, Touch::Typed(choice)) => {
            change_part(|piece| {
               if let (Position::Docked { hold, .. }, Some(wanted)) =
                  (&mut piece.position, Hold::from_key(&choice))
               {
                  *hold = wanted;
               }
            })
            .await;
         },
         (PART_RESET, Touch::Pressed) => {
            change_part(|piece| {
               piece.position = Position::Usual;
               piece.hidden = false;
               piece.round = None;
            })
            .await;
         },
         (FONT, Touch::Typed(font)) => {
            change(|state| {
               state.design.font = if font == DISCORD_FONT {
                  String::new()
               } else {
                  font
               };
            })
            .await;
         },
         (CHOOSE_PICTURE, Touch::Pressed) => choose_picture().await,
         (REMOVE_PICTURE, Touch::Pressed) => remove_picture().await,
         (HEX, Touch::Typed(text) | Touch::Entered(text)) => {
            if let Some(color) = color::parse(&text) {
               type_color(color).await;
            }
         },
         (NAME, Touch::Typed(text)) => STATE.with_borrow_mut(|state| state.name = text),
         (CODE, Touch::Typed(text)) => STATE.with_borrow_mut(|state| state.code = text),
         (NAME, Touch::Entered(text)) => {
            STATE.with_borrow_mut(|state| state.name = text);
            save();
         },
         (CODE, Touch::Entered(text)) => {
            STATE.with_borrow_mut(|state| state.code = text);
            use_code().await;
         },
         (FIX_TEXT, Touch::Pressed) => make_readable().await,
         (UNDO, Touch::Pressed) => undo().await,
         (SAVE, Touch::Pressed) => save(),
         (DELETE, Touch::Pressed) => delete(),
         (USE_CODE, Touch::Pressed) => use_code().await,
         (COPY, Touch::Pressed) => {
            screen::copy(&STATE.with_borrow(|state| state.design.code()));
            screen::toast("Copied your theme code");
         },
         (TURN_OFF, Touch::Pressed) => turn_off(),
         _ => {},
      }
   }
}
