use velacord_sdk::{
   Spot,
   ToJson as _,
   Tree,
   Verdict,
   app,
   links,
   options,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   screen,
   screen::{
      Fixed,
      Fixture,
      Slot,
   },
   stay,
   store,
   view::{
      Button,
      ButtonLook,
      Part,
      Touch,
   },
};

const SENDING: u32 = 1;
const EYE: u32 = 2;
const SWITCH: &str = "enabled";
const MARKS: &str = "||";
const FILE_MARK: &str = "SPOILER_";
const LONGEST_MESSAGE: usize = 2000;
const OPEN_EYE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linejoin="round"><path d="M2 12Q12 -1 22 12Q12 25 2 12Z"/><circle cx="12" cy="12" r="3"/></svg>"##;
const COVERED_EYE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round"><path d="M2 10Q12 21 22 10"/><path d="M4.5 13L2.5 16M9 15.5L8 19M15 15.5L16 19M19.5 13L21.5 16"/></svg>"##;

velacord_sdk::options! {
   enabled = switch(off),
      "Spoiler mode",
      "Everything you write or upload is covered until someone clicks it";
}

velacord_sdk::memory! {
   static CHAT_BAR: Fixture = Fixture::new(Slot::ComposerActions, EYE);
}

fn eye(covering: bool) -> Part {
   let (label, svg) = if covering {
      ("Your messages go out as spoilers", COVERED_EYE)
   } else {
      ("Your messages go out normally", OPEN_EYE)
   };
   Part::from(
      Button::new(label, ButtonLook::Symbol)
         .drawn(svg)
         .lit(covering),
   )
}

fn switch_to(covering: bool) -> bool {
   let saved = options::change(SWITCH, &options::Value::Switch(covering));
   if !saved {
      app::warn("spoiler-mode: the switch could not be saved");
   }
   saved
}

fn take_over_old_switch() {
   let Some(old) = store::load::<Tree>(SWITCH) else {
      return;
   };
   if old.as_truth().is_none_or(switch_to) {
      store::forget(SWITCH);
   }
}

fn cover_text(post: &Tree) -> bool {
   let Some(text) = post.text("content") else {
      return true;
   };
   if text.trim().is_empty() || text.contains(MARKS) {
      return true;
   }
   let covered = format!("{MARKS}{text}{}{MARKS}", links::room_behind(&text));
   if covered.chars().count() > LONGEST_MESSAGE {
      screen::toast("There's no room left for the spoiler marks");
      return true;
   }
   post.change("content", &covered.to_json())
}

fn cover_files(post: &Tree) -> bool {
   let files = post.list("attachments");
   files.iter().all(|file| {
      match file.text("filename") {
         Some(name) if !name.starts_with(FILE_MARK) => {
            file.change("filename", &format!("{FILE_MARK}{name}").to_json())
         },
         _ => true,
      }
   })
}

struct SpoilerMode;

#[velacord_sdk::plugin(
   options: Options,
   description: "Covers everything you write and upload as a spoiler while the eye button at the message box is on",
   version: "1.4.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SpoilerMode {
   async fn start() -> Result<(), String> {
      take_over_old_switch();
      let forum_posts = Target::Around(("/channels/".to_owned(), "/threads".to_owned()));
      for endpoint in [Endpoint::Messages.into(), forum_posts] {
         stay(rest::hold_requests(
            SENDING,
            &Route::to(endpoint).only(Method::Post),
         ));
      }
      CHAT_BAR.show(true, || eye(Options::load().enabled));
      Ok(())
   }

   fn asked(_tag: u32, _request: Request, body: &Tree) -> Verdict {
      if !Options::load().enabled {
         return Verdict::Keep;
      }
      let Some(root) = body.at("") else {
         return Verdict::Keep;
      };
      let first_post = root.at("message");
      let covered = std::iter::once(&root)
         .chain(&first_post)
         .all(|post| cover_text(post) && cover_files(post));
      if !covered {
         app::warn("spoiler-mode: a message could not be covered, so it was not sent");
         screen::toast("Your message was not sent, because it could not be covered");
         return Verdict::Drop;
      }
      Verdict::Keep
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag != EYE || !matches!(event, Touch::Pressed) {
         return;
      }
      if switch_to(!Options::load().enabled) {
         CHAT_BAR.draw(|| eye(Options::load().enabled));
      } else {
         screen::toast("Couldn't switch Spoiler mode");
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      CHAT_BAR.draw(|| eye(options.enabled));
   }
}
