use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      BTreeSet,
      HashMap,
   },
};

use super::codes::{
   Look,
   Nameplate,
};
use crate::{
   FromJson as _,
   ToJson as _,
   velacord::plugin::{
      discord::get,
      json::{
         Kind,
         Value,
      },
      log::{
         Level,
         write,
      },
      rewrite::enqueue,
      storage,
   },
};

const EFFECT: u64 = 1;
const FRAME: u64 = 3;
const NITRO: u64 = 2;
const MOST_LOOKS: usize = 2000;
const MOST_HIDDEN: usize = 1000;
const HIDDEN_KEY: &str = "hidden";
const LOOK_KEY: &str = "look:";
const NO_MESSAGE: &str = "1";
const PICTURE_MARK: &str = "a_76656c61";
const PICTURE_HEX: usize = 34;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Item {
   asset: String,
   label: String,
}

#[derive(velacord_sdk::FromJson)]
struct Part {
   sku_id: Option<u64>,
   asset:  Option<String>,
   label:  Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct Product {
   #[json(default)]
   items: Vec<Part>,
}

#[derive(velacord_sdk::ToJson)]
struct Decoration {
   asset:      String,
   sku_id:     String,
   expires_at: Option<u64>,
}

#[derive(velacord_sdk::ToJson)]
struct Plate {
   asset:      String,
   sku_id:     String,
   label:      String,
   palette:    String,
   expires_at: Option<u64>,
}

#[derive(velacord_sdk::ToJson)]
struct Style {
   font_id:   u32,
   effect_id: u32,
   colors:    Vec<u32>,
}

#[derive(velacord_sdk::ToJson)]
struct PersonUpdate {
   id:         String,
   channel_id: String,
   author:     Value,
}

thread_local! {
   static PICTURES: Cell<bool> = const { Cell::new(false) };
   static HIDDEN: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
   static PLAIN: RefCell<HashMap<u64, String>> = RefCell::new(HashMap::new());
   static LOOKS: RefCell<HashMap<u64, Look>> = RefCell::new(HashMap::new());
   static ITEMS: RefCell<HashMap<u64, Option<Item>>> = RefCell::new(HashMap::new());
}

fn item_key(sku: u64) -> String {
   format!("item:{sku}")
}

fn known(sku: u64) -> Option<Item> {
   ITEMS.with_borrow(|items| items.get(&sku).cloned()).flatten()
}

fn part_of(product: Product, sku: u64) -> Option<Item> {
   product
      .items
      .into_iter()
      .find(|part| part.sku_id == Some(sku))
      .and_then(|part| {
         Some(Item {
            asset: part.asset?,
            label: part.label.unwrap_or_default(),
         })
      })
}

fn recall(sku: u64) -> bool {
   if ITEMS.with_borrow(|items| items.contains_key(&sku)) {
      return true;
   }
   let saved = storage::get(&item_key(sku))
      .and_then(|text| Value::parse(&text))
      .and_then(Item::from_json);
   let found = saved.is_some();
   if found {
      ITEMS.with_borrow_mut(|items| items.insert(sku, saved));
   }
   found
}

fn needed(look: &Look) -> impl Iterator<Item = u64> {
   let plate = look.nameplate.as_ref().map(|plate| plate.sku);
   [look.decoration, plate].into_iter().flatten()
}

async fn look_up(sku: u64) {
   if recall(sku) {
      return;
   }
   let Ok(response) = get(format!("/collectibles-products/{sku}")).await else {
      return;
   };
   if response.status != 404 && !(200..300).contains(&response.status) {
      return;
   }
   let item = Product::parse(&response.body).and_then(|product| part_of(product, sku));
   if let Some(item) = &item
      && storage::set(&item_key(sku), &item.to_json()).is_err()
   {
      write(Level::Warn, "storage refused a profile item");
   }
   ITEMS.with_borrow_mut(|items| items.insert(sku, item));
}

fn text_of(value: Option<&Value>, key: &str) -> String {
   value
      .and_then(|value| value.get(key)?.text())
      .unwrap_or_default()
}

fn read(profile: &Value) -> Look {
   let member = profile.get("guild_member_profile");
   let everywhere = profile.get("user_profile");
   let texts = [
      text_of(member.as_ref(), "pronouns"),
      text_of(member.as_ref(), "bio"),
      text_of(everywhere.as_ref(), "bio"),
      text_of(everywhere.as_ref(), "pronouns"),
   ];
   Look::read(&texts.each_ref().map(String::as_str))
}

fn missing(value: &Value, key: &str) -> bool {
   value.get(key).is_none_or(|found| found.kind() == Kind::Null)
}

fn add_collectible(profile: &Value, kind: u64, sku: u64) {
   let owned = profile
      .get("collectibles")
      .filter(|list| list.kind() == Kind::Array)
      .map(|list| list.items())
      .unwrap_or_default();
   let taken = owned
      .iter()
      .any(|item| item.get("type").and_then(|found| found.unsigned()) == Some(kind));
   if taken {
      return;
   }
   let list = owned
      .iter()
      .map(Value::to_text)
      .chain([format!(
         "{{\"type\":{kind},\"sku_id\":\"{sku}\",\"expires_at\":null}}"
      )])
      .collect::<Vec<_>>();
   profile.set("collectibles", &format!("[{}]", list.join(",")));
}

pub fn show_pictures(show: bool) {
   PICTURES.set(show);
}

fn picture_name(id: &str) -> String {
   let mut name = format!("{PICTURE_MARK}{:02x}", id.len());
   for byte in id.bytes() {
      name.push_str(&format!("{byte:02x}"));
   }
   while name.len() < PICTURE_HEX {
      name.push('0');
   }
   name
}

fn chosen_picture(id: Option<&String>) -> Option<String> {
   PICTURES
      .get()
      .then(|| id.map(|id| picture_name(id).to_json()))
      .flatten()
}

pub fn keep_pictures_here(change: &Value) {
   for key in ["avatar", "banner"] {
      if change
         .get(key)
         .and_then(|held| held.text())
         .is_some_and(|held| held.starts_with(PICTURE_MARK))
      {
         change.remove(key);
      }
   }
}

fn dress_profile(profile: &Value, look: &Look) {
   let Some(page) = profile.get("user_profile") else {
      return;
   };
   if let Some(banner) = chosen_picture(look.banner.as_ref()) {
      page.set("banner", &banner);
      profile.set("premium_type", &NITRO.to_string());
   }
   if let Some((primary, accent)) = look.colors
      && missing(&page, "theme_colors")
   {
      page.set("theme_colors", &format!("[{primary},{accent}]"));
      let tier = profile
         .get("premium_type")
         .and_then(|tier| tier.unsigned())
         .unwrap_or(0);
      if tier != NITRO {
         profile.set("premium_type", &NITRO.to_string());
      }
   }
   if let Some(sku) = look.effect
      && missing(&page, "profile_effect")
   {
      add_collectible(&page, EFFECT, sku);
   }
   if let Some(sku) = look.frame {
      add_collectible(&page, FRAME, sku);
   }
}

fn dress_user(user: &Value, look: &Look) {
   for (key, picture) in [("avatar", &look.avatar), ("banner", &look.banner)] {
      if let Some(picture) = chosen_picture(picture.as_ref()) {
         user.set(key, &picture);
      }
   }
   if let Some(sku) = look.decoration
      && missing(user, "avatar_decoration_data")
      && let Some(item) = known(sku)
   {
      let decoration = Decoration {
         asset:      item.asset,
         sku_id:     sku.to_string(),
         expires_at: None,
      };
      user.set("avatar_decoration_data", &decoration.to_json());
   }
   if let Some(Nameplate { sku, palette }) = &look.nameplate
      && let Some(item) = known(*sku)
   {
      let plate = Plate {
         asset:      item.asset,
         sku_id:     sku.to_string(),
         label:      item.label,
         palette:    palette.clone(),
         expires_at: None,
      }
      .to_json();
      match user
         .get("collectibles")
         .filter(|owned| owned.kind() == Kind::Object)
      {
         Some(owned) if missing(&owned, "nameplate") => {
            owned.set("nameplate", &plate);
         },
         Some(_) => {},
         None => {
            user.set("collectibles", &format!("{{\"nameplate\":{plate}}}"));
         },
      }
   }
   if let Some(style) = &look.name_style
      && missing(user, "display_name_styles")
   {
      let style = Style {
         font_id:   style.font,
         effect_id: style.effect,
         colors:    style.colors.clone(),
      };
      user.set("display_name_styles", &style.to_json());
   }
}

fn look_key(user: u64) -> String {
   format!("{LOOK_KEY}{user}")
}

fn remember(user: u64, look: Look) {
   LOOKS.with_borrow_mut(|looks| {
      if looks.get(&user).is_some_and(|known| *known == look) {
         return;
      }
      if look.is_empty() {
         if looks.remove(&user).is_some() {
            storage::delete(&look_key(user));
         }
      } else if looks.len() < MOST_LOOKS || looks.contains_key(&user) {
         if storage::set(&look_key(user), &look.write().to_json()).is_err() {
            write(Level::Warn, "storage refused the extras of a person");
         }
         looks.insert(user, look);
      }
   });
}

fn load_looks() {
   let saved = storage::keys()
      .into_iter()
      .filter_map(|key| {
         let user = key.strip_prefix(LOOK_KEY)?.parse::<u64>().ok()?;
         let text = Value::parse(&storage::get(&key)?)?.text()?;
         Some((user, Look::read(&[&text])))
      })
      .filter(|(_, look)| !look.is_empty())
      .collect::<HashMap<_, _>>();
   for sku in saved.values().flat_map(needed) {
      recall(sku);
   }
   LOOKS.set(saved);
}

pub async fn dress(profile: &Value) {
   let Some(user) = profile.get("user") else {
      return;
   };
   let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   let look = read(profile);
   remember(id, look.clone());
   if look.is_empty() {
      return;
   }
   if is_hidden(id) {
      keep_plain(id, &user);
      return;
   }
   for sku in needed(&look) {
      look_up(sku).await;
   }
   keep_plain(id, &user);
   dress_profile(profile, &look);
   dress_user(&user, &look);
}

fn own(user: &Value) -> Option<Look> {
   let id = user.get("id").and_then(|id| id.unsigned())?;
   user.get("bio")?;
   let look = Look::read(&[&text_of(Some(user), "bio")]);
   remember(id, look.clone());
   (!look.is_empty()).then_some(look)
}

pub fn dress_own(user: &Value) -> bool {
   let Some(look) = own(user) else {
      return true;
   };
   let ready = needed(&look).all(recall);
   dress_user(user, &look);
   ready
}

pub async fn dress_own_fully(user: &Value) {
   if let Some(look) = own(user) {
      for sku in needed(&look) {
         look_up(sku).await;
      }
      dress_user(user, &look);
   }
}

fn dress_known(user: &Value) {
   let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   let Some(look) = LOOKS.with_borrow(|looks| looks.get(&id).cloned()) else {
      return;
   };
   keep_plain(id, user);
   if !is_hidden(id) {
      dress_user(user, &look);
   }
}

fn keep_plain(id: u64, user: &Value) {
   if user.get("username").is_some() {
      PLAIN.with_borrow_mut(|plain| plain.insert(id, user.to_text()));
   }
}

pub fn is_hidden(user: u64) -> bool {
   HIDDEN.with_borrow(|hidden| hidden.contains(&user))
}

fn ids(text: &str) -> BTreeSet<u64> {
   text
      .split(|character: char| !character.is_ascii_digit())
      .filter_map(|id| id.parse().ok())
      .collect()
}

fn list_of(people: &BTreeSet<u64>) -> String {
   people
      .iter()
      .map(u64::to_string)
      .collect::<Vec<_>>()
      .to_json()
}

pub fn load() {
   HIDDEN.set(storage::get(HIDDEN_KEY).map(|text| ids(&text)).unwrap_or_default());
   load_looks();
}

pub fn can_hide(user: u64) -> bool {
   !is_hidden(user) && LOOKS.with_borrow(|looks| looks.contains_key(&user))
}

pub fn set_hidden(user: u64, hide: bool) -> bool {
   let mut list = HIDDEN.with_borrow(BTreeSet::clone);
   if hide {
      list.insert(user);
   } else {
      list.remove(&user);
   }
   if list.len() > MOST_HIDDEN || storage::set(HIDDEN_KEY, &list_of(&list)).is_err() {
      return false;
   }
   HIDDEN.set(list);
   draw_again(user);
   true
}

fn draw_again(user: u64) {
   let Some(author) = PLAIN.with_borrow(|plain| Value::parse(plain.get(&user)?)) else {
      return;
   };
   dress_known(&author);
   let update = PersonUpdate {
      id: NO_MESSAGE.to_owned(),
      channel_id: NO_MESSAGE.to_owned(),
      author,
   };
   if let Err(err) = enqueue("MESSAGE_UPDATE", &update.to_json()) {
      write(Level::Warn, &format!("drawing a person again: {}", err.name()));
   }
}

pub fn dress_message(message: &Value) {
   if LOOKS.with_borrow(HashMap::is_empty) {
      return;
   }
   for owner in [Some(message), message.get("referenced_message").as_ref()]
      .into_iter()
      .flatten()
   {
      if let Some(author) = owner.get("author") {
         dress_known(&author);
      }
      for user in owner.get("mentions").map(|list| list.items()).unwrap_or_default() {
         dress_known(&user);
      }
   }
}

pub fn dress_start(ready: &Value) {
   if LOOKS.with_borrow(HashMap::is_empty) {
      return;
   }
   let listed = |key: &str| ready.get(key).map(|list| list.items()).unwrap_or_default();
   for user in listed("users") {
      dress_known(&user);
   }
   for friend in listed("relationships") {
      if let Some(user) = friend.get("user") {
         dress_known(&user);
      }
   }
   for chat in listed("private_channels") {
      for user in chat.get("recipients").map(|list| list.items()).unwrap_or_default() {
         dress_known(&user);
      }
   }
}

pub fn dress_members(update: &Value) {
   if LOOKS.with_borrow(HashMap::is_empty) {
      return;
   }
   let listed = |key: &str| update.get(key).map(|list| list.items()).unwrap_or_default();
   let mut entries = listed("members");
   for op in listed("ops") {
      entries.extend(op.get("items").map(|list| list.items()).unwrap_or_default());
      entries.extend(op.get("item"));
   }
   for entry in entries {
      let member = entry.get("member").unwrap_or(entry);
      if let Some(user) = member.get("user") {
         dress_known(&user);
      }
   }
   if let Some(user) = update.get("user") {
      dress_known(&user);
   }
}

pub fn forget() {
   LOOKS.with_borrow_mut(HashMap::clear);
   PLAIN.with_borrow_mut(HashMap::clear);
}

#[cfg(test)]
mod tests {
   use super::{
      PICTURE_HEX,
      ids,
      list_of,
      picture_name,
   };

   #[test]
   fn a_picture_name_looks_like_a_moving_avatar() {
      assert_eq!(picture_name("bYGGXnq"), "a_76656c610762594747586e7100000000");
      for id in ["aB3dE", "abcdefghij"] {
         let name = picture_name(id);
         assert_eq!(name.len(), PICTURE_HEX);
         assert!(name[2..].bytes().all(|byte| byte.is_ascii_hexdigit()));
      }
   }

   #[test]
   fn hidden_people_survive_a_restart() {
      let hidden = ids("12,34,34,x,");
      assert_eq!(hidden.iter().copied().collect::<Vec<_>>(), [12, 34]);
      assert!(ids("").is_empty());
      assert_eq!(list_of(&hidden), "[\"12\",\"34\"]");
      assert_eq!(ids(&list_of(&hidden)), hidden);
      assert_eq!(list_of(&ids("")), "[]");
   }
}
