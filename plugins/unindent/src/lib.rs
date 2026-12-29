use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   screen,
   typing::{
      self,
      Moment,
   },
};

const FENCE: &str = "```";

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "tellMe",
      title = "Tell me when it trims",
      about = "Show a short note each time a code block was trimmed",
      usual = true
   )]
   tell_me: bool,
}

thread_local! {
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
   static TELL_ME: RefCell<Option<bool>> = const { RefCell::new(None) };
}

fn indent_of(line: &str) -> usize {
   line
      .chars()
      .take_while(|character| *character == ' ' || *character == '\t')
      .count()
}

fn trim_block(body: &str) -> String {
   let lines = body.split('\n').collect::<Vec<_>>();
   let common = lines
      .iter()
      .filter(|line| !line.trim().is_empty())
      .map(|line| indent_of(line))
      .min()
      .unwrap_or(0);
   if common == 0 {
      return body.to_owned();
   }
   lines
      .iter()
      .map(|line| {
         line
            .chars()
            .skip(common.min(indent_of(line)))
            .collect::<String>()
      })
      .collect::<Vec<_>>()
      .join("\n")
}

fn unindent(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   let mut rest = text;
   while let Some(start) = rest.find(FENCE) {
      let after_open = &rest[start + FENCE.len()..];
      let Some(end) = after_open.find(FENCE) else {
         break;
      };
      out.push_str(&rest[..start + FENCE.len()]);
      let inside = &after_open[..end];
      match inside.split_once('\n') {
         Some((language, body)) => {
            out.push_str(language);
            out.push('\n');
            out.push_str(&trim_block(body));
         },
         None => out.push_str(inside),
      }
      out.push_str(FENCE);
      rest = &after_open[end + FENCE.len()..];
   }
   out.push_str(rest);
   out
}

fn tell_me() -> bool {
   TELL_ME.with_borrow_mut(|cached| *cached.get_or_insert_with(|| Options::load().tell_me))
}

struct Unindent;

#[velacord_sdk::plugin(
   options: Options,
   description: "Removes extra indentation from code blocks in messages you send",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Unindent {
   async fn start() -> Result<(), String> {
      HOOK.set(Some(typing::follow(0u32, Moment::Send)?));
      Ok(())
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      if !text.contains(FENCE) {
         return Verdict::Keep;
      }
      let trimmed = unindent(&text);
      if trimmed == text {
         return Verdict::Keep;
      }
      if tell_me() {
         screen::toast("Extra indentation removed from your code");
      }
      Verdict::Swap(trimmed)
   }

   async fn changed(_key: OptionsKey, options: Options) {
      TELL_ME.set(Some(options.tell_me));
   }
}
