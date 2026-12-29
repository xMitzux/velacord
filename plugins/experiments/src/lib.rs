use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Tree,
   Trouble,
   data,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      Control,
      OptionRow,
   },
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
   screen::{
      self,
      Shown,
   },
   store,
   view::{
      self,
      Align,
      Button,
      ButtonLook,
      Card,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Part,
      Stack,
      Stat,
      Words,
   },
};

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
   _mounted: Shown,
   _root:    Node,
   list:     Node,
   rows:     Vec<Node>,
   summary:  Node,
}

#[derive(Default)]
struct State {
   _hook:        Option<Listener>,
   _interceptor: Option<rest::Watch>,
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
      hash = hash
         .rotate_left(13)
         .wrapping_mul(5)
         .wrapping_add(0xe654_6b64);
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
   store::load::<Vec<Override>>(OVERRIDES_KEY).unwrap_or_default()
}

fn save(list: &[Override]) -> bool {
   store::save(OVERRIDES_KEY, list).is_ok()
}

fn bucket_of(entry: &Tree) -> Option<i64> {
   entry.items().get(2).and_then(|bucket| bucket.as_whole())
}

fn hash_of(entry: &Tree) -> Option<u64> {
   entry.items().first().and_then(|hash| hash.as_id())
}

fn rewritten_entry(entry: &Tree, bucket: i64) -> String {
   let mut parts = entry
      .items()
      .iter()
      .map(|part| part.json(false))
      .collect::<Vec<_>>();
   if parts.len() < 3 {
      return entry.json(false);
   }
   parts[2] = bucket.to_string();
   format!("[{}]", parts.join(","))
}

fn fresh_entry(item: &Override) -> String {
   format!("[{},0,{},-1,0,0,0,0]", item.hash, item.bucket)
}

fn apply(assignments: &Tree, wanted: &[Override]) -> Option<String> {
   if assignments.sort() != data::Kind::List {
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
         None => parts.push(entry.json(false)),
      }
   }
   for item in wanted.iter().filter(|item| !seen.contains(&item.hash)) {
      parts.push(fresh_entry(item));
   }
   Some(format!("[{}]", parts.join(",")))
}

fn remember_received(assignments: &Tree) {
   let received = assignments
      .items()
      .iter()
      .filter_map(|entry| Some((hash_of(entry)?, bucket_of(entry)?)))
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.received = received);
}

fn patch(holder: &Tree, key: &str) {
   let Some(assignments) = holder.field(key) else {
      return;
   };
   remember_received(&assignments);
   let wanted = overrides();
   if wanted.is_empty() {
      return;
   }
   if let Some(json) = apply(&assignments, &wanted) {
      holder.change(key, &json);
   }
}

fn stack(gap: Gap, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wraps: false,
   }
}

fn text(value: String, style: Lettering) -> Part {
   Part::Words(Words {
      text:      value,
      lettering: style,
      color:     None,
   })
}

fn button(label: &str, style: ButtonLook) -> Part {
   Part::Button(Button {
      label:    label.to_owned(),
      icon:     None,
      look:     style,
      active:   false,
      disabled: false,
   })
}

fn input(placeholder: &str) -> Part {
   Part::Input(Input {
      text:       String::new(),
      hint:       placeholder.to_owned(),
      look:       InputLook::Normal,
      many_lines: false,
   })
}

const VIOLET: u32 = 0x7C_5CF6;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF6_C453;

fn card(title: Option<&str>, accent: Option<u32>) -> Result<Node, Trouble> {
   Node::new(
      PAGE,
      &Part::Card(Card {
         title: title.map(str::to_owned),
         edge:  accent,
      }),
   )
   .or_else(|_| {
      let fallback = Node::new(PAGE, &Part::Column(stack(Gap::Small, Align::Stretch)))?;
      if let Some(title) = title {
         fallback.put(
            &Node::new(PAGE, &text(title.to_owned(), Lettering::Title))?,
            None,
         );
      }
      Ok(fallback)
   })
}

fn summary_stat() -> Stat {
   let count = STATE.with_borrow(|state| state.received.len());
   Stat {
      label: "Experiments from Discord".to_owned(),
      value: if count == 0 {
         "\u{2014}".to_owned()
      } else {
         count.to_string()
      },
      hint:  Some(if count == 0 {
         "It arrives when Discord connects".to_owned()
      } else {
         "given to this account".to_owned()
      }),
      color: Some(VIOLET),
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

fn override_row(index: u32, item: &Override) -> Result<Node, Trouble> {
   let row = Node::new(PAGE, &Part::Row(stack(Gap::Medium, Align::Middle)))?;
   let column = Node::new(PAGE, &Part::Column(stack(Gap::Tiny, Align::Start)))?;
   column.put(
      &Node::new(PAGE, &text(item.label.clone(), Lettering::Label))?,
      None,
   );
   let received = STATE.with_borrow(|state| {
      state
         .received
         .iter()
         .find(|(hash, _)| *hash == item.hash)
         .map(|(_, bucket)| *bucket)
   });
   let detail = match received {
      Some(bucket) => {
         format!(
            "Treatment {} (Discord gave you {bucket}) · ID {}",
            item.bucket, item.hash
         )
      },
      None => format!("Treatment {} · ID {}", item.bucket, item.hash),
   };
   column.put(&Node::new(PAGE, &text(detail, Lettering::Quiet))?, None);
   row.put(&column, None);
   row.put(
      &Node::new(
         REMOVE_BASE + index,
         &button("Remove override", ButtonLook::Danger),
      )?,
      None,
   );
   Ok(row)
}

fn fill_list() -> Result<(), Trouble> {
   let list = overrides();
   let summary = summary_text();
   let stat = summary_stat();
   STATE.with_borrow_mut(|state| {
      let Some(page) = state.page.as_mut() else {
         return Ok(());
      };
      page
         .summary
         .change(&Part::Stat(stat))
         .or_else(|_| page.summary.change(&text(summary, Lettering::Label)))?;
      for row in page.rows.drain(..) {
         page.list.take(&row);
      }
      if list.is_empty() {
         let empty = Node::new(
            PAGE,
            &text(
               "No overrides yet. Add one above.".to_owned(),
               Lettering::Quiet,
            ),
         )?;
         page.list.put(&empty, None);
         page.rows.push(empty);
      }
      for (index, item) in list.iter().enumerate() {
         if index > 0 {
            let line = Node::new(PAGE, &Part::Line)?;
            page.list.put(&line, None);
            page.rows.push(line);
         }
         let row = override_row(u32::try_from(index).unwrap_or(0), item)?;
         page.list.put(&row, None);
         page.rows.push(row);
      }
      Ok(())
   })
}

fn build_page() -> Result<Page, Trouble> {
   let root = Node::new(PAGE, &Part::Column(stack(Gap::Medium, Align::Stretch)))?;
   let overview = card(Some("Experiments"), Some(VIOLET))?;
   let summary = Node::new(PAGE, &Part::Stat(summary_stat()))
      .or_else(|_| Node::new(PAGE, &text(summary_text(), Lettering::Label)))?;
   overview.put(&summary, None);
   overview.put(
      &Node::new(
         PAGE,
         &text(
            "Pick the treatment Discord should use for an experiment. Changes apply after a restart. Features that also need the server stay off."
               .to_owned(),
            Lettering::Quiet,
         ),
      )?,
      None,
   );
   root.put(&overview, None);
   let adder = card(Some("Add an override"), Some(BLUE))?;
   let add = Node::new(
      PAGE,
      &Part::Row(Stack {
         gap:   Gap::Small,
         align: Align::Middle,
         wraps: true,
      }),
   )?;
   add.put(
      &Node::new(NAME_INPUT, &input("Experiment name or ID"))?,
      None,
   );
   add.put(&Node::new(BUCKET_INPUT, &input("Treatment, like 1"))?, None);
   add.put(
      &Node::new(ADD, &button("Add override", ButtonLook::Main))?,
      None,
   );
   adder.put(&add, None);
   root.put(&adder, None);
   let yours = card(Some("Your overrides"), Some(GOLD))?;
   let list = Node::new(PAGE, &Part::Column(stack(Gap::Small, Align::Stretch)))?;
   yours.put(&list, None);
   root.put(&yours, None);
   let footer = Node::new(PAGE, &Part::Row(stack(Gap::Small, Align::Middle)))?;
   footer.put(
      &Node::new(
         COPY_LIST,
         &button("Copy my experiment list", ButtonLook::Second),
      )?,
      None,
   );
   root.put(&footer, None);
   let mounted = screen::open_page("Experiments", &root)?;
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
            screen::toast("Could not show your overrides");
         }
      },
      Err(_) => screen::toast("Could not open the experiments page"),
   }
}

fn changed(message: &str) {
   options::needs_restart(true);
   screen::toast(message);
   if fill_list().is_err() {
      screen::toast("Could not show your overrides");
   }
}

fn add_override() {
   let (name, bucket) =
      STATE.with_borrow(|state| (state.name.trim().to_owned(), state.bucket.trim().to_owned()));
   if name.is_empty() {
      screen::toast("Type an experiment name or ID first");
      return;
   }
   let Ok(bucket) = bucket.parse::<i64>() else {
      screen::toast("The treatment must be a whole number, like 1");
      return;
   };
   if !(-1..=1000).contains(&bucket) {
      screen::toast("The treatment must be between -1 and 1000");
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
      screen::toast("Could not save the override");
   }
}

fn remove_override(index: usize) {
   let mut list = overrides();
   if index >= list.len() {
      screen::toast("That override is already gone");
      return;
   }
   list.remove(index);
   if save(&list) {
      changed("Override removed. Restart Discord to undo it");
   } else {
      screen::toast("Could not remove the override");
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
      screen::toast("No experiment data yet. Restart Discord and try again");
      return;
   }
   screen::copy(&lines.join("\n"));
   screen::toast("Experiment list copied");
}

struct Experiments;

#[velacord_sdk::plugin(
   description: "Lets you pick the treatment Discord uses for any experiment on your account",
   warning: "Experiments can break parts of Discord. Your overrides are saved on this PC",
   version: "1.1.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Experiments {
   async fn start() -> Result<(), String> {
      options::show(&[OptionRow {
         key:     OPEN_KEY.to_owned(),
         title:   "Open experiments".to_owned(),
         about:   Some("Add or remove experiment overrides".to_owned()),
         control: Control::Button(None),
      }]);
      let hook = events::listen_first(READY_HOOK, Event::Ready, Only::ALL)
         .map_err(|err| err.name().to_owned())?;
      let interceptor = rest::hold_answers(
         RESPONSE_HOOK,
         &Route::to(Target::Path("/experiments".to_owned())).only(Method::Get),
      );
      STATE.with_borrow_mut(|state| {
         state._hook = Some(hook);
         state._interceptor = Some(interceptor);
      });
      Ok(())
   }

   fn passes(tag: u32, payload: &Heard) -> bool {
      if tag == READY_HOOK {
         patch(payload, "experiments");
      }
      true
   }

   async fn held(tag: u32, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if tag != RESPONSE_HOOK || !(200..300).contains(&status) {
         return None;
      }
      patch(&body.at("")?, "assignments");
      None
   }

   async fn pressed(key: String) {
      if key == OPEN_KEY {
         open();
      }
   }

   async fn touched(tag: u32, event: view::Touch, _place: Spot) {
      match (tag, event) {
         (PAGE, view::Touch::Closed) => STATE.with_borrow_mut(|state| state.page = None),
         (NAME_INPUT, view::Touch::Typed(value)) => {
            STATE.with_borrow_mut(|state| state.name = value)
         },
         (BUCKET_INPUT, view::Touch::Typed(value)) => {
            STATE.with_borrow_mut(|state| state.bucket = value)
         },
         (NAME_INPUT, view::Touch::Entered(value)) => {
            STATE.with_borrow_mut(|state| state.name = value);
            add_override();
         },
         (BUCKET_INPUT, view::Touch::Entered(value)) => {
            STATE.with_borrow_mut(|state| state.bucket = value);
            add_override();
         },
         (ADD, view::Touch::Pressed) => add_override(),
         (COPY_LIST, view::Touch::Pressed) => copy_list(),
         (tag, view::Touch::Pressed) if tag >= REMOVE_BASE => {
            remove_override((tag - REMOVE_BASE) as usize)
         },
         _ => {},
      }
   }
}
