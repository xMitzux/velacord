use velacord_sdk::{
   ToJson as _,
   build,
};
mod kit;
mod quest;

use std::cell::{
   Cell,
   RefCell,
};

use quest::{
   Quest,
   Stage,
   left,
};
use velacord_sdk::{
   Spot,
   Tree,
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   options,
   rest::{
      self,
      Request,
      Route,
      Target,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Note,
      Shown,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Progress,
      Touch,
   },
};

const COMMAND: u32 = 1;
const ROOT: u32 = 2;
const WATCH: u32 = 3;
const UPDATE: u32 = 4;
const BY_ITSELF: u32 = 5;
const LOOK_KEY: &str = "look";
const LOOKS: [(Look, &str, &str); 3] = [
   (Look::Never, "never", "Never"),
   (Look::Hours, "hours", "Every\u{a0}6\u{a0}h"),
   (Look::Day, "day", "Daily"),
];
const FIRST_LINK: u32 = 100;
const CHECK_MS: u32 = 5 * 60_000;
const HOUR_MS: u64 = 3_600_000;
const FRESH_MS: u64 = 30_000;
const LIST: &str = "/quests/@me";
const GREEN: u32 = 0x3B_A55D;
const VIOLET: u32 = 0x8B_5CF6;
const GREY: u32 = 0x6D_6F78;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Hide {
   #[offer(value = "none", label = "None")]
   None,
   #[offer(value = "claimed", label = "Claimed quests")]
   Claimed,
   #[offer(value = "all", label = "All quests")]
   All,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Remind {
   #[offer(value = "off", label = "Never")]
   Off,
   #[offer(value = "hours", label = "6 hours before")]
   Hours,
   #[offer(value = "day", label = "1 day before")]
   Day,
   #[offer(value = "days", label = "3 days before")]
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

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Look {
   #[offer(value = "never", label = "Never")]
   Never,
   #[offer(value = "hours", label = "Every 6 hours")]
   Hours,
   #[offer(value = "day", label = "Once a day")]
   Day,
}

impl Look {
   const fn every(self) -> Option<u64> {
      match self {
         Self::Never => None,
         Self::Hours => Some(6 * HOUR_MS),
         Self::Day => Some(24 * HOUR_MS),
      }
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "notify",
      title = "Notify",
      about = "When a new quest shows up and when one is ready to claim",
      usual = true
   )]
   notify: bool,
   #[option(
      key = "look",
      title = "Look for new quests by itself",
      about = "Asks Discord for your quest list in the background, so you hear about new \
                     quests without opening the quests page",
      usual = Look::Never
   )]
   look:   Look,
   #[option(
      key = "remind",
      title = "Remind me before a quest ends",
      about = "Only for quests you accepted and for rewards you didn't claim yet",
      usual = Remind::Day
   )]
   remind: Remind,
   #[option(
      key = "hide",
      title = "Hide",
      about = "Quests to leave off Discord's quests page. /quests still shows them",
      usual = Hide::None
   )]
   hide:   Hide,
}

#[derive(Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Known {
   seen:     Vec<String>,
   ready:    Vec<String>,
   #[json(usual)]
   reminded: Vec<String>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Board {
   at:     u64,
   quests: Vec<Quest>,
}

struct Page {
   _mounted: Shown,
   body:     Node,
   list:     Node,
}

#[derive(Default)]
struct State {
   hook:    Option<rest::Watch>,
   command: Option<Command>,
   page:    Option<Page>,
   links:   Vec<String>,
}

#[derive(velacord_sdk::FromJson)]
struct RateLimit {
   retry_after: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Update {
   Done,
   Busy,
   NotReady,
   Failed,
   Wait(u64),
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static UPDATING: Cell<bool> = const { Cell::new(false) };
   static NOT_BEFORE: Cell<u64> = const { Cell::new(0) };
}

fn board_key(me: u64) -> String {
   format!("quests:{me}")
}

fn known_key(me: u64) -> String {
   format!("known:{me}")
}

fn store(key: &str, json: &str) {
   if let Err(err) = store::write(key, json) {
      app::warn(&format!("questify: {key} not saved: {}", err.name()));
   }
}

fn load_board(me: u64) -> Option<Board> {
   store::load::<Board>(&board_key(me))
}

fn load_known(me: u64) -> Option<Known> {
   store::load::<Known>(&known_key(me))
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

fn counted(count: usize, one: &str, many: &str) -> Option<String> {
   match count {
      0 => None,
      1 => Some(one.to_owned()),
      _ => Some(format!("{count} {many}")),
   }
}

fn headline(fresh: usize, done: usize) -> Option<String> {
   if fresh > 0 && done > 0 {
      return Some(format!("Quests: {fresh} new, {done} to claim"));
   }
   counted(fresh, "New quest", "new quests")
      .or_else(|| counted(done, "Quest ready to claim", "quests ready to claim"))
}

fn announce(new: &[&Quest], ready: &[&Quest]) {
   let Some(title) = headline(new.len(), ready.len()) else {
      return;
   };
   let all = new.iter().chain(ready).copied().collect::<Vec<_>>();
   screen::notify(&Note::new(&title, &names(&all)));
}

fn compare(quests: &[Quest], me: u64) {
   let stored = load_known(me);
   let first = stored.is_none();
   let mut known = stored.unwrap_or_default();
   let at = app::clock();
   let unclaimed = |quest: &&Quest| !quest.claimed && !quest.over(at);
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
   let Some(me) = app::me() else { return };
   let Some(before) = Options::load().remind.before() else {
      return;
   };
   let (Some(board), Some(mut known)) = (load_board(me), load_known(me)) else {
      return;
   };
   let at = app::clock();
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
      screen::notify(&Note::new(
         title,
         &format!("{}, {} left", names(&[quest]), left(deadline, at)),
      ));
      known.reminded.push(entry);
      changed = true;
   }
   if changed {
      store(&known_key(me), &known.to_json());
   }
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "the wait is clamped to one day first"
)]
fn wait_ms(retry_after: f64) -> u64 {
   if retry_after.is_finite() {
      (retry_after.clamp(0.0, 86_400.0) * 1_000.0).ceil() as u64
   } else {
      HOUR_MS
   }
}

const fn due(every: u64, seen: u64, not_before: u64, now: u64) -> bool {
   now >= not_before && now.saturating_sub(seen) >= every
}

async fn fetch() -> Update {
   let Some(me) = app::me() else {
      return Update::NotReady;
   };
   let response = match rest::get(LIST.to_owned()).await {
      Ok(response) => response,
      Err(Trouble::NotReady) => return Update::NotReady,
      Err(err) => {
         app::warn(&format!("questify: quest list: {err:?}"));
         return Update::Failed;
      },
   };
   if response.status == 429 {
      let wait = response
         .read::<RateLimit>()
         .map_or(HOUR_MS, |limit| wait_ms(limit.retry_after));
      app::warn(&format!("questify: quest list: asked to wait {wait} ms"));
      return Update::Wait(wait);
   }
   let list = (response.status == 200)
      .then(|| response.body.tree())
      .flatten()
      .and_then(|json| json.at("quests"));
   let Some(list) = list else {
      app::warn(&format!("questify: quest list: HTTP {}", response.status));
      return Update::Failed;
   };
   if app::me() != Some(me) {
      return Update::NotReady;
   }
   let quests = list
      .items()
      .iter()
      .filter_map(Quest::read)
      .collect::<Vec<_>>();
   app::note(&format!(
      "questify: asked Discord for the quest list, {} quests",
      quests.len()
   ));
   let board = Board {
      at: app::clock(),
      quests,
   };
   if board.quests.is_empty() {
      store(&board_key(me), &board.to_json());
   } else {
      keep(&board, me);
   }
   Update::Done
}

async fn update() -> Update {
   if UPDATING.replace(true) {
      return Update::Busy;
   }
   redraw();
   let result = fetch().await;
   UPDATING.set(false);
   let pause = match result {
      Update::Wait(wait) => wait,
      Update::Failed => HOUR_MS,
      Update::Done | Update::Busy | Update::NotReady => 0,
   };
   NOT_BEFORE.set(app::clock() + pause);
   redraw();
   result
}

async fn update_now() {
   let at = app::clock();
   let seen = app::me().and_then(load_board).map_or(0, |board| board.at);
   if at.saturating_sub(seen) < FRESH_MS {
      screen::toast("Your quest list is already up to date");
      return;
   }
   match update().await {
      Update::Done => screen::toast("Quest list updated"),
      Update::Busy => {},
      Update::NotReady => screen::toast("Discord isn't ready yet. Try again in a moment."),
      Update::Failed => screen::toast("Discord didn't send your quest list. Try again later."),
      Update::Wait(wait) => {
         let at = app::clock();
         screen::toast(&format!(
            "Discord wants a break. Try again in {}.",
            left(at + wait, at)
         ));
      },
   }
}

async fn look() {
   let Some(every) = Options::load().look.every() else {
      return;
   };
   let seen = app::me().and_then(load_board).map_or(0, |board| board.at);
   if due(every, seen, NOT_BEFORE.get(), app::clock()) {
      update().await;
   }
}

fn quest_link(id: &str) -> Option<String> {
   let known = !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit());
   known.then(|| format!("https://discord.com/quests/{id}"))
}

fn open_quest(tag: u32) {
   let link = tag
      .checked_sub(FIRST_LINK)
      .and_then(|index| usize::try_from(index).ok())
      .and_then(|index| STATE.with_borrow(|state| state.links.get(index).cloned()));
   if let Some(link) = link
      && screen::open_link(&link).is_err()
   {
      screen::toast("The quest page couldn't be opened");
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
      (Stage::Ready, None) => "Done. Claim the reward in Discord".to_owned(),
      (Stage::Running, Some(time)) if quest.target > 0 => {
         format!("{}, {}% done, {time} left", quest.task, quest.percent())
      },
      (Stage::Running, Some(time)) => format!("{}, {time} left", quest.task),
      (Stage::Open, Some(time)) => format!("Not accepted yet, {time} left"),
      (Stage::Running, None) => quest.task.clone(),
      (Stage::Open, None) => "Not accepted yet".to_owned(),
   }
}

fn quest_card(quest: &Quest, at: u64, links: &mut Vec<String>) -> Option<Node> {
   let accent = match quest.stage() {
      Stage::Ready => GREEN,
      Stage::Running => VIOLET,
      Stage::Open | Stage::Claimed => GREY,
   };
   let card = build::card(Some(&quest.name), Some(accent))?;
   let about = [quest.game.as_str(), quest.reward.as_str()]
      .into_iter()
      .filter(|part| !part.is_empty())
      .collect::<Vec<_>>()
      .join(" · ");
   if !about.is_empty() {
      build::add(&card, build::text(&about, Lettering::Normal));
   }
   if quest.stage() == Stage::Running && quest.target > 0 {
      let percent = u8::try_from(quest.percent()).unwrap_or(100);
      let bar = Node::new(
         0,
         &Part::Progress(Progress {
            done:  f32::from(percent) / 100.0,
            label: format!("{percent}%"),
         }),
      );
      build::add(&card, bar.ok());
   }
   build::add(
      &card,
      build::text(&status_line(quest, at), Lettering::Quiet),
   );
   if quest.stage() != Stage::Claimed
      && let Some(link) = quest_link(&quest.id)
      && let Ok(index) = u32::try_from(links.len())
      && let Some(row) = kit::row()
   {
      build::add(
         &row,
         kit::button(
            FIRST_LINK + index,
            "Open in browser",
            ButtonLook::Second,
            false,
         ),
      );
      links.push(link);
      card.put(&row, None);
   }
   Some(card)
}

fn list_head(seen: u64, at: u64) -> Option<Node> {
   let head = kit::row()?;
   let updating = UPDATING.get();
   let label = if updating { "Updating" } else { "Update list" };
   build::add(
      &head,
      kit::button(UPDATE, label, ButtonLook::Main, updating),
   );
   if seen > 0 {
      build::add(
         &head,
         build::text(
            &format!("Last updated {} ago", left(at, seen)),
            Lettering::Quiet,
         ),
      );
   }
   Some(head)
}

fn by_itself(now: Look) -> Pick {
   Pick {
      offers: LOOKS
         .iter()
         .map(|&(_, value, label)| {
            Offer {
               value: value.to_owned(),
               label: label.to_owned(),
            }
         })
         .collect(),
      chosen: LOOKS
         .iter()
         .find(|&&(look, ..)| look == now)
         .map(|&(_, value, _)| value.to_owned()),
   }
}

fn by_itself_row() -> Option<Node> {
   let row = kit::row()?;
   build::add(&row, build::text("Update by itself", Lettering::Normal));
   let picker = by_itself(Options::load().look);
   build::add(&row, Node::new(BY_ITSELF, &Part::Segments(picker)).ok());
   Some(row)
}

fn quest_list() -> Option<Node> {
   let list = build::column(0, Gap::Medium)?;
   let at = app::clock();
   let board = app::me().and_then(load_board).unwrap_or_default();
   let mut quests = board
      .quests
      .iter()
      .filter(|quest| !quest.over(at))
      .collect::<Vec<_>>();
   quests.sort_by_key(|quest| (order(quest.stage()), quest.deadline()));
   build::add(&list, list_head(board.at, at));
   build::add(&list, by_itself_row());
   let mut links = Vec::new();
   if quests.is_empty() {
      let (title, text) = if board.at == 0 {
         (
            "No quests to show yet",
            "Press Update list and Questify asks Discord for your quests. Opening Discord's quests \
             page works too.",
         )
      } else {
         (
            "No quests right now",
            "Discord has no open quests for you at the moment.",
         )
      };
      build::add(&list, build::text(title, Lettering::Title));
      build::add(&list, build::text(text, Lettering::Quiet));
   } else {
      build::add(
         &list,
         build::text(
            "You accept and claim quests yourself in Discord. Open in browser shows the quest on \
             discord.com.",
            Lettering::Quiet,
         ),
      );
   }
   for quest in quests {
      build::add(&list, quest_card(quest, at, &mut links));
   }
   STATE.with_borrow_mut(|state| state.links = links);
   Some(list)
}

fn redraw() {
   if STATE.with_borrow(|state| state.page.is_none()) {
      return;
   }
   let Some(list) = quest_list() else { return };
   STATE.with_borrow_mut(|state| {
      if let Some(page) = &mut state.page {
         page.body.take(&page.list);
         page.body.put(&list, None);
         page.list = list;
      }
   });
}

fn build_page() -> Option<Page> {
   let root = build::column(ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let list = quest_list()?;
   body.put(&list, None);
   root.put(&body, None);
   let dialog = Dialog {
      title:    "Quests".to_owned(),
      subtitle: Some("Rewards to claim first, then what ends soonest".to_owned()),
      size:     DialogSize::Medium,
   };
   let mounted = screen::open_dialog(&dialog, &root, None)
      .inspect_err(|err| app::warn(&format!("questify: window: {}", err.name())))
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
      None => screen::toast("Your quests couldn't be opened"),
   }
}

fn read_list(json: &Tree, list: &[Tree]) {
   let quests = list.iter().filter_map(Quest::read).collect::<Vec<_>>();
   if let Some(me) = app::me()
      && !quests.is_empty()
   {
      keep(
         &Board {
            at: app::clock(),
            quests,
         },
         me,
      );
   }
   let kept = match Options::load().hide {
      Hide::None => return,
      Hide::Claimed => {
         list
            .iter()
            .filter(|quest| {
               quest::field(quest, &["user_status", "claimed_at"])
                  .and_then(|at| at.as_text())
                  .is_none()
            })
            .map(|it| it.json(false))
            .collect::<Vec<_>>()
      },
      Hide::All => Vec::new(),
   };
   if !json.change("quests", &format!("[{}]", kept.join(","))) {
      app::warn("questify: quests could not be hidden");
   }
}

fn read_status(status: &Tree) {
   let Some(me) = app::me() else { return };
   let (Some(id), Some(mut board)) = (status.text("quest_id"), load_board(me)) else {
      return;
   };
   if let Some(quest) = board.quests.iter_mut().find(|quest| quest.id == id) {
      quest.follow(status);
      keep(&board, me);
   }
}

struct Questify;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows your quests with progress and time left in /quests, reminds you before they end and tells you about new ones",
   warning: "Saves your quest list and progress on this PC. It reads what Discord loads, and asks Discord for your quest list when you press Update list. It only asks by itself if you turn that on in the /quests window or in the settings. It never accepts, plays, watches, finishes or claims a quest for you. Reading what Discord loads needs the permission to write to Discord, but it writes nothing",
   version: "0.3.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for Questify {
   async fn start() -> Result<(), String> {
      let hook = rest::hold_answers(0u32, &Route::to(Target::Path("/quests/".to_owned())));
      let command = commands::add(COMMAND, "quests", "Show your quests", None, &Form::Words)
         .inspect_err(|err| app::note(&format!("questify: no /quests: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hook = Some(hook);
         state.command = command;
      });
      app::later(WATCH, 0);
      Ok(())
   }

   async fn later(tag: u32, _id: u64) {
      if tag == UPDATE {
         update_now().await;
         return;
      }
      loop {
         remind();
         app::sleep(CHECK_MS).await;
         look().await;
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (ROOT, Touch::Closed) => {
            let page = STATE.with_borrow_mut(|state| state.page.take());
            drop(page);
         },
         (UPDATE, Touch::Pressed) => {
            app::later(UPDATE, 0);
         },
         (BY_ITSELF, Touch::Typed(value)) => {
            if !options::change(LOOK_KEY, &options::Value::Text(value)) {
               app::warn("questify: the choice can't be saved");
            }
         },
         (link, Touch::Pressed) => open_quest(link),
         _ => {},
      }
   }

   async fn changed(key: OptionsKey, _options: Options) {
      if key == OptionsKey::Look {
         redraw();
      }
   }

   async fn held(_tag: u32, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) {
         return None;
      }
      let json = body.at("")?;
      match json.at("quests") {
         Some(quests) => read_list(&json, &quests.items()),
         None => read_status(json.at("user_status").as_ref().unwrap_or(&json)),
      }
      None
   }
}

#[cfg(test)]
mod tests {
   use super::{
      HOUR_MS,
      LOOKS,
      by_itself,
      due,
      headline,
      quest_link,
      wait_ms,
   };

   #[test]
   fn only_plain_ids_become_a_link() {
      assert_eq!(
         quest_link("1276640451235156082").as_deref(),
         Some("https://discord.com/quests/1276640451235156082")
      );
      for id in ["", "12/../shop", "12?x=1", "abc", "123456789012345678901"] {
         assert_eq!(quest_link(id), None);
      }
   }

   #[test]
   fn the_headline_says_what_happened() {
      let title = |fresh, done| headline(fresh, done).unwrap_or_default();
      assert_eq!(headline(0, 0), None);
      assert_eq!(title(1, 0), "New quest");
      assert_eq!(title(3, 0), "3 new quests");
      assert_eq!(title(0, 1), "Quest ready to claim");
      assert_eq!(title(0, 2), "2 quests ready to claim");
      assert_eq!(title(1, 2), "Quests: 1 new, 2 to claim");
   }

   #[test]
   fn the_background_check_keeps_its_distance() {
      let every = 6 * HOUR_MS;
      let now = 100 * HOUR_MS;
      assert!(due(every, 0, 0, now));
      assert!(due(every, now - every, 0, now));
      assert!(!due(every, now - every + 1, 0, now));
      assert!(!due(every, 0, now + 1, now));
      assert!(!due(every, now + 5, 0, now));
   }

   #[test]
   fn the_window_shows_the_saved_choice() {
      for (look, value, _) in LOOKS {
         let picker = by_itself(look);
         assert_eq!(picker.offers.len(), LOOKS.len());
         assert_eq!(picker.chosen.as_deref(), Some(value));
      }
   }

   #[test]
   fn a_wait_from_discord_stays_sane() {
      assert_eq!(wait_ms(1.5), 1_500);
      assert_eq!(wait_ms(-3.0), 0);
      assert_eq!(wait_ms(1e12), 24 * HOUR_MS);
      assert_eq!(wait_ms(f64::NAN), HOUR_MS);
   }
}
