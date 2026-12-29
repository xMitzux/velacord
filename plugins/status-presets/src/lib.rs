use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   app,
   commands::{
      self,
      Branch,
      Call,
      Command,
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
   status::{
      Field,
      TRIES,
      bytes_of,
      change,
      custom_in,
      fields,
      number_of,
      push_bytes,
      push_fixed64,
      retry_after,
      status_in,
   },
   store,
};

const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const PRESETS_KEY: &str = "presets";
const LONGEST_NAME: usize = 32;
const MOST_SUGGESTIONS: usize = 25;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Preset {
   name:       String,
   status:     String,
   text:       Option<String>,
   emoji_id:   Option<String>,
   emoji_name: Option<String>,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static LOADS: Cell<u32> = const { Cell::new(0) };
}

fn text_of(list: &[Field<'_>], wanted: u64) -> Option<String> {
   bytes_of(list, wanted)
      .map(|body| String::from_utf8_lossy(body).into_owned())
      .filter(|text| !text.is_empty())
}

struct Current {
   status:     String,
   text:       Option<String>,
   emoji_id:   Option<String>,
   emoji_name: Option<String>,
}

fn read_current(settings: &str) -> Option<Current> {
   let status = status_in(settings)?.unwrap_or_else(|| "online".to_owned());
   let custom = custom_in(settings)?;
   let custom = fields(&custom)?;
   let expires = number_of(&custom, 4).unwrap_or(0);
   let expired = expires != 0 && expires <= app::clock();
   let (text, emoji_id, emoji_name) = if expired {
      (None, None, None)
   } else {
      (
         text_of(&custom, 1),
         number_of(&custom, 2)
            .filter(|id| *id != 0)
            .map(|id| id.to_string()),
         text_of(&custom, 3),
      )
   };
   Some(Current {
      status,
      text,
      emoji_id,
      emoji_name,
   })
}

fn custom_of(preset: &Preset) -> Vec<u8> {
   let mut custom = Vec::new();
   if let Some(text) = &preset.text {
      push_bytes(&mut custom, 1, text.as_bytes());
   }
   if let Some(id) = preset
      .emoji_id
      .as_ref()
      .and_then(|id| id.parse::<u64>().ok())
   {
      push_fixed64(&mut custom, 2, id);
   }
   if let Some(name) = &preset.emoji_name {
      push_bytes(&mut custom, 3, name.as_bytes());
   }
   custom
}

fn label(status: &str) -> &str {
   match status {
      "dnd" => "Do Not Disturb",
      "idle" => "Idle",
      "invisible" => "Invisible",
      "online" => "Online",
      other => other,
   }
}

fn summary(preset: &Preset) -> String {
   let emoji = preset.emoji_name.as_ref().map(|name| {
      if preset.emoji_id.is_some() {
         format!(":{name}:")
      } else {
         name.clone()
      }
   });
   let custom = [emoji, preset.text.clone()]
      .into_iter()
      .flatten()
      .collect::<Vec<_>>()
      .join(" ");
   if custom.is_empty() {
      label(&preset.status).to_owned()
   } else {
      format!("{} · {custom}", label(&preset.status))
   }
}

fn load_presets() -> Vec<Preset> {
   store::load(PRESETS_KEY).unwrap_or_default()
}

fn save_presets(presets: &[Preset]) -> bool {
   match store::save(PRESETS_KEY, &presets.to_vec()) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("status-presets: not saved: {err:?}"));
         false
      },
   }
}

fn same_name(left: &str, right: &str) -> bool {
   left.trim().eq_ignore_ascii_case(right.trim())
}

async fn fetch_settings() -> Option<String> {
   let response = rest::get(SETTINGS_PATH.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      app::warn(&format!(
         "status-presets: settings returned {}",
         response.status
      ));
      return None;
   }
   response.body.tree()?.text("settings")
}

async fn save(name: String) {
   let name = name.trim().chars().take(LONGEST_NAME).collect::<String>();
   if name.is_empty() {
      screen::toast("Give the preset a name");
      return;
   }
   let Some(current) = fetch_settings().await.as_deref().and_then(read_current) else {
      screen::toast("Couldn't read your current status. Try again in a moment.");
      return;
   };
   let preset = Preset {
      name:       name.clone(),
      status:     current.status,
      text:       current.text,
      emoji_id:   current.emoji_id,
      emoji_name: current.emoji_name,
   };
   let mut presets = load_presets();
   let replaced = presets.iter().any(|old| same_name(&old.name, &name));
   presets.retain(|old| !same_name(&old.name, &name));
   let shown = summary(&preset);
   presets.push(preset);
   presets.sort_by_key(|preset| preset.name.to_lowercase());
   if !save_presets(&presets) {
      screen::toast("Couldn't save the preset");
   } else if replaced {
      screen::toast(&format!("Updated \"{name}\": {shown}"));
   } else {
      screen::toast(&format!("Saved \"{name}\": {shown}"));
   }
}

async fn apply(name: String) {
   let Some(preset) = load_presets()
      .into_iter()
      .find(|preset| same_name(&preset.name, &name))
   else {
      screen::toast("There is no preset with that name");
      return;
   };
   let account = app::me();
   let load = LOADS.get().wrapping_add(1);
   LOADS.set(load);
   for attempt in 0..TRIES {
      let changed = fetch_settings().await.and_then(|settings| {
         change(
            &settings,
            &preset.status,
            Some(&custom_of(&preset)),
            app::clock(),
         )
      });
      if LOADS.get() != load || app::me() != account {
         return;
      }
      let Some(body) = changed else {
         screen::toast("Couldn't read your current status. Try again in a moment.");
         return;
      };
      let result = rest::send(Method::Patch, SETTINGS_PATH.to_owned(), Some(body)).await;
      match result {
         Ok(response) if (200..300).contains(&response.status) => {
            screen::toast(&format!(
               "Status set to \"{}\": {}",
               preset.name,
               summary(&preset)
            ));
            return;
         },
         Ok(response) if response.status == 429 => {
            if attempt == 0 {
               screen::toast("Discord wants a short break. Your status changes in a moment.");
            }
            app::sleep(retry_after(&response.body.text())).await;
         },
         Ok(response) => {
            app::warn(&format!("status-presets: HTTP {}", response.status));
            break;
         },
         Err(err) => {
            app::warn(&format!("status-presets: {err:?}"));
            screen::toast("Couldn't reach Discord to change your status");
            return;
         },
      }
   }
   screen::toast("Discord didn't accept that status. Try again in a moment.");
}

fn delete(name: &str) {
   let mut presets = load_presets();
   let before = presets.len();
   presets.retain(|preset| !same_name(&preset.name, name));
   if presets.len() == before {
      screen::toast("There is no preset with that name");
   } else if save_presets(&presets) {
      screen::toast(&format!("Deleted \"{}\"", name.trim()));
   } else {
      screen::toast("Couldn't delete the preset");
   }
}

fn list() -> commands::Answer {
   let presets = load_presets();
   if presets.is_empty() {
      return commands::Answer::Reply(
         "You have no status presets yet. Save your current status with /statuspreset save."
            .to_owned(),
      );
   }
   let lines = presets
      .iter()
      .map(|preset| format!("**{}**: {}", preset.name, summary(preset)))
      .collect::<Vec<_>>()
      .join("\n");
   commands::Answer::Reply(lines)
}

fn name_option(description: &str, autocomplete: bool) -> commands::Field {
   commands::Field {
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
   let leaf = |name: &str, description: &str, options: Vec<commands::Field>| {
      Branch::Step(Step {
         name:   name.to_owned(),
         about:  description.to_owned(),
         fields: options,
      })
   };
   Form::Branches(vec![
      leaf(
         "save",
         "Saves your current status and custom status as a preset",
         vec![name_option("A name for this preset", false)],
      ),
      leaf("load", "Sets your status from a saved preset", vec![
         name_option("The preset to use", true),
      ]),
      leaf("delete", "Deletes a saved preset", vec![name_option(
         "The preset to delete",
         true,
      )]),
      leaf("list", "Lists your saved presets", Vec::new()),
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

struct StatusPresets;

#[velacord_sdk::plugin(
   description: "Saves your status and custom status as presets you can switch back to with /statuspreset",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for StatusPresets {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         0u32,
         "statuspreset",
         "Saves and loads status presets",
         None,
         &shape(),
      )
      .map_err(|_| "The /statuspreset command could not be added".to_owned())?;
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
      load_presets()
         .into_iter()
         .filter(|preset| preset.name.to_lowercase().contains(&typed))
         .take(MOST_SUGGESTIONS)
         .map(|preset| {
            Hint {
               label: format!("{} ({})", preset.name, summary(&preset)),
               value: preset.name,
            }
         })
         .collect()
   }
}
