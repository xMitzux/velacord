use std::{
   fs,
   thread,
   time::Duration,
};

use phoenix_runtime::{
   ChoiceSpec,
   Chosen,
   PluginState,
};

const PLUGIN: &str = "global-badges";
const SETTING: &str = "velacordUser";
const ANSWER_FILE: &str = "badge-question.asked";
const LOOK_EVERY: Duration = Duration::from_secs(20);

const TITLE: &str = "Do you want to show your Velacord badge?";
const TEXT: &str =
   "It is a small icon next to your name. Other people with Velacord can see it and know that you \
    use Velacord too.\n\nIf you say yes, your Discord ID is saved on velacord.dev. A scrambled \
    form of your IP address is kept there for one day to stop abuse.\n\nIf you say no, your ID is \
    not saved there.\n\nYou can change this any time in the settings of Global Badges. Turn the \
    badge off and your ID is deleted right away. If you stop using Velacord, it is deleted after \
    7 days.\n\nTo show you the badges of others, Global Badges looks up the people on your screen \
    on velacord.dev. Turn the plugin off if you don't want that.";

#[derive(Debug, PartialEq, Eq)]
enum Answer {
   Open,
   Saved,
   ShowFromBefore,
}

impl Answer {
   fn read(said: &str) -> Self {
      match said {
         "shown" | "hidden" | "no" => Self::Saved,
         "yes" => Self::ShowFromBefore,
         _ => Self::Open,
      }
   }
}

pub fn ask() {
   loop {
      thread::sleep(LOOK_EVERY);
      if has_badges() {
         break;
      }
   }
   let Some(state) = phoenix_runtime::state() else {
      return;
   };
   let file = state.home.join(ANSWER_FILE);
   let show = match Answer::read(&fs::read_to_string(&file).unwrap_or_default()) {
      Answer::Saved => return,
      Answer::ShowFromBefore => true,
      Answer::Open => {
         match choose() {
            Some(show) => show,
            None => return,
         }
      },
   };
   phoenix_runtime::set_setting(PLUGIN, SETTING, Chosen::Switch(show));
   if let Err(err) = fs::write(&file, if show { "shown" } else { "hidden" }) {
      log::warn!("badge question: {}: {err}", file.display());
   }
}

fn has_badges() -> bool {
   let plugins = phoenix_runtime::plugins();
   let badges = plugins.iter().find(|plugin| plugin.name == PLUGIN);
   badges.is_some_and(|plugin| matches!(plugin.state, PluginState::On))
}

fn choose() -> Option<bool> {
   let answers = ["Show my badge", "No thanks"].map(|answer| ChoiceSpec::new(answer, false));
   let picked = phoenix_runtime::platform()?.choose(Some(TITLE), Some(TEXT), &answers);
   Some(picked.ok()? == Some(0))
}

#[cfg(test)]
mod tests {
   use super::Answer;

   #[test]
   fn an_answer_is_never_asked_twice() {
      for said in ["shown", "hidden", "no"] {
         assert_eq!(Answer::read(said), Answer::Saved);
      }
      assert_eq!(Answer::read("yes"), Answer::ShowFromBefore);
      assert_eq!(Answer::read(""), Answer::Open);
      assert_eq!(Answer::read("maybe"), Answer::Open);
   }
}
