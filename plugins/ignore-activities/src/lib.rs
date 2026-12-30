use velacord_sdk::{
   Hold,
   Tree,
   Verdict,
   screen,
   wire::{
      self,
      Op,
      State,
   },
};

const PLAYING: u64 = 0;
const STREAMING: u64 = 1;
const LISTENING: u64 = 2;
const WATCHING: u64 = 3;
const CUSTOM_STATUS: u64 = 4;
const COMPETING: u64 = 5;

velacord_sdk::options! {
   hide_playing = switch(on),
      "Hide games",
      "Others will not see what you are playing";

   hide_streaming = switch(off),
      "Hide streaming",
      "Others will not see that you are streaming";

   hide_listening = switch(off),
      "Hide listening",
      "Others will not see what you listen to, like Spotify";

   hide_watching = switch(off),
      "Hide watching",
      "Others will not see what you are watching";

   hide_competing = switch(off),
      "Hide competing",
      "Others will not see what you are competing in";

   always_hide = line,
      "Always hide these",
      "Activity names to hide no matter what, separated by commas";

   always_show = line,
      "Always show these",
      "Activity names that stay visible even when their kind is hidden, separated by commas";
}

fn names(list: &str) -> Vec<String> {
   list
      .split(',')
      .map(|name| name.trim().to_lowercase())
      .filter(|name| !name.is_empty())
      .collect()
}

fn kind_hidden(options: &Options, kind: u64) -> bool {
   match kind {
      PLAYING => options.hide_playing,
      STREAMING => options.hide_streaming,
      LISTENING => options.hide_listening,
      WATCHING => options.hide_watching,
      COMPETING => options.hide_competing,
      _ => false,
   }
}

fn keep(activity: &Tree, options: &Options, hide: &[String], show: &[String]) -> bool {
   let kind = activity.id("type").unwrap_or(PLAYING);
   if kind == CUSTOM_STATUS {
      return true;
   }
   let name = activity.text("name").unwrap_or_default().to_lowercase();
   if hide.contains(&name) {
      return false;
   }
   if show.contains(&name) {
      return true;
   }
   !kind_hidden(options, kind)
}

struct IgnoreActivities;

#[velacord_sdk::plugin(
   options: Options,
   description: "Hides the games and other activities you choose, like music or apps, from your status, only for others",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for IgnoreActivities {
   async fn start() -> Result<(), String> {
      wire::follow(0u32, Op::Presence).hold()?;
      Ok(())
   }

   fn leaving(_tag: u32, op: u32, d: String) -> Verdict {
      if op != Op::Presence.number() {
         return Verdict::Keep;
      }
      let Some(presence) = Tree::parse(&d) else {
         return Verdict::Keep;
      };
      let Some(activities) = presence.at("activities") else {
         return Verdict::Keep;
      };
      let all = activities.items();
      if all.is_empty() {
         return Verdict::Keep;
      }
      let options = Options::load();
      let hide = names(&options.always_hide);
      let show = names(&options.always_show);
      let kept = all
         .iter()
         .filter(|activity| keep(activity, &options, &hide, &show))
         .map(|it| it.json(false))
         .collect::<Vec<_>>();
      if kept.len() == all.len() {
         return Verdict::Keep;
      }
      if !presence.change("activities", &format!("[{}]", kept.join(","))) {
         return Verdict::Keep;
      }
      Verdict::Swap(presence.json(false))
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      if wire::repeat(State::Presence).is_ok() {
         screen::toast("Saved. Your status is updated now.");
      } else {
         screen::toast("Saved. Your status updates the next time an activity changes.");
      }
   }
}
