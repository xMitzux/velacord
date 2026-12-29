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

use velacord_sdk::{
   ToJson as _,
   Tree,
   app,
   data::Kind,
   events,
   rest,
   store,
};

use super::codes::{
   Look,
   Nameplate,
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
   #[json(usual)]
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
   author:     Tree,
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
   ITEMS
      .with_borrow(|items| items.get(&sku).cloned())
      .flatten()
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
   let saved = store::load::<Item>(&item_key(sku));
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
   let Ok(response) = rest::get(format!("/collectibles-products/{sku}")).await else {
      return;
   };
   if response.status != 404 && !(200..300).contains(&response.status) {
      return;
   }
   let item = response
      .read::<Product>()
      .and_then(|product| part_of(product, sku));
   if let Some(item) = &item
      && store::save(&item_key(sku), &item).is_err()
   {
      app::warn("storage refused a profile item");
   }
   ITEMS.with_borrow_mut(|items| items.insert(sku, item));
}

fn text_of(value: Option<&Tree>, key: &str) -> String {
   value
      .and_then(|value| value.field(key)?.as_text())
      .unwrap_or_default()
}

fn read(profile: &Tree) -> Look {
   let member = profile.at("guild_member_profile");
   let everywhere = profile.at("user_profile");
   let texts = [
      text_of(member.as_ref(), "pronouns"),
      text_of(member.as_ref(), "bio"),
      text_of(everywhere.as_ref(), "bio"),
      text_of(everywhere.as_ref(), "pronouns"),
   ];
   Look::read(&texts.each_ref().map(String::as_str))
}

fn missing(value: &Tree, key: &str) -> bool {
   value
      .field(key)
      .is_none_or(|found| found.sort() == Kind::Nothing)
}

fn add_collectible(profile: &Tree, kind: u64, sku: u64) {
   let owned = profile
      .at("collectibles")
      .filter(|list| list.sort() == Kind::List)
      .map(|list| list.items())
      .unwrap_or_default();
   let taken = owned.iter().any(|item| item.id("type") == Some(kind));
   if taken {
      return;
   }
   let list = owned
      .iter()
      .map(|it| it.json(false))
      .chain([format!(
         "{{\"type\":{kind},\"sku_id\":\"{sku}\",\"expires_at\":null}}"
      )])
      .collect::<Vec<_>>();
   profile.change("collectibles", &format!("[{}]", list.join(",")));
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

pub fn keep_pictures_here(change: &Tree) {
   for key in ["avatar", "banner"] {
      if change
         .field(key)
         .and_then(|held| held.as_text())
         .is_some_and(|held| held.starts_with(PICTURE_MARK))
      {
         change.leave_out(key);
      }
   }
}

fn dress_profile(profile: &Tree, look: &Look) {
   let Some(page) = profile.at("user_profile") else {
      return;
   };
   if let Some(banner) = chosen_picture(look.banner.as_ref()) {
      page.change("banner", &banner);
      profile.change("premium_type", &NITRO.to_string());
   }
   if let Some((primary, accent)) = look.colors
      && missing(&page, "theme_colors")
   {
      page.change("theme_colors", &format!("[{primary},{accent}]"));
      let tier = profile.id("premium_type").unwrap_or(0);
      if tier != NITRO {
         profile.change("premium_type", &NITRO.to_string());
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

fn dress_user(user: &Tree, look: &Look) {
   for (key, picture) in [("avatar", &look.avatar), ("banner", &look.banner)] {
      if let Some(picture) = chosen_picture(picture.as_ref()) {
         user.change(key, &picture);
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
      user.change("avatar_decoration_data", &decoration.to_json());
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
         .at("collectibles")
         .filter(|owned| owned.sort() == Kind::Object)
      {
         Some(owned) if missing(&owned, "nameplate") => {
            owned.change("nameplate", &plate);
         },
         Some(_) => {},
         None => {
            user.change("collectibles", &format!("{{\"nameplate\":{plate}}}"));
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
      user.change("display_name_styles", &style.to_json());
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
            store::forget(&look_key(user));
         }
      } else if looks.len() < MOST_LOOKS || looks.contains_key(&user) {
         if store::save(&look_key(user), &look.write()).is_err() {
            app::warn("storage refused the extras of a person");
         }
         looks.insert(user, look);
      }
   });
}

fn load_looks() {
   let saved = store::keys()
      .into_iter()
      .filter_map(|key| {
         let user = key.strip_prefix(LOOK_KEY)?.parse::<u64>().ok()?;
         let text = Tree::parse(&store::read(&key)?)?.as_text()?;
         Some((user, Look::read(&[&text])))
      })
      .filter(|(_, look)| !look.is_empty())
      .collect::<HashMap<_, _>>();
   for sku in saved.values().flat_map(needed) {
      recall(sku);
   }
   LOOKS.set(saved);
}

pub async fn dress(profile: &Tree) {
   let Some(user) = profile.at("user") else {
      return;
   };
   let Some(id) = user.id("id") else {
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

fn own(user: &Tree) -> Option<Look> {
   let id = user.id("id")?;
   user.at("bio")?;
   let look = Look::read(&[&text_of(Some(user), "bio")]);
   remember(id, look.clone());
   (!look.is_empty()).then_some(look)
}

pub fn dress_own(user: &Tree) -> bool {
   let Some(look) = own(user) else {
      return true;
   };
   let ready = needed(&look).all(recall);
   dress_user(user, &look);
   ready
}

pub async fn dress_own_fully(user: &Tree) {
   if let Some(look) = own(user) {
      for sku in needed(&look) {
         look_up(sku).await;
      }
      dress_user(user, &look);
   }
}

fn dress_known(user: &Tree) {
   let Some(id) = user.id("id") else {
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

fn keep_plain(id: u64, user: &Tree) {
   if user.at("username").is_some() {
      PLAIN.with_borrow_mut(|plain| plain.insert(id, user.json(false)));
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
   HIDDEN.set(
      store::read(HIDDEN_KEY)
         .map(|text| ids(&text))
         .unwrap_or_default(),
   );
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
   if list.len() > MOST_HIDDEN || store::write(HIDDEN_KEY, &list_of(&list)).is_err() {
      return false;
   }
   HIDDEN.set(list);
   draw_again(user);
   true
}

fn draw_again(user: u64) {
   let Some(author) = PLAIN.with_borrow(|plain| Tree::parse(plain.get(&user)?)) else {
      return;
   };
   dress_known(&author);
   let update = PersonUpdate {
      id: NO_MESSAGE.to_owned(),
      channel_id: NO_MESSAGE.to_owned(),
      author,
   };
   if let Err(err) = events::feed("MESSAGE_UPDATE", &update.to_json()) {
      app::warn(&format!("drawing a person again: {}", err.name()));
   }
}

pub fn dress_message(message: &Tree) {
   if LOOKS.with_borrow(HashMap::is_empty) {
      return;
   }
   for owner in [Some(message), message.at("referenced_message").as_ref()]
      .into_iter()
      .flatten()
   {
      if let Some(author) = owner.at("author") {
         dress_known(&author);
      }
      for user in owner.list("mentions") {
         dress_known(&user);
      }
   }
}

pub fn dress_start(ready: &Tree) {
   if LOOKS.with_borrow(HashMap::is_empty) {
      return;
   }
   let listed = |key: &str| {
      ready
         .field(key)
         .map(|list| list.items())
         .unwrap_or_default()
   };
   for user in listed("users") {
      dress_known(&user);
   }
   for friend in listed("relationships") {
      if let Some(user) = friend.at("user") {
         dress_known(&user);
      }
   }
   for chat in listed("private_channels") {
      for user in chat.list("recipients") {
         dress_known(&user);
      }
   }
}

pub fn dress_members(update: &Tree) {
   if LOOKS.with_borrow(HashMap::is_empty) {
      return;
   }
   let listed = |key: &str| {
      update
         .field(key)
         .map(|list| list.items())
         .unwrap_or_default()
   };
   let mut entries = listed("members");
   for op in listed("ops") {
      entries.extend(op.list("items"));
      entries.extend(op.at("item"));
   }
   for entry in entries {
      let member = entry.at("member").unwrap_or(entry);
      if let Some(user) = member.at("user") {
         dress_known(&user);
      }
   }
   if let Some(user) = update.at("user") {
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
      assert_eq!(
         picture_name("bYGGXnq"),
         "a_76656c610762594747586e7100000000"
      );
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
