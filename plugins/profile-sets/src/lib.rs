use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Branch,
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      Subcommand,
      Suggestion,
      declare_command,
   },
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   http::{
      Method as HttpMethod,
      Request as HttpRequest,
      fetch,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   types::Place,
   ui::toast,
};

const SET_PREFIX: &str = "set:";
const LONGEST_NAME: usize = 32;
const MOST_SUGGESTIONS: usize = 25;
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "includeAvatar",
      title = "Include the avatar",
      description = "Save and restore your avatar too. Discord only lets you change it a few times in a row",
      default = true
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
   INCLUDE_AVATAR.with_borrow_mut(|cached| *cached.get_or_insert_with(|| Options::load().include_avatar))
}

fn encode_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk
         .iter()
         .enumerate()
         .fold(0u32, |acc, (at, byte)| acc | (u32::from(*byte) << (16 - 8 * at)));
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
   storage::get(&key_for(name))
      .and_then(|text| Value::parse(&text))
      .and_then(ProfileSet::from_json)
}

fn all_sets() -> Vec<ProfileSet> {
   let mut sets = storage::keys()
      .into_iter()
      .filter(|key| key.starts_with(SET_PREFIX))
      .filter_map(|key| storage::get(&key))
      .filter_map(|text| Value::parse(&text))
      .filter_map(ProfileSet::from_json)
      .collect::<Vec<_>>();
   sets.sort_by_key(|set| set.name.to_lowercase());
   sets
}

fn text_field(value: Option<&Value>, key: &str) -> Option<String> {
   value?
      .get(key)?
      .text()
      .filter(|text| !text.trim().is_empty())
}

async fn read_json(path: &str) -> Option<Value> {
   let response = get(path.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("profile-sets: {path} returned {}", response.status));
      return None;
   }
   Value::parse(&response.body)
}

async fn avatar_data(user: &str, hash: &str) -> Option<String> {
   let extension = if hash.starts_with("a_") { "gif" } else { "png" };
   let response = fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     format!("https://cdn.discordapp.com/avatars/{user}/{hash}.{extension}?size=1024"),
      headers: Vec::new(),
      body:    None,
   })
   .await
   .ok()?;
   if !(200..300).contains(&response.status) || response.body.is_empty() {
      return None;
   }
   let kind = if extension == "gif" { "image/gif" } else { "image/png" };
   Some(format!("data:{kind};base64,{}", encode_base64(&response.body)))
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
      toast("Give the profile set a name");
      return;
   }
   toast("Saving your profile");
   let Some(me) = read_json("/users/@me").await else {
      toast("Couldn't read your profile. Try again in a moment.");
      return;
   };
   let Some(id) = me.get("id").and_then(|id| id.text().or_else(|| id.unsigned().map(|id| id.to_string()))) else {
      toast("Couldn't read your profile. Try again in a moment.");
      return;
   };
   let profile = read_json(&format!("/users/{id}/profile")).await;
   let user_profile = profile.as_ref().and_then(|profile| profile.get("user_profile"));
   let avatar_hash = text_field(Some(&me), "avatar");
   let mut avatar = None;
   if include_avatar()
      && let Some(hash) = &avatar_hash
   {
      avatar = avatar_data(&id, hash).await;
      if avatar.is_none() {
         toast("Couldn't download your avatar, so the set is saved without it");
      }
   }
   let set = ProfileSet {
      name: name.clone(),
      global_name: text_field(Some(&me), "global_name"),
      bio: text_field(user_profile.as_ref(), "bio").or_else(|| text_field(Some(&me), "bio")),
      pronouns: text_field(user_profile.as_ref(), "pronouns"),
      accent_color: user_profile
         .as_ref()
         .and_then(|profile| profile.get("accent_color"))
         .or_else(|| me.get("accent_color"))
         .and_then(|color| color.unsigned()),
      avatar_hash: avatar.as_ref().and(avatar_hash),
      avatar,
   };
   let replaced = load_set(&name).is_some();
   match storage::set(&key_for(&name), &set.to_json()) {
      Ok(()) if replaced => toast(&format!("Updated \"{name}\" with {}", describe(&set))),
      Ok(()) => toast(&format!("Saved \"{name}\" with {}", describe(&set))),
      Err(err) => {
         write(Level::Warn, &format!("profile-sets: not saved: {err:?}"));
         toast("Couldn't save the profile set");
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
   let result = send(Write {
      method: WriteMethod::Patch,
      path:   path.to_owned(),
      body:   Some(body),
   })
   .await;
   match result {
      Ok(response) if (200..300).contains(&response.status) => Ok(()),
      Ok(response) => {
         write(Level::Warn, &format!("profile-sets: {path} returned {}", response.status));
         Err(failure(response.status, &response.body))
      },
      Err(err) => {
         write(Level::Warn, &format!("profile-sets: {path}: {err:?}"));
         Err("Couldn't reach Discord to change your profile")
      },
   }
}

async fn apply(name: String) {
   let Some(set) = load_set(&name) else {
      toast("There is no profile set with that name");
      return;
   };
   toast(&format!("Loading \"{}\"", set.name));
   let profile_body = format!(
      "{{\"bio\":{},\"pronouns\":{},\"accent_color\":{}}}",
      set.bio.clone().unwrap_or_default().to_json(),
      set.pronouns.clone().unwrap_or_default().to_json(),
      set.accent_color.map_or_else(|| "null".to_owned(), |color| color.to_string()),
   );
   if let Err(reason) = patch("/users/@me/profile", profile_body).await {
      toast(reason);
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
      Ok(()) => toast(&format!("Profile set \"{}\" loaded", set.name)),
      Err(reason) => toast(&format!("Bio and pronouns changed, but not the rest. {reason}")),
   }
}

fn delete(name: &str) {
   if load_set(name).is_none() {
      toast("There is no profile set with that name");
      return;
   }
   storage::delete(&key_for(name));
   toast(&format!("Deleted \"{}\"", name.trim()));
}

fn list() -> Outcome {
   let sets = all_sets();
   if sets.is_empty() {
      toast("No profile sets yet");
      return Outcome::Reply("You have no profile sets yet. Save your current profile with /profileset save.".to_owned());
   }
   toast(&format!("{} profile sets", sets.len()));
   Outcome::Reply(
      sets
         .iter()
         .map(|set| format!("**{}**: {}", set.name, describe(set)))
         .collect::<Vec<_>>()
         .join("\n"),
   )
}

fn name_option(description: &str, autocomplete: bool) -> CommandOption {
   CommandOption {
      name: "name".to_owned(),
      description: description.to_owned(),
      kind: OptionKind::Text,
      required: true,
      max_length: Some(LONGEST_NAME as u32),
      autocomplete,
      ..Default::default()
   }
}

fn shape() -> CommandShape {
   let leaf = |name: &str, description: &str, options: Vec<CommandOption>| {
      Branch::Subcommand(Subcommand {
         name: name.to_owned(),
         description: description.to_owned(),
         options,
      })
   };
   CommandShape::Subcommands(vec![
      leaf("save", "Saves your display name, bio, pronouns, accent color and avatar", vec![name_option(
         "A name for this set",
         false,
      )]),
      leaf("load", "Switches your profile to a saved set", vec![name_option("The set to use", true)]),
      leaf("delete", "Deletes a saved set", vec![name_option("The set to delete", true)]),
      leaf("list", "Lists your saved sets", Vec::new()),
   ])
}

fn name_argument(invocation: &Invocation) -> String {
   invocation
      .arguments
      .iter()
      .find_map(|argument| {
         match &argument.value {
            OptionValue::Text(text) if argument.name == "name" => Some(text.clone()),
            _ => None,
         }
      })
      .unwrap_or_default()
}

struct ProfileSets;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write, http],
   description: "Saves your display name, bio, pronouns, accent color and avatar as sets you can switch between with /profileset",
   version: "1.0.1",
   author: "Velacord",
   warning: "Downloads your avatar from Discord when you save a set and changes your real Discord profile when you switch. The sets stay on your PC",
)]
impl Plugin for ProfileSets {
   async fn init() -> Result<(), String> {
      let command = declare_command(0, "profileset", "Saves and loads profile sets", None, &shape())
         .map_err(|_| "The /profileset command could not be added".to_owned())?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let name = name_argument(&invocation);
      match invocation.path.last().map(String::as_str) {
         Some("save") => save(name).await,
         Some("load") => apply(name).await,
         Some("delete") => delete(&name),
         Some("list") => return list(),
         _ => toast("Pick save, load, delete or list"),
      }
      Outcome::None
   }

   async fn option_suggestions(
      _tag: u32,
      _invocation: Invocation,
      _option: String,
      typed: String,
      _place: Place,
   ) -> Vec<Suggestion> {
      let typed = typed.trim().to_lowercase();
      all_sets()
         .into_iter()
         .filter(|set| set.name.to_lowercase().contains(&typed))
         .take(MOST_SUGGESTIONS)
         .map(|set| {
            Suggestion {
               label: set.name.clone(),
               value: set.name,
            }
         })
         .collect()
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      INCLUDE_AVATAR.set(Some(options.include_avatar));
      if options.include_avatar {
         toast("Saved. Profile sets include your avatar");
      } else {
         toast("Saved. Profile sets leave your avatar alone");
      }
   }
}
