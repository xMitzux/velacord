use velacord_sdk::{
   Hold,
   Tree,
   Verdict,
   screen,
   wire::{
      self,
      Op,
   },
};

velacord_sdk::options! {
   tell_when_kept = switch(off),
      "Tell me when I stayed online",
      "Show a short message each time Discord tried to set you idle";
}

velacord_sdk::memory! {
   CHOSEN: String = "online".to_owned();
}

fn status_of(presence: &Tree) -> Option<String> {
   presence.text("status")
}

fn stepped_away(presence: &Tree) -> bool {
   let afk = presence.truth("afk").unwrap_or(false);
   let since = presence.id("since").unwrap_or(0);
   afk || since > 0
}

struct CustomIdle;

#[velacord_sdk::plugin(
   options: Options,
   description: "Keeps your chosen status when you step away, instead of letting Discord set you idle",
   warning: "Others do not see that you are away. Discord also treats you as active, so it may not send push messages to your phone while you are away",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CustomIdle {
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
      let Some(status) = status_of(&presence) else {
         return Verdict::Keep;
      };
      if !stepped_away(&presence) {
         CHOSEN.set(status);
         return Verdict::Keep;
      }
      if status != "idle" {
         return Verdict::Keep;
      }
      let chosen = CHOSEN.with_borrow(Clone::clone);
      if chosen == "idle" {
         return Verdict::Keep;
      }
      let changed = presence.change("status", &format!("\"{chosen}\""))
         && presence.change("since", "0")
         && presence.change("afk", "false");
      if !changed {
         return Verdict::Keep;
      }
      if Options::load().tell_when_kept {
         screen::toast(
            "You stepped away, so Discord tried to set you idle. Your status stays as you chose it.",
         );
      }
      Verdict::Swap(presence.json(false))
   }

   async fn changed(_key: OptionsKey, options: Options) {
      if options.tell_when_kept {
         screen::toast("You will see a message when you are kept online");
      } else {
         screen::toast("No more messages when you are kept online");
      }
   }
}
