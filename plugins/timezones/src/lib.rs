use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   host::{
      current_user,
      defer,
      local_offset,
      now,
      sleep,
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
      Align,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Piece,
      Rendered,
      Select,
      SelectEntry,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      add_menu_action,
      add_profile_section,
      decorate,
      open_dialog,
      toast,
   },
};
use velacord_sdk::Decoration;

const ZONES_KEY: &str = "zones";
const DAY_MS: u64 = 86_400_000;
const MINUTE_MS: u64 = 60_000;
const MUTED: u32 = 0xff94_9ba4;
const EXTRA_OFFSETS: [i32; 4] = [-570, 345, 525, 765];

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "twenty_four_hours",
      title = "24-hour clock",
      description = "Show times like 18:30 instead of 6:30 PM",
      default = true
   )]
   twenty_four_hours: bool,
   #[setting(
      key = "message_headers",
      title = "Show in messages",
      description = "Show each person's local time next to their name in chat",
      default = true
   )]
   message_headers:   bool,
   #[setting(
      key = "profiles",
      title = "Show in profiles",
      description = "Show each person's local time in their profile",
      default = true
   )]
   profiles:          bool,
   #[setting(
      key = "show_own",
      title = "Show my own time",
      description = "Also show your own local time, taken from this computer",
      default = false
   )]
   show_own:          bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Header,
   Profile,
   Menu,
   Dialog,
   Pick,
   Save,
   Remove,
   Cancel,
}

#[derive(Default)]
struct State {
   header:  Option<Decorator>,
   profile: Option<Decorator>,
   menu:    Option<Action>,
   zones:   BTreeMap<String, f64>,
}

struct Editing {
   _mounted: Mounted,
   user:     u64,
   picked:   i32,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static EDITING: RefCell<Option<Editing>> = const { RefCell::new(None) };
}

fn load_zones() -> BTreeMap<String, f64> {
   storage::get(ZONES_KEY)
      .and_then(|text| BTreeMap::<String, f64>::parse(&text))
      .unwrap_or_default()
}

fn save_zones(zones: &BTreeMap<String, f64>) -> bool {
   match storage::set(ZONES_KEY, &zones.to_json()) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("saving time zones: {err:?}"));
         false
      },
   }
}

#[expect(clippy::cast_possible_truncation, reason = "offsets are whole minutes")]
fn stored_offset(user: u64) -> Option<i32> {
   STATE.with_borrow(|state| {
      state
         .zones
         .get(&user.to_string())
         .filter(|minutes| minutes.is_finite())
         .map(|minutes| minutes.round() as i32)
   })
}

fn my_offset(at: u64) -> i32 {
   local_offset(at).unwrap_or(0) / 60
}

fn offset_for(user: u64, show_own: bool) -> Option<i32> {
   stored_offset(user).or_else(|| (show_own && current_user() == Some(user)).then(|| my_offset(now())))
}

fn shift(at: u64, minutes: i32) -> u64 {
   at.saturating_add_signed(i64::from(minutes) * 60_000)
}

fn offset_label(minutes: i32) -> String {
   if minutes == 0 {
      return "UTC".to_owned();
   }
   let sign = if minutes < 0 { '-' } else { '+' };
   let absolute = minutes.unsigned_abs();
   if absolute % 60 == 0 {
      format!("UTC{sign}{}", absolute / 60)
   } else {
      format!("UTC{sign}{}:{:02}", absolute / 60, absolute % 60)
   }
}

fn clock(at: u64, twenty_four_hours: bool) -> String {
   let minutes = (at % DAY_MS) / MINUTE_MS;
   let (hour, minute) = (minutes / 60, minutes % 60);
   if twenty_four_hours {
      return format!("{hour:02}:{minute:02}");
   }
   let suffix = if hour < 12 { "AM" } else { "PM" };
   let twelve = match hour % 12 {
      0 => 12,
      other => other,
   };
   format!("{twelve}:{minute:02} {suffix}")
}

fn day_word(their_local: u64, my_local: u64) -> &'static str {
   let (theirs, mine) = (their_local / DAY_MS, my_local / DAY_MS);
   if theirs > mine {
      "tomorrow, "
   } else if theirs < mine {
      "yesterday, "
   } else {
      ""
   }
}

fn rendered(text: String) -> Rendered {
   Rendered {
      pieces: vec![Piece {
         text,
         color: Some(MUTED),
         icons: Vec::new(),
      }],
      tint:   None,
   }
}

fn render_for(tag: Hook, user: u64) -> Option<Rendered> {
   let options = Options::load();
   let minutes = offset_for(user, options.show_own)?;
   let current = now();
   let theirs = shift(current, minutes);
   let time = clock(theirs, options.twenty_four_hours);
   match tag {
      Hook::Header => Some(rendered(format!("{time} their time"))),
      Hook::Profile => {
         let mine = shift(current, my_offset(current));
         Some(rendered(format!(
            "{}{time} ({})",
            day_word(theirs, mine),
            offset_label(minutes)
         )))
      },
      _ => None,
   }
}

fn place_decorators(state: &mut State, options: &Options) {
   if options.message_headers && state.header.is_none() {
      match decorate(Hook::Header.into(), Decoration::AuthorName.name(), 0) {
         Ok(decorator) => state.header = Some(decorator),
         Err(err) => write(Level::Info, &format!("no times in messages: {}", err.name())),
      }
   } else if !options.message_headers {
      state.header = None;
   }
   if options.profiles && state.profile.is_none() {
      match add_profile_section(Hook::Profile.into(), "Local time", 0) {
         Ok(decorator) => state.profile = Some(decorator),
         Err(err) => write(Level::Info, &format!("no times in profiles: {}", err.name())),
      }
   } else if !options.profiles {
      state.profile = None;
   }
}

fn refresh(user: Option<u64>) {
   STATE.with_borrow(|state| {
      for decorator in [&state.header, &state.profile].into_iter().flatten() {
         decorator.invalidate(user);
      }
   });
}

fn offsets() -> Vec<i32> {
   let mut all = (-24..=28).map(|half| half * 30).collect::<Vec<_>>();
   all.extend(EXTRA_OFFSETS);
   all.sort_unstable();
   all.dedup();
   all
}

fn zone_select(picked: i32) -> Select {
   let current = now();
   Select {
      entries:  offsets()
         .into_iter()
         .map(|minutes| {
            SelectEntry {
               value: minutes.to_string(),
               label: format!(
                  "{} (now {})",
                  offset_label(minutes),
                  clock(shift(current, minutes), true)
               ),
            }
         })
         .collect(),
      selected: Some(picked.to_string()),
   }
}

fn button(tag: Hook, label: &str, style: ButtonStyle) -> Result<Node, UiError> {
   Node::create(
      tag.into(),
      &Component::Button(Button {
         label: label.to_owned(),
         icon: None,
         style,
         active: false,
         disabled: false,
      }),
   )
}

fn open_editor(user: u64) -> Result<(), UiError> {
   let stored = stored_offset(user);
   let picked = stored.unwrap_or_else(|| my_offset(now()));
   let stack = |gap| {
      Stack {
         gap,
         align: Align::Stretch,
         wrap: false,
      }
   };
   let root = Node::create(Hook::Dialog.into(), &Component::Column(stack(Space::Sm)))?;
   root.insert(
      &Node::create(
         Hook::Dialog.into(),
         &Component::Text(Text {
            value: "Pick the time zone this person lives in. It is only saved on this computer."
               .to_owned(),
            style: TextStyle::Muted,
            color: None,
         }),
      )?,
      None,
   );
   root.insert(&Node::create_select(Hook::Pick.into(), &zone_select(picked))?, None);
   let footer = Node::create(Hook::Dialog.into(), &Component::Row(Stack {
      gap:   Space::Sm,
      align: Align::Center,
      wrap:  false,
   }))?;
   if stored.is_some() {
      footer.insert(&button(Hook::Remove, "Remove time zone", ButtonStyle::Danger)?, None);
   }
   footer.insert(&button(Hook::Cancel, "Cancel", ButtonStyle::Secondary)?, None);
   footer.insert(&button(Hook::Save, "Save time zone", ButtonStyle::Primary)?, None);
   let mounted = open_dialog(
      &Dialog {
         title:    "Set time zone".to_owned(),
         subtitle: None,
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   EDITING.set(Some(Editing {
      _mounted: mounted,
      user,
      picked,
   }));
   Ok(())
}

fn change_zone(user: u64, minutes: Option<i32>) -> bool {
   let mut zones = STATE.with_borrow(|state| state.zones.clone());
   match minutes {
      Some(minutes) => {
         zones.insert(user.to_string(), f64::from(minutes));
      },
      None => {
         zones.remove(&user.to_string());
      },
   }
   if !save_zones(&zones) {
      return false;
   }
   STATE.with_borrow_mut(|state| state.zones = zones);
   refresh(Some(user));
   true
}

struct Timezones;

#[velacord_sdk::plugin(
   settings: Options,
   tags: Hook,
   grants: [],
   description: "Shows people's local time in chat and in their profile once you set their time zone",
   warning: "Saves the time zones you set for people, with their user IDs, on this PC",
   version: "1.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Timezones {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::User, &MenuAction {
         row:         Choice {
            label:  "Set time zone".to_owned(),
            icon:   Some(Icon::Mana("Clock".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      STATE.with_borrow_mut(|state| {
         state.zones = load_zones();
         state.menu = Some(menu);
         place_decorators(state, &options);
      });
      defer(0, 0);
      Ok(())
   }

   async fn deferred(_tag: Hook, _id: u64) {
      loop {
         let wait = MINUTE_MS - now() % MINUTE_MS + 50;
         sleep(u32::try_from(wait).unwrap_or(60_000)).await;
         refresh(None);
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| place_decorators(state, &options));
      refresh(None);
   }

   fn render(tag: Hook, id: u64) -> Option<Rendered> {
      render_for(tag, id)
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if open_editor(id).is_err() {
         toast("Couldn't open the time zone picker");
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      match (tag, event) {
         (Hook::Pick, Event::Input(value)) => {
            if let Ok(minutes) = value.parse::<i32>() {
               EDITING.with_borrow_mut(|editing| {
                  if let Some(editing) = editing {
                     editing.picked = minutes;
                  }
               });
            }
         },
         (Hook::Save, Event::Press) => {
            let Some((user, picked)) = EDITING.take().map(|editing| (editing.user, editing.picked))
            else {
               return;
            };
            if change_zone(user, Some(picked)) {
               toast(&format!("Time zone saved: {}", offset_label(picked)));
            } else {
               toast("Couldn't save the time zone");
            }
         },
         (Hook::Remove, Event::Press) => {
            let Some(user) = EDITING.take().map(|editing| editing.user) else {
               return;
            };
            if change_zone(user, None) {
               toast("Time zone removed");
            } else {
               toast("Couldn't remove the time zone");
            }
         },
         (Hook::Cancel, Event::Press) | (Hook::Dialog, Event::Dismissed) => {
            EDITING.set(None);
         },
         _ => {},
      }
   }
}
