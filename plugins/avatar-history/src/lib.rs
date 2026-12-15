mod clock;
mod kit;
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

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      Value as SettingValue,
      define,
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
      Image,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Scroll,
      Space,
      TextStyle,
      add_menu_action,
      choose,
      copy,
      open_dialog,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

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
   #[json(rename = "h", default)]
   hash:  String,
   #[json(rename = "u", default)]
   until: u64,
}

struct Shown {
   _mounted: Mounted,
   links:    Vec<String>,
}

#[derive(Default)]
struct State {
   current: HashMap<u64, String>,
   past:    HashMap<u64, Vec<Past>>,
   having:  HashSet<u64>,
   _hooks:  Vec<Subscription>,
   _menu:   Option<Action>,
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
   storage::get(CURRENT_KEY)
      .and_then(|text| BTreeMap::<String, String>::parse(&text))
      .unwrap_or_default()
      .into_iter()
      .filter_map(|(id, hash)| Some((id.parse().ok()?, hash)))
      .collect()
}

fn having_past() -> HashSet<u64> {
   storage::keys()
      .iter()
      .filter_map(|key| key.strip_prefix(PAST_PREFIX)?.parse().ok())
      .collect()
}

fn past_of(user: u64) -> Vec<Past> {
   if let Some(list) = STATE.with_borrow(|state| state.past.get(&user).cloned()) {
      return list;
   }
   let list = storage::get(&past_key(user))
      .and_then(|text| Vec::<Past>::parse(&text))
      .unwrap_or_default();
   STATE.with_borrow_mut(|state| state.past.insert(user, list.clone()));
   list
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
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
   if let Err(err) = storage::set(CURRENT_KEY, &json) {
      write(Level::Warn, &format!("avatar-history: saving failed: {}", err.name()));
   }
}

fn define_settings() {
   define(&[Spec {
      key:         "forget".to_owned(),
      title:       "Forget all past avatars".to_owned(),
      description: Some("Deletes every avatar saved on this device".to_owned()),
      kind:        Kind::Button(None),
   }]);
}

fn note(user: u64, hash: String) {
   if Some(user) == current_user() {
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
            until: now(),
         });
         list.truncate(PAST_LIMIT);
         if let Err(err) = storage::set(&past_key(user), &list.to_json()) {
            write(Level::Warn, &format!("avatar-history: saving failed: {}", err.name()));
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

fn read_user(user: &Value) {
   if user.kind() != JsonKind::Object {
      return;
   }
   let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   let Some(avatar) = user.get("avatar") else {
      return;
   };
   let hash = match avatar.kind() {
      JsonKind::Null => String::new(),
      JsonKind::Text => avatar.text().unwrap_or_default(),
      _ => return,
   };
   note(id, hash);
}

fn read_payload(json: &Value) {
   for key in ["author", "user"] {
      if let Some(user) = json.get(key) {
         read_user(&user);
      }
   }
   if let Some(member) = json.get("member").filter(|member| member.kind() == JsonKind::Object)
      && let Some(user) = member.get("user")
   {
      read_user(&user);
   }
   if let Some(mentions) = json.get("mentions").filter(|list| list.kind() == JsonKind::Array) {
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
   let me = current_user();
   let added = STATE.with_borrow_mut(|state| {
      let mut added = 0usize;
      for row in rows {
         let Some(id) = names::cell_text(row.first()).and_then(|key| key.parse::<u64>().ok()) else {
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
      return format!("https://cdn.discordapp.com/embed/avatars/{}.png", (user >> 22) % 6);
   }
   let ending = if hash.starts_with("a_") { "gif" } else { "png" };
   format!("https://cdn.discordapp.com/avatars/{user}/{hash}.{ending}?size={PICTURE_SIZE}")
}

const VIOLET: u32 = 0x7C_5CF6;

fn picture(url: &str) -> Option<Node> {
   Node::create(
      0,
      &Component::Image(Image {
         url:    url.to_owned(),
         width:  PICTURE_SIZE,
         height: PICTURE_SIZE,
      }),
   )
   .ok()
}

fn grid() -> Option<Node> {
   Node::create(
      0,
      &Component::Scroll(Scroll {
         max_height: Some(480),
         columns:    2,
      }),
   )
   .ok()
}

async fn show_past(user: u64) {
   let list = past_of(user);
   if list.is_empty() {
      toast("No past avatars saved for this person yet");
      return;
   }
   let name = names::user_name(user).await;
   let links = list.iter().map(|past| picture_url(user, &past.hash)).collect::<Vec<_>>();
   let opened = (|| {
      let root = kit::column(DIALOG_ROOT, Space::Md)?;
      let summary = kit::card(None, Some(VIOLET))?;
      let tiles = kit::row(0, Space::Sm)?;
      let count = list.len().to_string();
      kit::add(&tiles, kit::stat("Saved avatars", &count, Some("newest first"), Some(VIOLET)));
      summary.insert(&tiles, None);
      kit::add(
         &summary,
         kit::text("Avatars this person used before, newest first. Discord may remove very old pictures.", TextStyle::Muted),
      );
      root.insert(&summary, None);
      let pictures = grid()?;
      for (index, (past, link)) in (0u32..).zip(list.iter().zip(&links)) {
         let cell = kit::card(None, None)?;
         kit::add(&cell, picture(link));
         kit::add(&cell, kit::text("Used until", TextStyle::Muted));
         kit::add(&cell, kit::text(&clock::stamp(past.until), TextStyle::Label));
         kit::add(&cell, kit::button(COPY_LINKS + index, "Copy link", ButtonStyle::Secondary));
         pictures.insert(&cell, None);
      }
      root.insert(&pictures, None);
      open_dialog(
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
      None => toast("Couldn't show past avatars"),
   }
}

async fn forget_all() {
   let picked = choose(
      Some("Forget all past avatars?".to_owned()),
      Some("This deletes every avatar saved on this device.".to_owned()),
      vec![
         Choice {
            label:  "Forget".to_owned(),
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
      toast("Nothing was deleted");
      return;
   }
   for key in storage::keys() {
      storage::delete(&key);
   }
   STATE.with_borrow_mut(|state| {
      state.current.clear();
      state.past.clear();
      state.having.clear();
   });
   toast("All past avatars deleted");
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Past avatars".to_owned(),
         icon:   Some(Icon::Mana("Images".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   }
}

struct AvatarHistory;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Remembers the avatars people used before and shows them from the Past avatars row when you right-click someone",
   warning: "Saves the user ID and avatar ID of up to 20,000 people you come across on this PC",
   version: "1.1.1",
   author: "Velacord",
)]
impl Plugin for AvatarHistory {
   async fn init() -> Result<(), String> {
      define_settings();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [
         GatewayEvent::MessageCreate.name(),
         GatewayEvent::GuildMemberUpdate.name(),
         GatewayEvent::RelationshipAdd.name(),
         GatewayEvent::RelationshipUpdate.name(),
         "PRESENCE_UPDATE",
      ]
      .into_iter()
      .filter_map(|event| {
         subscribe(HOOK_USERS, event, all)
            .inspect_err(|err| write(Level::Info, &format!("avatar-history: no {event}: {err:?}")))
            .ok()
      })
      .collect::<Vec<_>>();
      if hooks.is_empty() {
         return Err("no events to learn avatars from".to_owned());
      }
      let menu = add_menu_action(MENU, MenuTarget::User, &menu_row())
         .map_err(|err| format!("no user menu row: {}", err.name()))?;
      let current = load_current();
      let having = having_past();
      STATE.with_borrow_mut(|state| {
         state.current = current;
         state.having = having;
         state._hooks = hooks;
         state._menu = Some(menu);
      });
      defer(HOOK_SEED, 0);
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      read_payload(&payload.json());
   }

   async fn deferred(tag: u32, _id: u64) {
      match tag {
         HOOK_SAVE => {
            sleep(SAVE_DELAY_MS).await;
            SAVING.set(false);
            save_current();
         },
         HOOK_SEED => {
            sleep(SEED_DELAY_MS).await;
            seed_from_cache().await;
         },
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      if key == "forget" {
         forget_all().await;
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {}

   fn menu_action_visible(_tag: u32, target: MenuTarget, id: u64) -> bool {
      target == MenuTarget::User && STATE.with_borrow(|state| state.having.contains(&id))
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      show_past(id).await;
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (DIALOG_ROOT, Event::Dismissed) => DIALOG.set(None),
         (tag, Event::Press) if tag >= COPY_LINKS => {
            let link = DIALOG.with_borrow(|shown| {
               shown.as_ref()?.links.get(usize::try_from(tag - COPY_LINKS).ok()?).cloned()
            });
            if let Some(link) = link {
               copy(&link);
               toast("Copied avatar link");
            }
         },
         _ => {},
      }
   }
}
