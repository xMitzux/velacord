use std::cell::RefCell;

use velacord_sdk::{
   ToJson as _,
   Tree,
   app,
   commands::{
      self,
      Branch,
      Call,
      Command,
      Field,
      Form,
      Given,
      Hint,
      Step,
      Takes,
   },
   rest::{
      self,
      Method,
   },
   screen,
   store,
   web,
};

const SET_PREFIX: &str = "set:";
const LONGEST_NAME: usize = 32;
const MOST_SUGGESTIONS: usize = 25;
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "includeAvatar",
      title = "Include the avatar",
      about = "Save and restore your avatar too. Discord only lets you change it a few times in a row",
      usual = true
   )]
   include_avatar: bool,
}

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct ProfileSet {
   name:         String,
   global_name:  Option<String>,
   bio:          Option<String>,
   pronouns:     Option<String>,
   accent_color: Option<u64>,
   avatar_hash:  Option<String>,
   avatar:       Option<String>,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static INCLUDE_AVATAR: RefCell<Option<bool>> = const { RefCell::new(None) };
}

fn include_avatar() -> bool {
   INCLUDE_AVATAR
      .with_borrow_mut(|cached| *cached.get_or_insert_with(|| Options::load().include_avatar))
}

fn encode_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk.iter().enumerate().fold(0u32, |acc, (at, byte)| {
         acc | (u32::from(*byte) << (16 - 8 * at))
      });
      for at in 0..4 {
         if at <= chunk.len() {
            let index = (joined >> (18 - 6 * at)) & 0x3F;
            out.push(char::from(ALPHABET[index as usize]));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn key_for(name: &str) -> String {
   format!("{SET_PREFIX}{}", name.trim().to_lowercase())
}

fn load_set(name: &str) -> Option<ProfileSet> {
   store::load(&key_for(name))
}

fn all_sets() -> Vec<ProfileSet> {
   let mut sets = store::keys()
      .into_iter()
      .filter(|key| key.starts_with(SET_PREFIX))
      .filter_map(|key| store::load::<ProfileSet>(&key))
      .collect::<Vec<_>>();
   sets.sort_by_key(|set| set.name.to_lowercase());
   sets
}

fn text_field(value: Option<&Tree>, key: &str) -> Option<String> {
   value?
      .field(key)?
      .as_text()
      .filter(|text| !text.trim().is_empty())
}

async fn read_json(path: &str) -> Option<Tree> {
   let response = rest::get(path.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      app::warn(&format!(
         "profile-sets: {path} returned {}",
         response.status
      ));
      return None;
   }
   response.body.tree()
}

async fn avatar_data(user: &str, hash: &str) -> Option<String> {
   let extension = if hash.starts_with("a_") { "gif" } else { "png" };
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     format!("https://cdn.discordapp.com/avatars/{user}/{hash}.{extension}?size=1024"),
      headers: Vec::new(),
      body:    None,
   })
   .await
   .ok()?;
   if !(200..300).contains(&response.status) || response.body.is_empty() {
      return None;
   }
   let kind = if extension == "gif" {
      "image/gif"
   } else {
      "image/png"
   };
   Some(format!(
      "data:{kind};base64,{}",
      encode_base64(&response.body)
   ))
}

fn describe(set: &ProfileSet) -> String {
   let mut parts = Vec::new();
   if let Some(name) = &set.global_name {
      parts.push(format!("name \"{name}\""));
   }
   if set.bio.is_some() {
      parts.push("bio".to_owned());
   }
   if let Some(pronouns) = &set.pronouns {
      parts.push(format!("pronouns \"{pronouns}\""));
   }
   if set.accent_color.is_some() {
      parts.push("accent color".to_owned());
   }
   if set.avatar.is_some() {
      parts.push("avatar".to_owned());
   }
   if parts.is_empty() {
      "an empty profile".to_owned()
   } else {
      parts.join(", ")
   }
}

async fn save(name: String) {
   let name = name.trim().chars().take(LONGEST_NAME).collect::<String>();
   if name.is_empty() {
      screen::toast("Give the profile set a name");
      return;
   }
   screen::toast("Saving your profile");
   let Some(me) = read_json("/users/@me").await else {
      screen::toast("Couldn't read your profile. Try again in a moment.");
      return;
   };
   let Some(id) = me
      .at("id")
      .and_then(|id| id.as_text().or_else(|| id.as_id().map(|id| id.to_string())))
   else {
      screen::toast("Couldn't read your profile. Try again in a moment.");
      return;
   };
   let profile = read_json(&format!("/users/{id}/profile")).await;
   let user_profile = profile
      .as_ref()
      .and_then(|profile| profile.at("user_profile"));
   let avatar_hash = text_field(Some(&me), "avatar");
   let mut avatar = None;
   if include_avatar()
      && let Some(hash) = &avatar_hash
   {
      avatar = avatar_data(&id, hash).await;
      if avatar.is_none() {
         screen::toast("Couldn't download your avatar, so the set is saved without it");
      }
   }
   let set = ProfileSet {
      name: name.clone(),
      global_name: text_field(Some(&me), "global_name"),
      bio: text_field(user_profile.as_ref(), "bio").or_else(|| text_field(Some(&me), "bio")),
      pronouns: text_field(user_profile.as_ref(), "pronouns"),
      accent_color: user_profile
         .as_ref()
         .and_then(|profile| profile.at("accent_color"))
         .or_else(|| me.at("accent_color"))
         .and_then(|color| color.as_id()),
      avatar_hash: avatar.as_ref().and(avatar_hash),
      avatar,
   };
   let replaced = load_set(&name).is_some();
   match store::save(&key_for(&name), &set) {
      Ok(()) if replaced => screen::toast(&format!("Updated \"{name}\" with {}", describe(&set))),
      Ok(()) => screen::toast(&format!("Saved \"{name}\" with {}", describe(&set))),
      Err(err) => {
         app::warn(&format!("profile-sets: not saved: {err:?}"));
         screen::toast("Couldn't save the profile set");
      },
   }
}

fn failure(status: u16, body: &str) -> &'static str {
   let lower = body.to_lowercase();
   if lower.contains("captcha") {
      "Discord wants a captcha for this change. Change something in Settings once, then try again."
   } else if lower.contains("avatar_rate_limit") || lower.contains("too fast") {
      "You're changing your avatar too fast. Wait a few minutes and try again."
   } else if status == 429 {
      "Discord says you're changing your profile too fast. Wait a few minutes and try again."
   } else if lower.contains("bio") || lower.contains("pronouns") {
      "Discord didn't accept the saved bio or pronouns"
   } else {
      "Discord didn't accept the change. Try again in a moment."
   }
}

async fn patch(path: &str, body: String) -> Result<(), &'static str> {
   let result = rest::send(Method::Patch, path.to_owned(), Some(body)).await;
   match result {
      Ok(response) if (200..300).contains(&response.status) => Ok(()),
      Ok(response) => {
         app::warn(&format!(
            "profile-sets: {path} returned {}",
            response.status
         ));
         Err(failure(response.status, &response.body.text()))
      },
      Err(err) => {
         app::warn(&format!("profile-sets: {path}: {err:?}"));
         Err("Couldn't reach Discord to change your profile")
      },
   }
}

async fn apply(name: String) {
   let Some(set) = load_set(&name) else {
      screen::toast("There is no profile set with that name");
      return;
   };
   screen::toast(&format!("Loading \"{}\"", set.name));
   let profile_body = format!(
      "{{\"bio\":{},\"pronouns\":{},\"accent_color\":{}}}",
      set.bio.clone().unwrap_or_default().to_json(),
      set.pronouns.clone().unwrap_or_default().to_json(),
      set.accent_color
         .map_or_else(|| "null".to_owned(), |color| color.to_string()),
   );
   if let Err(reason) = patch("/users/@me/profile", profile_body).await {
      screen::toast(reason);
      return;
   }
   let current_avatar = read_json("/users/@me")
      .await
      .and_then(|me| text_field(Some(&me), "avatar"));
   let avatar = set
      .avatar
      .as_ref()
      .filter(|_| include_avatar())
      .filter(|_| set.avatar_hash.is_none() || set.avatar_hash != current_avatar);
   let mut user_body = format!("{{\"global_name\":{}", set.global_name.to_json());
   if let Some(avatar) = avatar {
      user_body.push_str(&format!(",\"avatar\":{}", avatar.to_json()));
   }
   user_body.push('}');
   match patch("/users/@me", user_body).await {
      Ok(()) => screen::toast(&format!("Profile set \"{}\" loaded", set.name)),
      Err(reason) => {
         screen::toast(&format!(
            "Bio and pronouns changed, but not the rest. {reason}"
         ))
      },
   }
}

fn delete(name: &str) {
   if load_set(name).is_none() {
      screen::toast("There is no profile set with that name");
      return;
   }
   store::forget(&key_for(name));
   screen::toast(&format!("Deleted \"{}\"", name.trim()));
}

fn list() -> commands::Answer {
   let sets = all_sets();
   if sets.is_empty() {
      screen::toast("No profile sets yet");
      return commands::Answer::Reply(
         "You have no profile sets yet. Save your current profile with /profileset save."
            .to_owned(),
      );
   }
   screen::toast(&format!("{} profile sets", sets.len()));
   commands::Answer::Reply(
      sets
         .iter()
         .map(|set| format!("**{}**: {}", set.name, describe(set)))
         .collect::<Vec<_>>()
         .join("\n"),
   )
}

fn name_option(description: &str, autocomplete: bool) -> Field {
   Field {
      name: "name".to_owned(),
      about: description.to_owned(),
      takes: Takes::Text,
      needed: true,
      longest: Some(LONGEST_NAME as u32),
      hints: autocomplete,
      ..Default::default()
   }
}

fn shape() -> Form {
   let leaf = |name: &str, description: &str, options: Vec<Field>| {
      Branch::Step(Step {
         name:   name.to_owned(),
         about:  description.to_owned(),
         fields: options,
      })
   };
   Form::Branches(vec![
      leaf(
         "save",
         "Saves your display name, bio, pronouns, accent color and avatar",
         vec![name_option("A name for this set", false)],
      ),
      leaf("load", "Switches your profile to a saved set", vec![
         name_option("The set to use", true),
      ]),
      leaf("delete", "Deletes a saved set", vec![name_option(
         "The set to delete",
         true,
      )]),
      leaf("list", "Lists your saved sets", Vec::new()),
   ])
}

fn name_argument(invocation: &Call) -> String {
   invocation
      .given
      .iter()
      .find_map(|argument| {
         match &argument.1 {
            Given::Text(text) if argument.0 == "name" => Some(text.clone()),
            _ => None,
         }
      })
      .unwrap_or_default()
}

struct ProfileSets;

#[velacord_sdk::plugin(
   options: Options,
   description: "Saves your display name, bio, pronouns, accent color and avatar as sets you can switch between with /profileset",
   version: "1.0.1",
   author: "Velacord",
   warning: "Downloads your avatar from Discord when you save a set and changes your real Discord profile when you switch. The sets stay on your PC",
)]
impl Plugin for ProfileSets {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         0u32,
         "profileset",
         "Saves and loads profile sets",
         None,
         &shape(),
      )
      .map_err(|_| "The /profileset command could not be added".to_owned())?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      let name = name_argument(&invocation);
      match invocation.path.last().map(String::as_str) {
         Some("save") => save(name).await,
         Some("load") => apply(name).await,
         Some("delete") => delete(&name),
         Some("list") => return list(),
         _ => screen::toast("Pick save, load, delete or list"),
      }
      commands::Answer::Nothing
   }

   async fn hints(_tag: u32, _call: Call, _field: String, typed: String) -> Vec<Hint> {
      let typed = typed.trim().to_lowercase();
      all_sets()
         .into_iter()
         .filter(|set| set.name.to_lowercase().contains(&typed))
         .take(MOST_SUGGESTIONS)
         .map(|set| {
            Hint {
               label: set.name.clone(),
               value: set.name,
            }
         })
         .collect()
   }

   async fn changed(_key: OptionsKey, options: Options) {
      INCLUDE_AVATAR.set(Some(options.include_avatar));
      if options.include_avatar {
         screen::toast("Saved. Profile sets include your avatar");
      } else {
         screen::toast("Saved. Profile sets leave your avatar alone");
      }
   }
}
