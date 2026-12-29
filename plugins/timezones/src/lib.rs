use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use velacord_sdk::{
   Icon,
   Spot,
   Trouble,
   app,
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   store,
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Stack,
      Touch,
      Words,
   },
};

const ZONES_KEY: &str = "zones";
const DAY_MS: u64 = 86_400_000;
const MINUTE_MS: u64 = 60_000;
const MUTED: u32 = 0xff94_9ba4;
const EXTRA_OFFSETS: [i32; 4] = [-570, 345, 525, 765];

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "twenty_four_hours",
      title = "24-hour clock",
      about = "Show times like 18:30 instead of 6:30 PM",
      usual = true
   )]
   twenty_four_hours: bool,
   #[option(
      key = "message_headers",
      title = "Show in messages",
      about = "Show each person's local time next to their name in chat",
      usual = true
   )]
   message_headers:   bool,
   #[option(
      key = "profiles",
      title = "Show in profiles",
      about = "Show each person's local time in their profile",
      usual = true
   )]
   profiles:          bool,
   #[option(
      key = "show_own",
      title = "Show my own time",
      about = "Also show your own local time, taken from this computer",
      usual = false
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
   header:  Option<Marker>,
   profile: Option<Marker>,
   menu:    Option<Entry>,
   zones:   BTreeMap<String, f64>,
}

struct Editing {
   _mounted: Shown,
   user:     u64,
   picked:   i32,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static EDITING: RefCell<Option<Editing>> = const { RefCell::new(None) };
}

fn load_zones() -> BTreeMap<String, f64> {
   store::load::<BTreeMap<String, f64>>(ZONES_KEY).unwrap_or_default()
}

fn save_zones(zones: &BTreeMap<String, f64>) -> bool {
   match store::save(ZONES_KEY, zones) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("saving time zones: {err:?}"));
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
   app::utc_offset(at).unwrap_or(0) / 60
}

fn offset_for(user: u64, show_own: bool) -> Option<i32> {
   stored_offset(user)
      .or_else(|| (show_own && app::me() == Some(user)).then(|| my_offset(app::clock())))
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

fn rendered(text: String) -> Drawing {
   Drawing {
      pieces: vec![Piece {
         text,
         color: Some(MUTED),
         symbols: Vec::new(),
      }],
      wash:   None,
   }
}

fn render_for(tag: Hook, user: u64) -> Option<Drawing> {
   let options = Options::load();
   let minutes = offset_for(user, options.show_own)?;
   let current = app::clock();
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
      match marks::add(Hook::Header, Place::AuthorName, 0) {
         Ok(decorator) => state.header = Some(decorator),
         Err(err) => app::note(&format!("no times in messages: {}", err.name())),
      }
   } else if !options.message_headers {
      state.header = None;
   }
   if options.profiles && state.profile.is_none() {
      match marks::add_section(Hook::Profile, "Local time", 0) {
         Ok(decorator) => state.profile = Some(decorator),
         Err(err) => app::note(&format!("no times in profiles: {}", err.name())),
      }
   } else if !options.profiles {
      state.profile = None;
   }
}

fn refresh(user: Option<u64>) {
   STATE.with_borrow(|state| {
      for decorator in [&state.header, &state.profile].into_iter().flatten() {
         decorator.refresh(user);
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

fn zone_select(picked: i32) -> Pick {
   let current = app::clock();
   Pick {
      offers: offsets()
         .into_iter()
         .map(|minutes| {
            Offer {
               value: minutes.to_string(),
               label: format!(
                  "{} (now {})",
                  offset_label(minutes),
                  clock(shift(current, minutes), true)
               ),
            }
         })
         .collect(),
      chosen: Some(picked.to_string()),
   }
}

fn part(component: &Part) -> Result<Node, Trouble> {
   Node::new(Hook::Dialog.into(), component)
}

const fn stack(align: Align) -> Stack {
   Stack {
      gap: Gap::Small,
      align,
      wraps: false,
   }
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   Node::new(
      tag.into(),
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     style,
         active:   false,
         disabled: false,
      }),
   )
}

fn open_editor(user: u64) -> Result<(), Trouble> {
   let stored = stored_offset(user);
   let picked = stored.unwrap_or_else(|| my_offset(app::clock()));
   let hint = part(&Part::Words(Words {
      text:      "Pick the time zone this person lives in. It is only saved on this computer."
         .to_owned(),
      lettering: Lettering::Quiet,
      color:     None,
   }))?;
   let zones = Node::new(Hook::Pick.into(), &Part::Dropdown(zone_select(picked)))?;
   let root = part(&Part::Column(stack(Align::Stretch)))?;
   root.put(&hint, None);
   root.put(&zones, None);
   let footer = part(&Part::Row(stack(Align::Middle)))?;
   if stored.is_some() {
      footer.put(
         &button(Hook::Remove, "Remove time zone", ButtonLook::Danger)?,
         None,
      );
   }
   footer.put(&button(Hook::Cancel, "Cancel", ButtonLook::Second)?, None);
   footer.put(
      &button(Hook::Save, "Save time zone", ButtonLook::Main)?,
      None,
   );
   let mounted = screen::open_dialog(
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
   options: Options,
   tags: Hook,
   description: "Shows people's local time in chat and in their profile once you set their time zone",
   warning: "Saves the time zones you set for people, with their user IDs, on this PC",
   version: "1.1.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Timezones {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      let menu = menus::add(Hook::Menu, On::Person, &Row {
         face:       Choice {
            label:  "Set time zone".to_owned(),
            icon:   Some(Icon::Named("Clock".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      })?;
      STATE.with_borrow_mut(|state| {
         state.zones = load_zones();
         state.menu = Some(menu);
         place_decorators(state, &options);
      });
      app::later(0u32, 0);
      Ok(())
   }

   async fn later(_tag: Hook, _id: u64) {
      loop {
         let wait = MINUTE_MS - app::clock() % MINUTE_MS + 50;
         app::sleep(u32::try_from(wait).unwrap_or(60_000)).await;
         refresh(None);
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| place_decorators(state, &options));
      refresh(None);
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      render_for(tag, id)
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      if open_editor(id).is_err() {
         screen::toast("Couldn't open the time zone picker");
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Pick, Touch::Typed(value)) => {
            if let Ok(minutes) = value.parse::<i32>() {
               EDITING.with_borrow_mut(|editing| {
                  if let Some(editing) = editing {
                     editing.picked = minutes;
                  }
               });
            }
         },
         (Hook::Save, Touch::Pressed) => {
            let Some((user, picked)) = EDITING.take().map(|editing| (editing.user, editing.picked))
            else {
               return;
            };
            if change_zone(user, Some(picked)) {
               screen::toast(&format!("Time zone saved: {}", offset_label(picked)));
            } else {
               screen::toast("Couldn't save the time zone");
            }
         },
         (Hook::Remove, Touch::Pressed) => {
            let Some(user) = EDITING.take().map(|editing| editing.user) else {
               return;
            };
            if change_zone(user, None) {
               screen::toast("Time zone removed");
            } else {
               screen::toast("Couldn't remove the time zone");
            }
         },
         (Hook::Cancel, Touch::Pressed) | (Hook::Dialog, Touch::Closed) => {
            EDITING.set(None);
         },
         _ => {},
      }
   }
}
