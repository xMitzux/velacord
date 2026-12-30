use std::mem;

use velacord_sdk::{
   app,
   commands,
   commands::{
      Branch,
      Call,
      Field,
      Given,
      Hint,
      Slash,
      step,
   },
   proto,
   proto::{
      Draft,
      Proto,
   },
   screen,
   status,
   status::{
      Custom,
      Moment,
      Outcome,
   },
   store,
};

const PRESETS_KEY: &str = "presets";
const LETTERS_PER_NAME: usize = 32;
const MOST_SUGGESTIONS: usize = 25;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Preset {
   name:       String,
   status:     String,
   text:       Option<String>,
   emoji_id:   Option<String>,
   emoji_name: Option<String>,
}

velacord_sdk::memory! {
   LOADS: Cell<u32>;
}

fn preset_from(settings: &str, name: &str) -> Option<Preset> {
   let custom = status::custom_of(settings)?;
   let mut custom = Proto::read(&custom)?;
   if custom
      .number(4)
      .is_some_and(|end| end != 0 && end <= app::clock())
   {
      custom = Proto::default();
   }
   let text = |field| custom.text(field).filter(|text| !text.is_empty());
   Some(Preset {
      name:       name.to_owned(),
      status:     status::of(settings)?,
      text:       text(1),
      emoji_id:   custom
         .number(2)
         .filter(|id| *id != 0)
         .map(|id| id.to_string()),
      emoji_name: text(3),
   })
}

fn custom_of(preset: &Preset) -> Vec<u8> {
   let mut custom = Draft::default();
   if let Some(text) = &preset.text {
      custom = custom.bytes(1, text);
   }
   if let Some(id) = preset.emoji_id.as_ref().and_then(|id| id.parse().ok()) {
      custom = custom.fixed(2, id);
   }
   if let Some(name) = &preset.emoji_name {
      custom = custom.bytes(3, name);
   }
   custom.done()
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
      status::label(&preset.status).to_owned()
   } else {
      format!("{} · {custom}", status::label(&preset.status))
   }
}

fn load_presets() -> Vec<Preset> {
   store::load(PRESETS_KEY).unwrap_or_default()
}

fn same_name(left: &str, right: &str) -> bool {
   left.trim().eq_ignore_ascii_case(right.trim())
}

async fn save(name: String) {
   let name = name
      .trim()
      .chars()
      .take(LETTERS_PER_NAME)
      .collect::<String>();
   if name.is_empty() {
      screen::toast("Give the preset a name");
      return;
   }
   let settings = proto::my_settings_text().await;
   let Some(preset) = settings.and_then(|settings| preset_from(&settings, &name)) else {
      screen::toast("Couldn't read your current status. Try again in a moment.");
      return;
   };
   let mut presets = load_presets();
   let replaced = presets.iter().any(|old| same_name(&old.name, &name));
   presets.retain(|old| !same_name(&old.name, &name));
   let shown = summary(&preset);
   presets.push(preset);
   presets.sort_by_key(|preset| preset.name.to_lowercase());
   if !store::keep(PRESETS_KEY, &presets) {
      screen::toast("Your preset wasn't saved");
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
   let load = LOADS.get().wrapping_add(1);
   LOADS.set(load);
   let mut has_waited = false;
   let outcome = status::set(
      &preset.status,
      |_| Custom::Put(custom_of(&preset)),
      |moment| {
         if moment == Moment::Waiting && !mem::replace(&mut has_waited, true) {
            screen::toast("Discord wants a short break. Your status changes in a moment.");
         }
         LOADS.get() == load
      },
   )
   .await;
   if LOADS.get() != load {
      return;
   }
   screen::toast(&match outcome {
      Outcome::Set => format!("Status set to \"{}\": {}", preset.name, summary(&preset)),
      Outcome::Stopped => return,
      Outcome::Unread => "Couldn't read your current status. Try again in a moment.".to_owned(),
      Outcome::Offline => "Couldn't reach Discord to change your status".to_owned(),
      Outcome::Refused => "Discord didn't accept that status. Try again in a moment.".to_owned(),
   });
}

fn delete(name: &str) {
   let mut presets = load_presets();
   let before = presets.len();
   presets.retain(|preset| !same_name(&preset.name, name));
   if presets.len() == before {
      screen::toast("There is no preset with that name");
   } else if store::keep(PRESETS_KEY, &presets) {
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
   Field::text("name", description)
      .needed()
      .up_to(LETTERS_PER_NAME as u32)
      .hinted_if(autocomplete)
}

fn shape() -> Vec<Branch> {
   let leaf = |name: &str, description: &str, options: Vec<commands::Field>| {
      step(name, description, options)
   };
   vec![
      leaf(
         "save",
         "Saves your current status and custom status as a preset",
         vec![name_option("A name for this preset", false)],
      ),
      leaf("load", "Sets your status from a saved preset", vec![
         name_option("The preset to use", true),
      ]),
      leaf("delete", "Deletes a saved preset", vec![name_option(
         "Which preset to remove",
         true,
      )]),
      leaf("list", "Lists your saved presets", Vec::new()),
   ]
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
      Slash::new("statuspreset", "Saves and loads status presets")
         .splits(shape())
         .needed(0u32)?;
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
