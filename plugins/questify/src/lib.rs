mod kit;
mod quest;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use quest::{
   Quest,
   Stage,
   left,
};
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   discord::{
      Endpoint,
      Interceptor,
      Pattern,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   types::Place,
   ui::{
      Dialog,
      DialogSize,
      Mounted,
      Node,
      Progress,
      Space,
      TextStyle,
      notify,
      open_dialog,
      toast,
   },
};

const COMMAND: u32 = 1;
const ROOT: u32 = 2;
const WATCH: u32 = 3;
const CHECK_MS: u32 = 5 * 60_000;
const HOUR_MS: u64 = 3_600_000;
const GREEN: u32 = 0x3B_A55D;
const VIOLET: u32 = 0x8B_5CF6;
const GREY: u32 = 0x6D_6F78;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Hide {
   #[choice(value = "none", label = "None")]
   None,
   #[choice(value = "claimed", label = "Claimed quests")]
   Claimed,
   #[choice(value = "all", label = "All quests")]
   All,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Remind {
   #[choice(value = "off", label = "Never")]
   Off,
   #[choice(value = "hours", label = "6 hours before")]
   Hours,
   #[choice(value = "day", label = "1 day before")]
   Day,
   #[choice(value = "days", label = "3 days before")]
   Days,
}

impl Remind {
   const fn before(self) -> Option<u64> {
      match self {
         Self::Off => None,
         Self::Hours => Some(6 * HOUR_MS),
         Self::Day => Some(24 * HOUR_MS),
         Self::Days => Some(72 * HOUR_MS),
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "notify",
      title = "Notify",
      description = "When a new quest shows up and when one is ready to claim",
      default = true
   )]
   notify: bool,
   #[setting(
      key = "remind",
      title = "Remind me before a quest ends",
      description = "Only for quests you accepted and for rewards you didn't claim yet",
      default = Remind::Day
   )]
   remind: Remind,
   #[setting(
      key = "hide",
      title = "Hide",
      description = "Quests to leave off Discord's quests page. /quests still shows them",
      default = Hide::None
   )]
   hide:   Hide,
}

#[derive(Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Known {
   seen:     Vec<String>,
   ready:    Vec<String>,
   #[json(default)]
   reminded: Vec<String>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Board {
   at:     u64,
   quests: Vec<Quest>,
}

struct Page {
   _mounted: Mounted,
   body:     Node,
   list:     Node,
}

#[derive(Default)]
struct State {
   hook:    Option<Interceptor>,
   command: Option<Command>,
   page:    Option<Page>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn board_key(me: u64) -> String {
   format!("quests:{me}")
}

fn known_key(me: u64) -> String {
   format!("known:{me}")
}

fn store(key: &str, json: &str) {
   if let Err(err) = storage::set(key, json) {
      write(Level::Warn, &format!("questify: {key} not saved: {}", err.name()));
   }
}

fn load_board(me: u64) -> Option<Board> {
   storage::get(&board_key(me)).and_then(|json| Board::parse(&json))
}

fn load_known(me: u64) -> Option<Known> {
   storage::get(&known_key(me)).and_then(|json| Known::parse(&json))
}

fn names(quests: &[&Quest]) -> String {
   match quests {
      [quest] if quest.reward.is_empty() => quest.name.clone(),
      [quest] => format!("{}: {}", quest.name, quest.reward),
      many => {
         many
            .iter()
            .map(|quest| quest.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
      },
   }
}

fn announce(new: &[&Quest], ready: &[&Quest]) {
   let title = match (new.len(), ready.len()) {
      (0, 0) => return,
      (1, 0) => "New quest".to_owned(),
      (count, 0) => format!("{count} new quests"),
      (0, 1) => "Quest ready to claim".to_owned(),
      (0, count) => format!("{count} quests ready to claim"),
      (fresh, done) => format!("{fresh} new, {done} ready to claim"),
   };
   let all = new.iter().chain(ready).copied().collect::<Vec<_>>();
   notify(&title, Some(&names(&all)), false);
}

fn compare(quests: &[Quest], me: u64) {
   let stored = load_known(me);
   let first = stored.is_none();
   let mut known = stored.unwrap_or_default();
   let unclaimed = |quest: &&Quest| !quest.claimed;
   let new = quests
      .iter()
      .filter(unclaimed)
      .filter(|quest| !quest.completed && !known.seen.contains(&quest.id))
      .collect::<Vec<_>>();
   let ready = quests
      .iter()
      .filter(unclaimed)
      .filter(|quest| quest.completed && !known.ready.contains(&quest.id))
      .collect::<Vec<_>>();
   if !first && Options::load().notify {
      announce(&new, &ready);
   }
   let ids = |wanted: fn(&Quest) -> bool| {
      quests
         .iter()
         .filter(|quest| wanted(quest))
         .map(|quest| quest.id.clone())
         .collect::<Vec<_>>()
   };
   known.seen = ids(|_| true);
   known.ready = ids(|quest| quest.completed);
   known.reminded.retain(|entry| {
      quests
         .iter()
         .any(|quest| entry.strip_suffix(":claim").unwrap_or(entry) == quest.id)
   });
   store(&known_key(me), &known.to_json());
}

fn keep(board: &Board, me: u64) {
   store(&board_key(me), &board.to_json());
   compare(&board.quests, me);
   redraw();
}

fn remind() {
   let Some(me) = current_user() else { return };
   let Some(before) = Options::load().remind.before() else {
      return;
   };
   let (Some(board), Some(mut known)) = (load_board(me), load_known(me)) else {
      return;
   };
   let at = now();
   let mut changed = false;
   for quest in &board.quests {
      let (entry, title) = match quest.stage() {
         Stage::Running => (quest.id.clone(), "Quest ends soon"),
         Stage::Ready => (format!("{}:claim", quest.id), "Claim your quest reward"),
         Stage::Open | Stage::Claimed => continue,
      };
      let deadline = quest.deadline();
      let close = deadline > at && deadline - at <= before;
      if !close || known.reminded.contains(&entry) {
         continue;
      }
      notify(
         title,
         Some(&format!("{}, {} left", names(&[quest]), left(deadline, at))),
         false,
      );
      known.reminded.push(entry);
      changed = true;
   }
   if changed {
      store(&known_key(me), &known.to_json());
   }
}

const fn order(stage: Stage) -> u8 {
   match stage {
      Stage::Ready => 0,
      Stage::Running => 1,
      Stage::Open => 2,
      Stage::Claimed => 3,
   }
}

fn status_line(quest: &Quest, at: u64) -> String {
   let deadline = quest.deadline();
   let time = (deadline > at).then(|| left(deadline, at));
   match (quest.stage(), time) {
      (Stage::Claimed, _) => "Reward claimed".to_owned(),
      (Stage::Ready, Some(time)) => format!("Done. Claim the reward within {time}"),
      (Stage::Ready, None) => "Done. Claim the reward on Discord's quests page".to_owned(),
      (Stage::Running, Some(time)) if quest.target > 0 => {
         format!("{}, {}% done, {time} left", quest.task, quest.percent())
      },
      (Stage::Running, Some(time)) => format!("{}, {time} left", quest.task),
      (Stage::Open, Some(time)) => format!("Not accepted yet, {time} left"),
      (Stage::Running, None) => quest.task.clone(),
      (Stage::Open, None) => "Not accepted yet".to_owned(),
   }
}

fn quest_card(quest: &Quest, at: u64) -> Option<Node> {
   let accent = match quest.stage() {
      Stage::Ready => GREEN,
      Stage::Running => VIOLET,
      Stage::Open | Stage::Claimed => GREY,
   };
   let card = kit::card(Some(&quest.name), Some(accent))?;
   let about = [quest.game.as_str(), quest.reward.as_str()]
      .into_iter()
      .filter(|part| !part.is_empty())
      .collect::<Vec<_>>()
      .join(" · ");
   if !about.is_empty() {
      kit::add(&card, kit::text(&about, TextStyle::Body));
   }
   if quest.stage() == Stage::Running && quest.target > 0 {
      let percent = u8::try_from(quest.percent()).unwrap_or(100);
      let bar = Node::create_progress(0, &Progress {
         value: f32::from(percent) / 100.0,
         label: format!("{percent}%"),
      });
      kit::add(&card, bar.ok());
   }
   kit::add(&card, kit::text(&status_line(quest, at), TextStyle::Muted));
   Some(card)
}

fn quest_list() -> Option<Node> {
   let list = kit::column(0, Space::Md)?;
   let at = now();
   let board = current_user().and_then(load_board).unwrap_or_default();
   let mut quests = board
      .quests
      .iter()
      .filter(|quest| !quest.over(at))
      .collect::<Vec<_>>();
   quests.sort_by_key(|quest| (order(quest.stage()), quest.deadline()));
   if quests.is_empty() {
      kit::add(&list, kit::text("No quests to show yet", TextStyle::Heading));
      kit::add(
         &list,
         kit::text(
            "Open Discord's quests page once. Questify shows the list that Discord loads there and \
             never asks Discord for it itself.",
            TextStyle::Muted,
         ),
      );
      return Some(list);
   }
   kit::add(
      &list,
      kit::text(
         &format!(
            "Seen {} ago. Open Discord's quests page to update the list.",
            left(at, board.at)
         ),
         TextStyle::Muted,
      ),
   );
   for quest in quests {
      kit::add(&list, quest_card(quest, at));
   }
   Some(list)
}

fn redraw() {
   if STATE.with_borrow(|state| state.page.is_none()) {
      return;
   }
   let Some(list) = quest_list() else { return };
   STATE.with_borrow_mut(|state| {
      if let Some(page) = &mut state.page {
         page.body.remove(&page.list);
         page.body.insert(&list, None);
         page.list = list;
      }
   });
}

fn build_page() -> Option<Page> {
   let root = kit::column(ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let list = quest_list()?;
   body.insert(&list, None);
   root.insert(&body, None);
   let dialog = Dialog {
      title:    "Quests".to_owned(),
      subtitle: Some("Rewards to claim first, then what ends soonest".to_owned()),
      size:     DialogSize::Medium,
   };
   let mounted = open_dialog(&dialog, &root, None)
      .inspect_err(|err| write(Level::Warn, &format!("questify: window: {}", err.name())))
      .ok()?;
   Some(Page {
      _mounted: mounted,
      body,
      list,
   })
}

fn open() {
   match build_page() {
      Some(page) => {
         let old = STATE.with_borrow_mut(|state| state.page.replace(page));
         drop(old);
      },
      None => toast("Your quests couldn't be opened"),
   }
}

fn read_list(json: &Value, list: &[Value]) {
   let quests = list.iter().filter_map(Quest::read).collect::<Vec<_>>();
   if let Some(me) = current_user()
      && !quests.is_empty()
   {
      keep(&Board { at: now(), quests }, me);
   }
   let kept = match Options::load().hide {
      Hide::None => return,
      Hide::Claimed => {
         list
            .iter()
            .filter(|quest| quest::field(quest, &["user_status", "claimed_at"]).and_then(|at| at.text()).is_none())
            .map(Value::to_text)
            .collect::<Vec<_>>()
      },
      Hide::All => Vec::new(),
   };
   if !json.set("quests", &format!("[{}]", kept.join(","))) {
      write(Level::Warn, "questify: quests could not be hidden");
   }
}

fn read_status(status: &Value) {
   let Some(me) = current_user() else { return };
   let (Some(id), Some(mut board)) = (
      status.get("quest_id").and_then(|id| id.text()),
      load_board(me),
   ) else {
      return;
   };
   if let Some(quest) = board.quests.iter_mut().find(|quest| quest.id == id) {
      quest.follow(status);
      keep(&board, me);
   }
}

struct Questify;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write],
   description: "Shows your quests with progress and time left in /quests, reminds you before they end and tells you about new ones",
   warning: "Saves your quest list and progress on this PC and sends nothing. It only reads what Discord loads and never plays, watches or finishes a quest for you. Reading that needs the permission to write to Discord, but it writes nothing",
   version: "0.2.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Questify {
   async fn init() -> Result<(), String> {
      let hook = intercept_responses(0, &Route {
         method:   None,
         endpoint: Endpoint::Path(Pattern {
            prefix: "/quests/".to_owned(),
            suffix: None,
         }),
      });
      let command = register(COMMAND, "quests", "Show your quests", None)
         .inspect_err(|err| write(Level::Info, &format!("questify: no /quests: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hook = Some(hook);
         state.command = command;
      });
      defer(WATCH, 0);
      Ok(())
   }

   async fn deferred(_tag: u32, _id: u64) {
      loop {
         remind();
         sleep(CHECK_MS).await;
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if tag == ROOT && matches!(event, Event::Dismissed) {
         let page = STATE.with_borrow_mut(|state| state.page.take());
         drop(page);
      }
   }

   async fn discord_rewrite_response(
      _tag: u32,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if !(200..300).contains(&status) {
         return None;
      }
      let json = body.json()?;
      match json.get("quests") {
         Some(quests) => read_list(&json, &quests.items()),
         None => read_status(json.get("user_status").as_ref().unwrap_or(&json)),
      }
      None
   }
}
