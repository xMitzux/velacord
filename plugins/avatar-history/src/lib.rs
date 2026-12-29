use velacord_sdk::{
   ToJson as _,
   build,
};
mod clock;
mod names;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      BTreeMap,
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   app,
   data,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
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
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Picture,
      Scroll,
      Touch,
   },
};

const CURRENT_KEY: &str = "current";
const PAST_PREFIX: &str = "p";
const PEOPLE_LIMIT: usize = 20_000;
const PAST_LIMIT: usize = 8;
const SAVE_DELAY_MS: u32 = 30_000;
const SEED_DELAY_MS: u32 = 15_000;
const PICTURE_SIZE: u32 = 128;

const HOOK_USERS: u32 = 1;
const HOOK_SAVE: u32 = 2;
const HOOK_SEED: u32 = 3;
const MENU: u32 = 4;
const DIALOG_ROOT: u32 = 10;
const COPY_LINKS: u32 = 1000;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Past {
   #[json(name = "h", usual)]
   hash:  String,
   #[json(name = "u", usual)]
   until: u64,
}

struct Shown {
   _mounted: screen::Shown,
   links:    Vec<String>,
}

#[derive(Default)]
struct State {
   current: HashMap<u64, String>,
   past:    HashMap<u64, Vec<Past>>,
   having:  HashSet<u64>,
   _hooks:  Vec<Listener>,
   _menu:   Option<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static DIALOG: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn past_key(user: u64) -> String {
   format!("{PAST_PREFIX}{user}")
}

fn load_current() -> HashMap<u64, String> {
   store::load::<BTreeMap<String, String>>(CURRENT_KEY)
      .unwrap_or_default()
      .into_iter()
      .filter_map(|(id, hash)| Some((id.parse().ok()?, hash)))
      .collect()
}

fn having_past() -> HashSet<u64> {
   store::keys()
      .iter()
      .filter_map(|key| key.strip_prefix(PAST_PREFIX)?.parse().ok())
      .collect()
}

fn past_of(user: u64) -> Vec<Past> {
   if let Some(list) = STATE.with_borrow(|state| state.past.get(&user).cloned()) {
      return list;
   }
   let list = store::load::<Vec<Past>>(&past_key(user)).unwrap_or_default();
   STATE.with_borrow_mut(|state| state.past.insert(user, list.clone()));
   list
}

fn save_soon() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_current() {
   let json = STATE.with_borrow(|state| {
      state
         .current
         .iter()
         .map(|(id, hash)| (id.to_string(), hash.clone()))
         .collect::<BTreeMap<_, _>>()
         .to_json()
   });
   if let Err(err) = store::write(CURRENT_KEY, &json) {
      app::warn(&format!("avatar-history: saving failed: {}", err.name()));
   }
}

fn define_settings() {
   options::show(&[OptionRow {
      key:     "forget".to_owned(),
      title:   "Forget all past avatars".to_owned(),
      about:   Some("Deletes every avatar saved on this device".to_owned()),
      control: Control::Button(None),
   }]);
}

fn note(user: u64, hash: String) {
   if Some(user) == app::me() {
      return;
   }
   let before = STATE.with_borrow(|state| state.current.get(&user).cloned());
   match before {
      Some(before) if before == hash => {},
      Some(before) => {
         let mut list = past_of(user);
         list.retain(|past| past.hash != before && past.hash != hash);
         list.insert(0, Past {
            hash:  before,
            until: app::clock(),
         });
         list.truncate(PAST_LIMIT);
         if let Err(err) = store::save(&past_key(user), &list) {
            app::warn(&format!("avatar-history: saving failed: {}", err.name()));
         }
         STATE.with_borrow_mut(|state| {
            state.past.insert(user, list);
            state.having.insert(user);
            state.current.insert(user, hash);
         });
         save_soon();
      },
      None => {
         let added = STATE.with_borrow_mut(|state| {
            if state.current.len() >= PEOPLE_LIMIT {
               return false;
            }
            state.current.insert(user, hash);
            true
         });
         if added {
            save_soon();
         }
      },
   }
}

fn read_user(user: &Tree) {
   if user.sort() != data::Kind::Object {
      return;
   }
   let Some(id) = user.id("id") else {
      return;
   };
   let Some(avatar) = user.at("avatar") else {
      return;
   };
   let hash = match avatar.sort() {
      data::Kind::Nothing => String::new(),
      data::Kind::Text => avatar.as_text().unwrap_or_default(),
      _ => return,
   };
   note(id, hash);
}

fn read_payload(json: &Tree) {
   for key in ["author", "user"] {
      if let Some(user) = json.field(key) {
         read_user(&user);
      }
   }
   if let Some(member) = json
      .at("member")
      .filter(|member| member.sort() == data::Kind::Object)
      && let Some(user) = member.at("user")
   {
      read_user(&user);
   }
   if let Some(mentions) = json
      .at("mentions")
      .filter(|list| list.sort() == data::Kind::List)
   {
      for user in mentions.items() {
         read_user(&user);
      }
   }
}

async fn seed_from_cache() {
   if STATE.with_borrow(|state| !state.current.is_empty()) {
      return;
   }
   let rows = names::rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.avatar') FROM users LIMIT 20000",
      Vec::new(),
   )
   .await;
   let me = app::me();
   let added = STATE.with_borrow_mut(|state| {
      let mut added = 0usize;
      for row in rows {
         let Some(id) = names::cell_text(row.first()).and_then(|key| key.parse::<u64>().ok())
         else {
            continue;
         };
         if Some(id) == me || state.current.len() >= PEOPLE_LIMIT {
            continue;
         }
         let hash = names::cell_text(row.get(1)).unwrap_or_default();
         state.current.entry(id).or_insert_with(|| {
            added += 1;
            hash
         });
      }
      added
   });
   if added > 0 {
      save_current();
   }
}

fn picture_url(user: u64, hash: &str) -> String {
   if hash.is_empty() {
      return format!(
         "https://cdn.discordapp.com/embed/avatars/{}.png",
         (user >> 22) % 6
      );
   }
   let ending = if hash.starts_with("a_") { "gif" } else { "png" };
   format!("https://cdn.discordapp.com/avatars/{user}/{hash}.{ending}?size={PICTURE_SIZE}")
}

const VIOLET: u32 = 0x7C_5CF6;

fn picture(url: &str) -> Option<Node> {
   Node::new(
      0,
      &Part::Picture(Picture {
         url:    url.to_owned(),
         width:  PICTURE_SIZE,
         height: PICTURE_SIZE,
      }),
   )
   .ok()
}

fn grid() -> Option<Node> {
   Node::new(
      0,
      &Part::Scroll(Scroll {
         tallest: Some(480),
         columns: 2,
      }),
   )
   .ok()
}

async fn show_past(user: u64) {
   let list = past_of(user);
   if list.is_empty() {
      screen::toast("No past avatars saved for this person yet");
      return;
   }
   let name = names::user_name(user).await;
   let links = list
      .iter()
      .map(|past| picture_url(user, &past.hash))
      .collect::<Vec<_>>();
   let opened = (|| {
      let root = build::column(DIALOG_ROOT, Gap::Medium)?;
      let summary = build::card(None, Some(VIOLET))?;
      let tiles = build::row(0, Gap::Small)?;
      let count = list.len().to_string();
      build::add(
         &tiles,
         build::stat("Saved avatars", &count, Some("newest first"), Some(VIOLET)),
      );
      summary.put(&tiles, None);
      build::add(
         &summary,
         build::text(
            "Avatars this person used before, newest first. Discord may remove very old pictures.",
            Lettering::Quiet,
         ),
      );
      root.put(&summary, None);
      let pictures = grid()?;
      for (index, (past, link)) in (0u32..).zip(list.iter().zip(&links)) {
         let cell = build::card(None, None)?;
         build::add(&cell, picture(link));
         build::add(&cell, build::text("Used until", Lettering::Quiet));
         build::add(
            &cell,
            build::text(&clock::stamp(past.until), Lettering::Label),
         );
         build::add(
            &cell,
            build::button(COPY_LINKS + index, "Copy link", ButtonLook::Second),
         );
         pictures.put(&cell, None);
      }
      root.put(&pictures, None);
      screen::open_dialog(
         &Dialog {
            title:    "Past avatars".to_owned(),
            subtitle: name,
            size:     DialogSize::Medium,
         },
         &root,
         None,
      )
      .ok()
   })();
   match opened {
      Some(mounted) => {
         DIALOG.set(Some(Shown {
            _mounted: mounted,
            links,
         }));
      },
      None => screen::toast("Couldn't show past avatars"),
   }
}

async fn forget_all() {
   let picked = screen::ask(
      Some("Forget all past avatars?".to_owned()),
      Some("This deletes every avatar saved on this device.".to_owned()),
      screen::risky_or_cancel("Forget"),
   )
   .await;
   if picked != Some(0) {
      screen::toast("Nothing was deleted");
      return;
   }
   for key in store::keys() {
      store::forget(&key);
   }
   STATE.with_borrow_mut(|state| {
      state.current.clear();
      state.past.clear();
      state.having.clear();
   });
   screen::toast("All past avatars deleted");
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Past avatars".to_owned(),
         icon:   Some(Icon::Named("Images".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   }
}

struct AvatarHistory;

#[velacord_sdk::plugin(
   description: "Remembers the avatars people used before and shows them from the Past avatars row when you right-click someone",
   warning: "Saves the user ID and avatar ID of up to 20,000 people you come across on this PC",
   version: "1.1.2",
   author: "Velacord",
)]
impl Plugin for AvatarHistory {
   async fn start() -> Result<(), String> {
      define_settings();
      let all = Only::ALL;
      let hooks = [
         events::Event::MessageCreate.name(),
         events::Event::GuildMemberUpdate.name(),
         events::Event::RelationshipAdd.name(),
         events::Event::RelationshipUpdate.name(),
         "PRESENCE_UPDATE",
      ]
      .into_iter()
      .filter_map(|event| {
         events::listen(HOOK_USERS, event, all)
            .inspect_err(|err| app::note(&format!("avatar-history: no {event}: {err:?}")))
            .ok()
      })
      .collect::<Vec<_>>();
      if hooks.is_empty() {
         return Err("no events to learn avatars from".to_owned());
      }
      let menu = menus::add(MENU, On::Person, &menu_row())
         .map_err(|err| format!("no user menu row: {}", err.name()))?;
      let current = load_current();
      let having = having_past();
      STATE.with_borrow_mut(|state| {
         state.current = current;
         state.having = having;
         state._hooks = hooks;
         state._menu = Some(menu);
      });
      app::later(HOOK_SEED, 0);
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      read_payload(payload);
   }

   async fn later(tag: u32, _id: u64) {
      match tag {
         HOOK_SAVE => {
            app::sleep(SAVE_DELAY_MS).await;
            SAVING.set(false);
            save_current();
         },
         HOOK_SEED => {
            app::sleep(SEED_DELAY_MS).await;
            seed_from_cache().await;
         },
         _ => {},
      }
   }

   async fn pressed(key: String) {
      if key == "forget" {
         forget_all().await;
      }
   }

   async fn changed(_key: String, _value: options::Value) {}

   fn row_fits(_tag: u32, target: On, id: u64) -> bool {
      target == On::Person && STATE.with_borrow(|state| state.having.contains(&id))
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      show_past(id).await;
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (DIALOG_ROOT, Touch::Closed) => DIALOG.set(None),
         (tag, Touch::Pressed) if tag >= COPY_LINKS => {
            let link = DIALOG.with_borrow(|shown| {
               shown
                  .as_ref()?
                  .links
                  .get(usize::try_from(tag - COPY_LINKS).ok()?)
                  .cloned()
            });
            if let Some(link) = link {
               screen::copy(&link);
               screen::toast("Copied avatar link");
            }
         },
         _ => {},
      }
   }
}
