use std::cell::RefCell;

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   json::{
      Kind,
      Value,
   },
   rewrite::{
      intercept,
      set_content,
   },
   ui::toast,
};
use velacord_sdk::{
   Api,
   Event,
};

const FENCE: &str = "```";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Look {
   #[choice(value = "lines", label = "Drawn lines")]
   Lines,
   #[choice(value = "plain", label = "Plain characters")]
   Plain,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "look",
      title = "Table borders",
      description = "Drawn lines look neater, plain characters are easier to copy",
      default = Look::Lines
   )]
   look: Look,
}

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Created,
   Updated,
   History,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
   Left,
   Center,
   Right,
}

#[derive(Default)]
struct State {
   hooks:        Vec<Subscription>,
   interceptors: Vec<Interceptor>,
   look:         Option<Look>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn look() -> Look {
   STATE.with_borrow_mut(|state| *state.look.get_or_insert_with(|| Options::load().look))
}

fn cells(line: &str) -> Vec<String> {
   let trimmed = line.trim();
   let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
   let inner = inner.strip_suffix('|').unwrap_or(inner);
   let mut found = Vec::new();
   let mut current = String::new();
   let mut escaped = false;
   for letter in inner.chars() {
      if escaped {
         current.push(letter);
         escaped = false;
      } else if letter == '\\' {
         escaped = true;
      } else if letter == '|' {
         found.push(current.trim().to_owned());
         current.clear();
      } else {
         current.push(letter);
      }
   }
   found.push(current.trim().to_owned());
   found
}

fn alignments(line: &str) -> Option<Vec<Align>> {
   if !line.contains('|') && !line.trim_start().starts_with('-') {
      return None;
   }
   let parts = cells(line);
   if parts.is_empty() {
      return None;
   }
   parts
      .iter()
      .map(|part| {
         let dashes = part.trim_matches(':');
         if dashes.len() < 3 || !dashes.chars().all(|letter| letter == '-') {
            return None;
         }
         Some(match (part.starts_with(':'), part.ends_with(':')) {
            (true, true) => Align::Center,
            (false, true) => Align::Right,
            _ => Align::Left,
         })
      })
      .collect()
}

fn width(text: &str) -> usize {
   text.chars().count()
}

fn pad(text: &str, size: usize, align: Align) -> String {
   let gap = size.saturating_sub(width(text));
   let (before, after) = match align {
      Align::Left => (0, gap),
      Align::Right => (gap, 0),
      Align::Center => (gap / 2, gap - gap / 2),
   };
   format!("{}{text}{}", " ".repeat(before), " ".repeat(after))
}

fn draw(header: &[String], aligns: &[Align], rows: &[Vec<String>], look: Look) -> String {
   let columns = aligns.len();
   let fit = |row: &[String]| {
      (0..columns)
         .map(|column| row.get(column).cloned().unwrap_or_default().replace('`', "'"))
         .collect::<Vec<_>>()
   };
   let header = fit(header);
   let rows = rows.iter().map(|row| fit(row)).collect::<Vec<_>>();
   let sizes = (0..columns)
      .map(|column| {
         rows.iter()
            .map(|row| width(&row[column]))
            .chain([width(&header[column])])
            .max()
            .unwrap_or(0)
            .max(1)
      })
      .collect::<Vec<_>>();
   let (bar, rule, cross) = match look {
      Look::Lines => ("│", "─", "┼"),
      Look::Plain => ("|", "-", "+"),
   };
   let line = |row: &[String]| {
      row.iter()
         .enumerate()
         .map(|(column, text)| pad(text, sizes[column], aligns[column]))
         .collect::<Vec<_>>()
         .join(&format!(" {bar} "))
   };
   let divider = sizes
      .iter()
      .map(|size| rule.repeat(*size))
      .collect::<Vec<_>>()
      .join(&format!("{rule}{cross}{rule}"));
   let mut out = vec![FENCE.to_owned(), line(&header), divider];
   out.extend(rows.iter().map(|row| line(row)));
   out.push(FENCE.to_owned());
   out.join("\n")
}

fn render_tables(content: &str, look: Look) -> Option<String> {
   if !content.contains('|') || !content.contains("---") {
      return None;
   }
   let lines = content.lines().collect::<Vec<_>>();
   let mut out = Vec::with_capacity(lines.len());
   let mut in_code = false;
   let mut changed = false;
   let mut at = 0;
   while at < lines.len() {
      let current = lines[at];
      if current.trim_start().starts_with(FENCE) {
         in_code = !in_code;
         out.push(current.to_owned());
         at += 1;
         continue;
      }
      let table = (!in_code && current.contains('|'))
         .then(|| lines.get(at + 1).and_then(|next| alignments(next)))
         .flatten()
         .filter(|aligns| cells(current).len() == aligns.len() && aligns.len() >= 2);
      let Some(aligns) = table else {
         out.push(current.to_owned());
         at += 1;
         continue;
      };
      let header = cells(current);
      let mut rows = Vec::new();
      let mut next = at + 2;
      while let Some(row) = lines.get(next).filter(|row| row.contains('|') && !row.trim().is_empty()) {
         rows.push(cells(row));
         next += 1;
      }
      out.push(draw(&header, &aligns, &rows, look));
      changed = true;
      at = next;
   }
   changed.then(|| out.join("\n"))
}

fn json_text(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         control if u32::from(control) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(control))),
         other => out.push(other),
      }
   }
   out.push('"');
   out
}

fn rewrite_message(message: &Value, look: Look) -> bool {
   let Some(content) = message.get("content").and_then(|content| content.text()) else {
      return false;
   };
   let Some(drawn) = render_tables(&content, look) else {
      return false;
   };
   message.set("content", &json_text(&drawn))
}

struct MarkdownTables;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   settings: Options,
   tags: Hook,
   description: "Shows tables written with | and --- in messages as neat, lined up tables",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MarkdownTables {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(Hook::Created.into(), Event::MessageCreate.name(), all)
            .map_err(|_| "This Discord version doesn't let plugins change new messages".to_owned())?,
         intercept(Hook::Updated.into(), Event::MessageUpdate.name(), all)
            .map_err(|_| "This Discord version doesn't let plugins change edited messages".to_owned())?,
      ];
      let interceptors = vec![intercept_responses(Hook::History.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Messages.into(),
      })];
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.interceptors = interceptors;
      });
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let Some(content) = payload.content() else {
         return Verdict::Keep;
      };
      if let Some(drawn) = render_tables(&content, look()) {
         let _ = set_content(payload, &drawn);
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if !(200..300).contains(&status) {
         return None;
      }
      let list = Value::parse(&body.text()?)?;
      if list.kind() != Kind::Array {
         return None;
      }
      let look = look();
      let items = list.items();
      let mut changed = false;
      for message in &items {
         changed |= rewrite_message(message, look);
      }
      changed.then(|| {
         Response {
            status,
            body: format!("[{}]", items.iter().map(Value::to_text).collect::<Vec<_>>().join(",")),
         }
      })
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.look = Some(options.look));
      toast("Saved. Tables in messages that load from now on use the new borders");
   }
}
