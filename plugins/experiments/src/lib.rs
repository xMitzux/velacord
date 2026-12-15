use std::cell::RefCell;

use exports::velacord::plugin::{
   rewrite_handler::Verdict,
   ui_handler::Event as UiEvent,
};
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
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
      Kind as JsonKind,
      Value,
   },
   rewrite::intercept,
   settings::{
      Kind,
      Spec,
      define,
      request_restart,
   },
   storage,
   types::Place,
   ui::{
      Align,
      Button,
      ButtonStyle,
      Card,
      Component,
      Input,
      InputStyle,
      Mounted,
      Node,
      Space,
      Stack,
      Stat,
      Text,
      TextStyle,
      UiError,
      copy,
      open_page,
      toast,
   },
};
use velacord_sdk::Event;

const OVERRIDES_KEY: &str = "overrides";
const OPEN_KEY: &str = "openExperiments";

const PAGE: u32 = 0;
const NAME_INPUT: u32 = 1;
const BUCKET_INPUT: u32 = 2;
const ADD: u32 = 3;
const COPY_LIST: u32 = 4;
const READY_HOOK: u32 = 5;
const RESPONSE_HOOK: u32 = 6;
const REMOVE_BASE: u32 = 1000;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Override {
   label:  String,
   hash:   u64,
   bucket: i64,
}

struct Page {
   _mounted: Mounted,
   _root:    Node,
   list:     Node,
   rows:     Vec<Node>,
   summary:  Node,
}

#[derive(Default)]
struct State {
   _hook:        Option<Subscription>,
   _interceptor: Option<Interceptor>,
   received:     Vec<(u64, i64)>,
   page:         Option<Page>,
   name:         String,
   bucket:       String,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn murmur3(text: &str) -> u32 {
   const C1: u32 = 0xcc9e_2d51;
   const C2: u32 = 0x1b87_3593;
   let bytes = text.as_bytes();
   let mut hash = 0u32;
   let chunks = bytes.chunks_exact(4);
   let tail = chunks.remainder();
   for chunk in chunks {
      let mut block = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
      block = block.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
      hash ^= block;
      hash = hash.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
   }
   if !tail.is_empty() {
      let mut block = 0u32;
      for (at, byte) in tail.iter().enumerate() {
         block |= u32::from(*byte) << (8 * at);
      }
      block = block.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
      hash ^= block;
   }
   hash ^= u32::try_from(bytes.len()).unwrap_or(u32::MAX);
   hash ^= hash >> 16;
   hash = hash.wrapping_mul(0x85eb_ca6b);
   hash ^= hash >> 13;
   hash = hash.wrapping_mul(0xc2b2_ae35);
   hash ^ (hash >> 16)
}

fn overrides() -> Vec<Override> {
   storage::get(OVERRIDES_KEY)
      .and_then(|json| Vec::<Override>::parse(&json))
      .unwrap_or_default()
}

fn save(list: &[Override]) -> bool {
   storage::set(OVERRIDES_KEY, &list.to_json()).is_ok()
}

fn bucket_of(entry: &Value) -> Option<i64> {
   entry.items().get(2).and_then(|bucket| bucket.integer())
}

fn hash_of(entry: &Value) -> Option<u64> {
   entry.items().first().and_then(|hash| hash.unsigned())
}

fn rewritten_entry(entry: &Value, bucket: i64) -> String {
   let mut parts = entry.items().iter().map(|part| part.to_text()).collect::<Vec<_>>();
   if parts.len() < 3 {
      return entry.to_text();
   }
   parts[2] = bucket.to_string();
   format!("[{}]", parts.join(","))
}

fn fresh_entry(item: &Override) -> String {
   format!("[{},0,{},-1,0,0,0,0]", item.hash, item.bucket)
}

fn apply(assignments: &Value, wanted: &[Override]) -> Option<String> {
   if assignments.kind() != JsonKind::Array {
      return None;
   }
   let entries = assignments.items();
   let mut seen = Vec::new();
   let mut parts = Vec::with_capacity(entries.len() + wanted.len());
   for entry in &entries {
      let hash = hash_of(entry);
      match wanted.iter().find(|item| Some(item.hash) == hash) {
         Some(item) => {
            seen.push(item.hash);
            parts.push(rewritten_entry(entry, item.bucket));
         },
         None => parts.push(entry.to_text()),
      }
   }
   for item in wanted.iter().filter(|item| !seen.contains(&item.hash)) {
      parts.push(fresh_entry(item));
   }
   Some(format!("[{}]", parts.join(",")))
}

fn remember_received(assignments: &Value) {
   let received = assignments
      .items()
      .iter()
      .filter_map(|entry| Some((hash_of(entry)?, bucket_of(entry)?)))
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.received = received);
}

fn patch(holder: &Value, key: &str) {
   let Some(assignments) = holder.get(key) else {
      return;
   };
   remember_received(&assignments);
   let wanted = overrides();
   if wanted.is_empty() {
      return;
   }
   if let Some(json) = apply(&assignments, &wanted) {
      holder.set(key, &json);
   }
}

fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

fn text(value: String, style: TextStyle) -> Component {
   Component::Text(Text {
      value,
      style,
      color: None,
   })
}

fn button(label: &str, style: ButtonStyle) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   })
}

fn input(placeholder: &str) -> Component {
   Component::Input(Input {
      initial:     String::new(),
      placeholder: placeholder.to_owned(),
      style:       InputStyle::Plain,
      multiline:   false,
   })
}

const VIOLET: u32 = 0x7C_5CF6;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF6_C453;

fn card(title: Option<&str>, accent: Option<u32>) -> Result<Node, UiError> {
   Node::create_card(PAGE, &Card {
      title: title.map(str::to_owned),
      accent,
   })
   .or_else(|_| {
      let fallback = Node::create(PAGE, &Component::Column(stack(Space::Sm, Align::Stretch)))?;
      if let Some(title) = title {
         fallback.insert(&Node::create(PAGE, &text(title.to_owned(), TextStyle::Heading))?, None);
      }
      Ok(fallback)
   })
}

fn summary_stat() -> Stat {
   let count = STATE.with_borrow(|state| state.received.len());
   Stat {
      label:  "Experiments from Discord".to_owned(),
      value:  if count == 0 { "\u{2014}".to_owned() } else { count.to_string() },
      hint:   Some(if count == 0 {
         "It arrives when Discord connects".to_owned()
      } else {
         "given to this account".to_owned()
      }),
      accent: Some(VIOLET),
   }
}

fn summary_text() -> String {
   let count = STATE.with_borrow(|state| state.received.len());
   match count {
      0 => "No experiment data yet. It arrives when Discord connects.".to_owned(),
      1 => "Discord gave this account 1 experiment.".to_owned(),
      many => format!("Discord gave this account {many} experiments."),
   }
}

fn override_row(index: u32, item: &Override) -> Result<Node, UiError> {
   let row = Node::create(PAGE, &Component::Row(stack(Space::Md, Align::Center)))?;
   let column = Node::create(PAGE, &Component::Column(stack(Space::Xs, Align::Start)))?;
   column.insert(&Node::create(PAGE, &text(item.label.clone(), TextStyle::Label))?, None);
   let received = STATE.with_borrow(|state| {
      state.received.iter().find(|(hash, _)| *hash == item.hash).map(|(_, bucket)| *bucket)
   });
   let detail = match received {
      Some(bucket) => format!("Treatment {} (Discord gave you {bucket}) · ID {}", item.bucket, item.hash),
      None => format!("Treatment {} · ID {}", item.bucket, item.hash),
   };
   column.insert(&Node::create(PAGE, &text(detail, TextStyle::Muted))?, None);
   row.insert(&column, None);
   row.insert(
      &Node::create(REMOVE_BASE + index, &button("Remove override", ButtonStyle::Danger))?,
      None,
   );
   Ok(row)
}

fn fill_list() -> Result<(), UiError> {
   let list = overrides();
   let summary = summary_text();
   let stat = summary_stat();
   STATE.with_borrow_mut(|state| {
      let Some(page) = state.page.as_mut() else {
         return Ok(());
      };
      page
         .summary
         .update_stat(&stat)
         .or_else(|_| page.summary.update(&text(summary, TextStyle::Label)))?;
      for row in page.rows.drain(..) {
         page.list.remove(&row);
      }
      if list.is_empty() {
         let empty = Node::create(PAGE, &text("No overrides yet. Add one above.".to_owned(), TextStyle::Muted))?;
         page.list.insert(&empty, None);
         page.rows.push(empty);
      }
      for (index, item) in list.iter().enumerate() {
         if index > 0 {
            let line = Node::create(PAGE, &Component::Divider)?;
            page.list.insert(&line, None);
            page.rows.push(line);
         }
         let row = override_row(u32::try_from(index).unwrap_or(0), item)?;
         page.list.insert(&row, None);
         page.rows.push(row);
      }
      Ok(())
   })
}

fn build_page() -> Result<Page, UiError> {
   let root = Node::create(PAGE, &Component::Column(stack(Space::Md, Align::Stretch)))?;
   let overview = card(Some("Experiments"), Some(VIOLET))?;
   let summary = Node::create_stat(PAGE, &summary_stat())
      .or_else(|_| Node::create(PAGE, &text(summary_text(), TextStyle::Label)))?;
   overview.insert(&summary, None);
   overview.insert(
      &Node::create(
         PAGE,
         &text(
            "Pick the treatment Discord should use for an experiment. Changes apply after a restart. Features that also need the server stay off."
               .to_owned(),
            TextStyle::Muted,
         ),
      )?,
      None,
   );
   root.insert(&overview, None);
   let adder = card(Some("Add an override"), Some(BLUE))?;
   let add = Node::create(PAGE, &Component::Row(Stack {
      gap:   Space::Sm,
      align: Align::Center,
      wrap:  true,
   }))?;
   add.insert(&Node::create(NAME_INPUT, &input("Experiment name or ID"))?, None);
   add.insert(&Node::create(BUCKET_INPUT, &input("Treatment, like 1"))?, None);
   add.insert(&Node::create(ADD, &button("Add override", ButtonStyle::Primary))?, None);
   adder.insert(&add, None);
   root.insert(&adder, None);
   let yours = card(Some("Your overrides"), Some(GOLD))?;
   let list = Node::create(PAGE, &Component::Column(stack(Space::Sm, Align::Stretch)))?;
   yours.insert(&list, None);
   root.insert(&yours, None);
   let footer = Node::create(PAGE, &Component::Row(stack(Space::Sm, Align::Center)))?;
   footer.insert(
      &Node::create(COPY_LIST, &button("Copy my experiment list", ButtonStyle::Secondary))?,
      None,
   );
   root.insert(&footer, None);
   let mounted = open_page("Experiments", &root)?;
   Ok(Page {
      _mounted: mounted,
      _root: root,
      list,
      rows: Vec::new(),
      summary,
   })
}

fn open() {
   STATE.with_borrow_mut(|state| {
      state.page = None;
      state.name.clear();
      state.bucket.clear();
   });
   match build_page() {
      Ok(page) => {
         STATE.with_borrow_mut(|state| state.page = Some(page));
         if fill_list().is_err() {
            toast("Could not show your overrides");
         }
      },
      Err(_) => toast("Could not open the experiments page"),
   }
}

fn changed(message: &str) {
   request_restart();
   toast(message);
   if fill_list().is_err() {
      toast("Could not show your overrides");
   }
}

fn add_override() {
   let (name, bucket) = STATE.with_borrow(|state| (state.name.trim().to_owned(), state.bucket.trim().to_owned()));
   if name.is_empty() {
      toast("Type an experiment name or ID first");
      return;
   }
   let Ok(bucket) = bucket.parse::<i64>() else {
      toast("The treatment must be a whole number, like 1");
      return;
   };
   if !(-1..=1000).contains(&bucket) {
      toast("The treatment must be between -1 and 1000");
      return;
   }
   let hash = name
      .parse::<u32>()
      .map_or_else(|_| u64::from(murmur3(&name)), u64::from);
   let mut list = overrides();
   list.retain(|item| item.hash != hash);
   list.push(Override {
      label: name,
      hash,
      bucket,
   });
   if save(&list) {
      changed("Override saved. Restart Discord to use it");
   } else {
      toast("Could not save the override");
   }
}

fn remove_override(index: usize) {
   let mut list = overrides();
   if index >= list.len() {
      toast("That override is already gone");
      return;
   }
   list.remove(index);
   if save(&list) {
      changed("Override removed. Restart Discord to undo it");
   } else {
      toast("Could not remove the override");
   }
}

fn copy_list() {
   let lines = STATE.with_borrow(|state| {
      state
         .received
         .iter()
         .map(|(hash, bucket)| format!("{hash}: treatment {bucket}"))
         .collect::<Vec<_>>()
   });
   if lines.is_empty() {
      toast("No experiment data yet. Restart Discord and try again");
      return;
   }
   copy(&lines.join("\n"));
   toast("Experiment list copied");
}

struct Experiments;

#[velacord_sdk::plugin(
   grants: [rewrite, discord_write],
   description: "Lets you pick the treatment Discord uses for any experiment on your account",
   warning: "Experiments can break parts of Discord. Your overrides are saved on this PC",
   version: "1.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Experiments {
   async fn init() -> Result<(), String> {
      define(&[Spec {
         key:         OPEN_KEY.to_owned(),
         title:       "Open experiments".to_owned(),
         description: Some("Add or remove experiment overrides".to_owned()),
         kind:        Kind::Button(None),
      }]);
      let hook = intercept(READY_HOOK, Event::Ready.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })
      .map_err(|err| err.name().to_owned())?;
      let interceptor = intercept_responses(RESPONSE_HOOK, &Route {
         method:   Some(Method::Get),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/experiments".to_owned(),
            suffix: None,
         }),
      });
      STATE.with_borrow_mut(|state| {
         state._hook = Some(hook);
         state._interceptor = Some(interceptor);
      });
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> Verdict {
      if tag == READY_HOOK {
         patch(&payload.json(), "experiments");
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(
      tag: u32,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if tag != RESPONSE_HOOK || !(200..300).contains(&status) {
         return None;
      }
      patch(&body.json()?, "assignments");
      None
   }

   async fn setting_pressed(key: String) {
      if key == OPEN_KEY {
         open();
      }
   }

   async fn ui_event(tag: u32, event: UiEvent, _place: Place) {
      match (tag, event) {
         (PAGE, UiEvent::Dismissed) => STATE.with_borrow_mut(|state| state.page = None),
         (NAME_INPUT, UiEvent::Input(value)) => STATE.with_borrow_mut(|state| state.name = value),
         (BUCKET_INPUT, UiEvent::Input(value)) => STATE.with_borrow_mut(|state| state.bucket = value),
         (NAME_INPUT, UiEvent::Submit(value)) => {
            STATE.with_borrow_mut(|state| state.name = value);
            add_override();
         },
         (BUCKET_INPUT, UiEvent::Submit(value)) => {
            STATE.with_borrow_mut(|state| state.bucket = value);
            add_override();
         },
         (ADD, UiEvent::Press) => add_override(),
         (COPY_LIST, UiEvent::Press) => copy_list(),
         (tag, UiEvent::Press) if tag >= REMOVE_BASE => remove_override((tag - REMOVE_BASE) as usize),
         _ => {},
      }
   }
}
