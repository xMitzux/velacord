use proc_macro2::TokenStream;
use quote::quote;

pub struct Export {
   pub interface: &'static str,
   pub uses:      &'static [&'static str],
   pub methods:   &'static [&'static str],
   pub guest:     TokenStream,
}

macro_rules! exports {
   ($($interface:literal uses [$($uses:literal)*] for [$($method:literal)*] { $($guest:tt)* })*) => {
      vec![$(Export {
         interface: $interface,
         uses:      &[$($uses),*],
         methods:   &[$($method),*],
         guest:     quote!($($guest)*),
      }),*]
   };
}

pub fn exports() -> Vec<Export> {
   exports! {
      "plugin" uses ["base"] for ["start" "later"] {
         async fn start() -> Result<(), String> {
            before_start();
            guest::start::<Own>().await
         }

         async fn later(tag: u32, about: u64) {
            guest::later::<Own>(tag, about).await;
         }
      }
      "on-stop" uses [] for ["stop"] {
         async fn stop() {
            Own::stop().await;
         }
      }
      "on-account" uses ["base"] for ["account"] {
         async fn account(me: u64) {
            Own::account(me).await;
         }
      }
      "on-options" uses ["base" "options"] for ["changed" "pressed"] {
         async fn changed(key: String, value: api::options::Value) {
            guest::changed::<Own>(key, value).await;
         }

         async fn pressed(key: String) {
            Own::pressed(key).await;
         }
      }
      "on-command" uses ["base" "commands"] for ["run"] {
         async fn run(tag: u32, call: api::commands::Call) -> api::commands::Answer {
            guest::run::<Own>(tag, call).await
         }
      }
      "on-hints" uses ["base" "commands"] for ["hints"] {
         async fn hints(
            tag: u32,
            call: api::commands::Call,
            field: String,
            typed: String,
         ) -> Vec<api::commands::Hint> {
            guest::hints::<Own>(tag, call, field, typed).await
         }
      }
      "on-touch" uses ["base" "view"] for ["touched"] {
         async fn touched(tag: u32, touch: api::view::Touch, spot: api::base::Spot) {
            guest::touched::<Own>(tag, touch, spot).await;
         }
      }
      "on-draw" uses ["base" "marks"] for ["draw"] {
         fn draw(tag: u32, about: u64) -> Option<api::marks::Drawing> {
            guest::draw::<Own>(tag, about)
         }
      }
      "on-menu" uses ["base" "data" "menus" "view"]
         for ["message_chosen" "row_chosen" "gif_chosen" "emoji_chosen" "sticker_chosen"]
      {
         async fn chosen(tag: u32, child: Option<u32>, subject: api::menus::Subject) {
            guest::chosen::<Own>(tag, child, subject).await;
         }
      }
      "on-menu-open" uses ["base" "data" "menus" "view"]
         for ["message_fits" "row_fits" "row_children"]
      {
         fn fits(tag: u32, subject: api::menus::Subject) -> bool {
            guest::fits::<Own>(tag, &subject)
         }

         fn children(tag: u32, subject: api::menus::Subject) -> Vec<api::view::Choice> {
            guest::children::<Own>(tag, &subject)
         }
      }
      "on-tap" uses ["base" "chat" "data"] for ["tapped"] {
         fn tapped(tag: u32, message: api::data::Tree) -> Option<api::chat::Gesture> {
            guest::tapped::<Own>(tag, &message)
         }
      }
      "on-join" uses ["base"] for ["may_join"] {
         fn may_join(tag: u32, channel: u64) -> bool {
            guest::may_join::<Own>(tag, channel)
         }
      }
      "on-event" uses ["base" "data"] for ["heard"] {
         async fn heard(tag: u32, event: String, data: api::data::Tree) {
            guest::heard::<Own>(tag, event, data).await;
         }
      }
      "on-event-first" uses ["base" "data"] for ["passes"] {
         fn passes(tag: u32, event: String, data: api::data::Tree) -> bool {
            guest::passes::<Own>(tag, event, data)
         }
      }
      "on-answer" uses ["base" "data" "rest"] for ["answered"] {
         async fn answered(
            tag: u32,
            request: api::rest::Request,
            status: u16,
            body: api::data::Tree,
         ) {
            guest::answered::<Own>(tag, request, status, body).await;
         }
      }
      "on-request" uses ["base" "data" "rest"] for ["asked"] {
         fn asked(
            tag: u32,
            request: api::rest::Request,
            body: api::data::Tree,
         ) -> api::base::Verdict {
            guest::asked::<Own>(tag, request, &body)
         }
      }
      "on-held-answer" uses ["base" "data" "rest"] for ["held"] {
         async fn held(
            tag: u32,
            request: api::rest::Request,
            status: u16,
            body: api::data::Tree,
         ) -> Option<(u16, String)> {
            guest::held::<Own>(tag, request, status, body).await
         }
      }
      "on-typing" uses ["base" "typing"]
         for ["before_send" "before_key" "before_paste" "before_emoji" "before_sticker"]
      {
         fn before(
            tag: u32,
            input: api::typing::Input,
            spot: api::base::Spot,
         ) -> api::base::Verdict {
            guest::before::<Own>(tag, input, spot)
         }
      }
      "on-wire" uses ["base"] for ["leaving"] {
         fn leaving(tag: u32, op: u32, json: String) -> api::base::Verdict {
            guest::leaving::<Own>(tag, op, json)
         }
      }
      "on-groups" uses ["base" "lists"] for ["folded" "wished"] {
         async fn folded(key: u64, closed: bool) {
            Own::folded(key, closed).await;
         }

         async fn wished(key: u64, wish: api::lists::GroupWish) {
            Own::wished(key, wish).await;
         }
      }
      "on-theme" uses ["glass" "looks"] for ["theme"] {
         async fn theme(theme: api::glass::DiscordTheme) {
            Own::theme(theme).await;
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use std::{
      collections::BTreeMap,
      fs,
      path::Path,
   };

   use super::*;

   fn interfaces() -> BTreeMap<String, String> {
      let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../api");
      let files = fs::read_dir(folder).expect("the api folder");
      let mut found = BTreeMap::new();
      for file in files {
         let text = fs::read_to_string(file.expect("a file").path()).expect("a wit file");
         for part in text.split("\ninterface ").skip(1) {
            let (name, rest) = part.split_once(" {").expect("a body");
            let body = rest.split("\n}").next().unwrap_or_default();
            found.insert(name.to_owned(), body.to_owned());
         }
      }
      found
   }

   fn uses(all: &BTreeMap<String, String>, name: &str, found: &mut Vec<String>) {
      for line in all[name].lines() {
         let used = line.trim().strip_prefix("use ");
         if let Some((used, _)) = used.and_then(|used| used.split_once(".{")) {
            if !found.iter().any(|known| known == used) {
               found.push(used.to_owned());
               uses(all, used, found);
            }
         }
      }
   }

   #[test]
   fn the_table_and_the_interface_say_the_same() {
      let all = interfaces();
      let exports = exports();
      for export in &exports {
         let mut used = Vec::new();
         uses(&all, export.interface, &mut used);
         used.sort();
         assert_eq!(export.uses, used, "{}", export.interface);
         let calls = all[export.interface]
            .lines()
            .filter_map(|line| line.trim().split_once(": "))
            .filter(|(_, ty)| ty.starts_with("func(") || ty.starts_with("async func("));
         let guest = export.guest.to_string();
         for (name, ty) in calls {
            let start = if ty.starts_with("async") {
               "async fn"
            } else {
               "fn"
            };
            let written = format!("{start} {} (", name.replace('-', "_"));
            assert!(guest.contains(&written), "{written} in {guest}");
         }
      }
      let named = all.keys().filter(|name| name.starts_with("on-"));
      assert_eq!(named.count() + 1, exports.len());
   }
}
