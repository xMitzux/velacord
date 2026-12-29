use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
   Verdict,
   app,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
      Slot,
   },
   store,
   view::{
      self,
      Align,
      Button,
      ButtonLook,
      Check,
      Gap,
      Node,
      Part,
      Stack,
   },
   wire::{
      self,
      Op,
      State,
   },
};

const HIDDEN_KEY: &str = "hidden";
const SHOWN_KINDS_KEY: &str = "shownKinds";
const CONSOLE: &str = "M7.5 1.5H16.5A3 3 0 0 1 19.5 4.5V19.5A3 3 0 0 1 16.5 22.5H7.5A3 3 0 0 1 4.5 19.5V4.5A3 3 0 0 1 7.5 1.5Z";
const CONSOLE_PARTS: &str = r##"<rect x="7" y="4" width="10" height="7.6" rx="1.2"/><path d="M9.2 14.4V19.2M6.8 16.8H11.6" stroke="#000" stroke-width="1.6" stroke-linecap="round"/><circle cx="15.7" cy="16.8" r="1.35"/>"##;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
   Games,
   Music,
   Videos,
   Streams,
   CustomStatus,
   Other,
}

impl Kind {
   const ALL: [Self; 6] = [
      Self::Games,
      Self::Music,
      Self::Videos,
      Self::Streams,
      Self::CustomStatus,
      Self::Other,
   ];

   const fn key(self) -> &'static str {
      match self {
         Self::Games => "games",
         Self::Music => "music",
         Self::Videos => "videos",
         Self::Streams => "streams",
         Self::CustomStatus => "customStatus",
         Self::Other => "other",
      }
   }

   const fn label(self) -> &'static str {
      match self {
         Self::Games => "Games",
         Self::Music => "Music, like Spotify",
         Self::Videos => "Videos, like YouTube",
         Self::Streams => "Streams, like Twitch",
         Self::CustomStatus => "Custom status (Discord may clear it, set it again after)",
         Self::Other => "Everything else",
      }
   }

   const fn hook(self) -> Hook {
      match self {
         Self::Games => Hook::Games,
         Self::Music => Hook::Music,
         Self::Videos => Hook::Videos,
         Self::Streams => Hook::Streams,
         Self::CustomStatus => Hook::CustomStatus,
         Self::Other => Hook::Other,
      }
   }

   fn of(activity: &Tree) -> Self {
      match activity.id("type") {
         None | Some(0 | 5) => Self::Games,
         Some(1) => Self::Streams,
         Some(2) => Self::Music,
         Some(3) => Self::Videos,
         Some(4) => Self::CustomStatus,
         Some(_) => Self::Other,
      }
   }
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Press,
   PresenceSend,
   Menu,
   Games,
   Music,
   Videos,
   Streams,
   CustomStatus,
   Other,
   Switch,
   Close,
}

struct Held {
   node:     Node,
   _mounted: Shown,
   _hook:    wire::Watch,
}

struct Menu {
   switch:   Node,
   _mounted: Shown,
}

thread_local! {
   static HIDDEN: Cell<bool> = const { Cell::new(false) };
   static SHOWN_KINDS: RefCell<Vec<Kind>> = const { RefCell::new(Vec::new()) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

fn stays_visible(kind: Kind) -> bool {
   SHOWN_KINDS.with_borrow(|shown| shown.contains(&kind))
}

fn crossing(width: u8) -> String {
   format!(
      r##"<path d="M21 3 3 21" stroke="#000" stroke-width="{width}" stroke-linecap="round"/>"##
   )
}

fn console_icon(crossed: bool) -> String {
   let (gap, bar) = if crossed {
      (crossing(5), crossing(2))
   } else {
      Default::default()
   };
   format!(
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><defs><mask id="parts"><rect width="24" height="24" fill="#fff"/>{CONSOLE_PARTS}{gap}</mask></defs><path mask="url(#parts)" d="{CONSOLE}"/>{bar}</svg>"##
   )
}

fn panel_button(hidden: bool) -> Part {
   let label = if hidden {
      "Activities: hidden from others"
   } else {
      "Activities: shown"
   };
   Part::Button(Button {
      label:    label.to_owned(),
      icon:     Some(Icon::Drawn(console_icon(hidden))),
      look:     ButtonLook::Symbol,
      active:   hidden,
      disabled: false,
   })
}

fn menu_button(label: &str, style: ButtonLook) -> Part {
   Part::Button(Button {
      label:    label.to_owned(),
      icon:     None,
      look:     style,
      active:   false,
      disabled: false,
   })
}

fn switch_button(hidden: bool) -> Part {
   menu_button(
      if hidden { "Show again" } else { "Hide now" },
      ButtonLook::Main,
   )
}

fn without_hidden(d: &str) -> Option<String> {
   let presence = Tree::parse(d)?;
   let all = presence.at("activities")?.items();
   let kept = all
      .iter()
      .filter(|activity| stays_visible(Kind::of(activity)))
      .map(|it| it.json(false))
      .collect::<Vec<_>>();
   if kept.len() == all.len() {
      return None;
   }
   presence
      .change("activities", &format!("[{}]", kept.join(",")))
      .then(|| presence.json(false))
}

fn send_again() -> bool {
   match wire::repeat(State::Presence) {
      Ok(()) => true,
      Err(err) => {
         app::note(&format!(
            "game-activity-toggle: presence not sent again: {}",
            err.name()
         ));
         false
      },
   }
}

fn save(key: &str, json: &str) {
   if let Err(err) = store::write(key, json) {
      app::warn(&format!(
         "game-activity-toggle: {key} not saved: {}",
         err.name()
      ));
   }
}

fn saved_kinds() -> Vec<Kind> {
   let Some(names) = store::load::<Tree>(SHOWN_KINDS_KEY).map(|list| list.items()) else {
      return vec![Kind::CustomStatus];
   };
   Kind::ALL
      .into_iter()
      .filter(|kind| {
         names
            .iter()
            .any(|name| name.as_text().as_deref() == Some(kind.key()))
      })
      .collect()
}

fn pick(kind: Kind, hide: bool) {
   let names = SHOWN_KINDS.with_borrow_mut(|shown| {
      shown.retain(|known| *known != kind);
      if !hide {
         shown.push(kind);
      }
      shown
         .iter()
         .map(|kind| format!("\"{}\"", kind.key()))
         .collect::<Vec<_>>()
   });
   save(SHOWN_KINDS_KEY, &format!("[{}]", names.join(",")));
   if HIDDEN.get() {
      send_again();
   }
}

fn redraw() {
   let hidden = HIDDEN.get();
   let panel = HELD.with_borrow(|held| {
      held
         .as_ref()
         .map(|held| held.node.change(&panel_button(hidden)))
   });
   let menu = MENU.with_borrow(|menu| {
      menu
         .as_ref()
         .map(|menu| menu.switch.change(&switch_button(hidden)))
   });
   for err in [panel, menu].into_iter().flatten().filter_map(Result::err) {
      app::warn(&format!(
         "game-activity-toggle: button not updated: {}",
         err.name()
      ));
   }
}

fn switch() {
   let hidden = !HIDDEN.get();
   HIDDEN.set(hidden);
   save(HIDDEN_KEY, if hidden { "true" } else { "false" });
   redraw();
   screen::toast(match (hidden, send_again()) {
      (true, true) => "Hidden. Others no longer see what you picked",
      (true, false) => "Hidden. It disappears for others the next time your status changes",
      (false, true) => "Others see your activities again",
      (false, false) => "Others see your activities again the next time your status changes",
   });
}

fn build_menu() -> Result<Menu, Trouble> {
   let root = Node::new(
      Hook::Menu.into(),
      &Part::Column(Stack {
         gap:   Gap::Medium,
         align: Align::Stretch,
         wraps: false,
      }),
   )?;
   for kind in Kind::ALL {
      let check = Node::new(
         kind.hook().into(),
         &Part::Checkbox(Check {
            label: kind.label().to_owned(),
            on:    !stays_visible(kind),
         }),
      )?;
      root.put(&check, None);
   }
   let footer = Node::new(
      0,
      &Part::Row(Stack {
         gap:   Gap::Small,
         align: Align::Middle,
         wraps: false,
      }),
   )?;
   let close = Node::new(
      Hook::Close.into(),
      &menu_button("Close", ButtonLook::Second),
   )?;
   footer.put(&close, None);
   let switch = Node::new(Hook::Switch.into(), &switch_button(HIDDEN.get()))?;
   footer.put(&switch, None);
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Hide activities".to_owned(),
         subtitle: Some("Pick what others should not see. You still see it yourself".to_owned()),
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   Ok(Menu {
      switch,
      _mounted: mounted,
   })
}

fn open_menu() {
   MENU.set(None);
   match build_menu() {
      Ok(menu) => MENU.set(Some(menu)),
      Err(err) => {
         app::warn(&format!(
            "game-activity-toggle: menu not opened: {}",
            err.name()
         ));
         screen::toast("Could not open the menu. Try again in a moment");
      },
   }
}

struct GameActivityToggle;

#[velacord_sdk::plugin(
   description: "Adds a small console button to your panel that hides what you do from others: games, Spotify, videos, streams or your custom status. You pick which",
   warning: "Only hides what Discord on this PC shows. Your phone or console can still show a game. Remembers on this PC what you picked and if it is hidden",
   version: "1.1.3",
   author: "Velacord",
   enabled: false,
   platform: "desktop",
   tags: Hook,
)]
impl Plugin for GameActivityToggle {
   async fn start() -> Result<(), String> {
      let hidden = store::read(HIDDEN_KEY).as_deref() == Some("true");
      HIDDEN.set(hidden);
      SHOWN_KINDS.set(saved_kinds());
      let hook = wire::follow(Hook::PresenceSend, Op::Presence)?;
      let node = Node::new(Hook::Press.into(), &panel_button(hidden))?;
      let mounted = screen::place(Slot::AccountActions, &node)?;
      HELD.set(Some(Held {
         node,
         _mounted: mounted,
         _hook: hook,
      }));
      if hidden {
         send_again();
      }
      Ok(())
   }

   fn leaving(tag: Hook, op: u32, d: String) -> Verdict {
      if tag != Hook::PresenceSend || op != Op::Presence.number() || !HIDDEN.get() {
         return Verdict::Keep;
      }
      without_hidden(&d).map_or(Verdict::Keep, Verdict::Swap)
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Press, view::Touch::Pressed) => open_menu(),
         (Hook::Switch, view::Touch::Pressed) => {
            switch();
            MENU.set(None);
         },
         (Hook::Close, view::Touch::Pressed) | (Hook::Menu, view::Touch::Closed) => MENU.set(None),
         (tag, view::Touch::Switched(hide)) => {
            if let Some(kind) = Kind::ALL.into_iter().find(|kind| kind.hook() == tag) {
               pick(kind, hide);
            }
         },
         _ => {},
      }
   }

   async fn stop() {
      if HIDDEN.replace(false) {
         send_again();
      }
   }
}
