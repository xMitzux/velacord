use velacord_sdk::{
   Hold,
   Spot,
   ToJson as _,
   Tree,
   app,
   build,
   clock,
   commands,
   commands::{
      Call,
      Slash,
   },
   data,
   events,
   events::{
      Heard,
      Only,
   },
   marks,
   marks::{
      Drawing,
      Marker,
   },
   names,
   options,
   options::OptionRow,
   page,
   screen,
   store,
   view::{
      ButtonLook,
      Gap,
      Node,
      Touch,
   },
   wording,
};

const PEOPLE_LIMIT: usize = 2000;
const SERVER_LIMIT: usize = 300;
const PEOPLE_SHOWN: usize = 25;
const SERVERS_SHOWN: usize = 15;
const SAVE_DELAY_MS: u32 = 5000;

const HOOK_MESSAGE: u32 = 1;
const HOOK_SAVE: u32 = 2;
const COMMAND: u32 = 3;
const SECTION: u32 = 4;
const PAGE_ROOT: u32 = 10;
const VIOLET: u32 = 0x7C_5CF6;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF6_C453;
const COPY_TEXT: u32 = 11;
const RESET: u32 = 12;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Person {
   #[json(name = "i", usual)]
   id:      u64,
   #[json(name = "n", usual)]
   name:    String,
   #[json(name = "c", usual)]
   count:   u64,
   #[json(name = "r", usual)]
   replies: u64,
   #[json(name = "l", usual)]
   last:    u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Server {
   #[json(name = "i", usual)]
   id:    u64,
   #[json(name = "n", usual)]
   name:  String,
   #[json(name = "c", usual)]
   count: u64,
   #[json(name = "l", usual)]
   last:  u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Stats {
   #[json(usual)]
   since:   u64,
   #[json(usual)]
   total:   u64,
   #[json(usual)]
   replies: u64,
   #[json(usual)]
   people:  Vec<Person>,
   #[json(usual)]
   servers: Vec<Server>,
}

velacord_sdk::memory! {
   DATA: Option<(u64, Stats)>;
   SKIP_BOTS: Cell<bool> = true;
   SAVING: Cell<bool>;
   SECTION_MARK: Option<Marker>;
}

fn storage_key(me: u64) -> String {
   format!("stats-{me}")
}

fn load_stats(me: u64) -> Stats {
   store::load::<Stats>(&storage_key(me))
      .filter(|stats| stats.since > 0)
      .unwrap_or_else(|| {
         Stats {
            since: app::clock(),
            ..Stats::default()
         }
      })
}

fn with_stats<R>(me: u64, work: impl FnOnce(&mut Stats) -> R) -> R {
   let switched = DATA.with_borrow(|data| data.as_ref().is_some_and(|(owner, _)| *owner != me));
   if switched {
      save_now();
   }
   DATA.with_borrow_mut(|data| {
      if data.as_ref().is_none_or(|(owner, _)| *owner != me) {
         *data = Some((me, load_stats(me)));
      }
      let (_, stats) = data.as_mut().expect("loaded above");
      work(stats)
   })
}

fn current_stats() -> Option<Stats> {
   let me = app::me()?;
   Some(with_stats(me, |stats| stats.clone()))
}

fn write_shortly() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let Some((me, json)) = DATA.with_borrow_mut(|data| {
      let (me, stats) = data.as_mut()?;
      stats.people.sort_by(|left, right| {
         right
            .count
            .cmp(&left.count)
            .then(right.last.cmp(&left.last))
      });
      stats.people.truncate(PEOPLE_LIMIT);
      stats.servers.sort_by(|left, right| {
         right
            .count
            .cmp(&left.count)
            .then(right.last.cmp(&left.last))
      });
      stats.servers.truncate(SERVER_LIMIT);
      Some((*me, stats.to_json()))
   }) else {
      return;
   };
   if let Err(err) = store::write(&storage_key(me), &json) {
      app::warn(&format!("mention-stats: saving failed: {}", err.name()));
      screen::toast("Couldn't save mention stats");
   }
}

fn setting_with_switch(key: &str, default: bool) -> bool {
   match options::read(key) {
      options::Value::Switch(on) => on,
      _ => default,
   }
}

fn set_up_settings() {
   options::show(&[
      OptionRow::switch(
         [
            "skipBots",
            "Ignore bots",
            "Don't count mentions from bots and apps",
         ],
         true,
      ),
      OptionRow::button([
         "open",
         "Open mention stats",
         "See who mentions you most and where. You can also type /mentionstats",
      ]),
   ]);
}

fn name_shown(user: &Tree) -> String {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         user
            .field(key)
            .and_then(|name| name.as_text())
            .filter(|name| !name.trim().is_empty())
      })
      .unwrap_or_else(|| "Unknown user".to_owned())
}

async fn on_message(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let Some(author) = json
      .at("author")
      .filter(|author| author.sort() == data::Kind::Object)
   else {
      return;
   };
   let Some(id_of_author) = author.id("id") else {
      return;
   };
   if id_of_author == me {
      return;
   }
   if SKIP_BOTS.get() && author.truth("bot") == Some(true) {
      return;
   }
   let content = json.text("content").unwrap_or_default();
   let direct = content.contains(&format!("<@{me}>")) || content.contains(&format!("<@!{me}>"));
   let listed = json
      .list("mentions")
      .iter()
      .any(|user| user.id("id").or_else(|| user.as_id()) == Some(me));
   let replied_to_me = json
      .at("referenced_message")
      .filter(|reference| reference.sort() == data::Kind::Object)
      .and_then(|reference| reference.at("author")?.id("id"))
      == Some(me);
   let reply_ping = !direct && listed && replied_to_me;
   if !direct && !reply_ping {
      return;
   }
   let Some(id) = json.id("id") else {
      return;
   };
   let at = clock::made(id);
   let name = name_shown(&author);
   let guild = json.guild().unwrap_or(0);
   let known_server = with_stats(me, |stats| {
      stats.servers.iter().any(|server| server.id == guild)
   });
   let server_name = if known_server {
      None
   } else if guild == 0 {
      Some("Direct messages".to_owned())
   } else {
      Some(
         names::server(guild)
            .await
            .unwrap_or_else(|| "Unknown server".to_owned()),
      )
   };
   with_stats(me, |stats| {
      stats.total += 1;
      if reply_ping {
         stats.replies += 1;
      }
      match stats
         .people
         .iter_mut()
         .find(|person| person.id == id_of_author)
      {
         Some(person) => {
            person.count += 1;
            person.name.clone_from(&name);
            person.last = person.last.max(at);
            if reply_ping {
               person.replies += 1;
            }
         },
         None => {
            if stats.people.len() >= PEOPLE_LIMIT * 2 {
               stats.people.sort_by(|left, right| {
                  right
                     .count
                     .cmp(&left.count)
                     .then(right.last.cmp(&left.last))
               });
               stats.people.truncate(PEOPLE_LIMIT);
            }
            stats.people.push(Person {
               id:      id_of_author,
               name:    name.clone(),
               count:   1,
               replies: u64::from(reply_ping),
               last:    at,
            });
         },
      }
      match stats.servers.iter_mut().find(|server| server.id == guild) {
         Some(server) => {
            server.count += 1;
            server.last = server.last.max(at);
         },
         None => {
            stats.servers.push(Server {
               id:    guild,
               name:  server_name.unwrap_or_else(|| "Unknown server".to_owned()),
               count: 1,
               last:  at,
            });
         },
      }
   });
   SECTION_MARK.with_borrow(|section| {
      if let Some(section) = section {
         section.refresh(Some(id_of_author));
      }
   });
   write_shortly();
   refresh_page();
}

fn when(at: u64) -> String {
   if clock::day(at) == clock::day(app::clock()) {
      format!("today at {}", clock::time(at))
   } else {
      format!("on {}, {}", clock::short_date(at), clock::time(at))
   }
}

fn ranked_people(stats: &Stats) -> Vec<Person> {
   let mut people = stats.people.clone();
   people.sort_by(|left, right| {
      right
         .count
         .cmp(&left.count)
         .then(right.last.cmp(&left.last))
   });
   people
}

fn ranked_servers(stats: &Stats) -> Vec<Server> {
   let mut servers = stats.servers.clone();
   servers.sort_by(|left, right| {
      right
         .count
         .cmp(&left.count)
         .then(right.last.cmp(&left.last))
   });
   servers
}

fn person_detail(person: &Person) -> String {
   let mut detail = format!(
      "{}, last {}",
      wording::count(person.count, "time", "times"),
      when(person.last)
   );
   if person.replies > 0 {
      detail.push_str(&format!(" · {} by replying", person.replies));
   }
   detail
}

fn summary(stats: &Stats) -> String {
   if stats.total == 0 {
      return "Nobody has mentioned you yet.".to_owned();
   }
   format!(
      "{} in total: {} direct and {} by replying to you, from {}.",
      wording::count(stats.total, "mention", "mentions"),
      stats.total - stats.replies,
      stats.replies,
      wording::count(
         u64::try_from(stats.people.len()).unwrap_or(0),
         "person",
         "people"
      )
   )
}

fn content_node(stats: &Stats) -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   if let Some(overview) = build::card(Some("Overview"), Some(VIOLET)) {
      page::tiles(&overview, &[
         (
            "Mentions",
            wording::or_dash(stats.total),
            Some("in total".to_owned()),
            Some(VIOLET),
         ),
         (
            "Direct",
            wording::or_dash(stats.total - stats.replies),
            Some("pinged by name".to_owned()),
            Some(BLUE),
         ),
         (
            "Replies",
            wording::or_dash(stats.replies),
            Some("pinged by replying".to_owned()),
            Some(BLUE),
         ),
         (
            "People",
            wording::or_dash(u64::try_from(stats.people.len()).unwrap_or(0)),
            Some("who mentioned you".to_owned()),
            Some(GOLD),
         ),
      ]);
      page::plain(&overview, &summary(stats));
      page::quiet(
         &overview,
         &format!("Counting since {}", clock::short_date(stats.since)),
      );
      column.put(&overview, None);
   }
   let people = ranked_people(stats)
      .iter()
      .take(PEOPLE_SHOWN)
      .map(|person| (person.name.clone(), person_detail(person)))
      .collect::<Vec<_>>();
   page::listing(
      &column,
      "Who mentions you most",
      None,
      "No mentions yet. This fills in when people mention you or reply to you with a ping.",
      &people,
   );
   let servers = ranked_servers(stats)
      .iter()
      .take(SERVERS_SHOWN)
      .map(|server| {
         (
            server.name.clone(),
            format!(
               "{}, last {}",
               wording::count(server.count, "mention", "mentions"),
               when(server.last)
            ),
         )
      })
      .collect::<Vec<_>>();
   page::listing(
      &column,
      "Where you get mentioned",
      None,
      "No servers yet.",
      &servers,
   );
   page::actions(&column, &[
      (COPY_TEXT, "Copy it as text", ButtonLook::Second),
      (RESET, "Reset mention stats", ButtonLook::Danger),
   ]);
   Some(column)
}

fn refresh_page() {
   page::refresh(|| content_node(&current_stats()?));
}

fn open_stats() {
   if app::me().is_none() {
      page::close();
      screen::toast("Mention stats are not ready yet, try again in a moment");
   } else if page::open("Mention stats", PAGE_ROOT) {
      refresh_page();
   }
}

fn as_text(stats: &Stats) -> String {
   let mut lines = vec![
      format!(
         "Mention stats, counting since {}",
         clock::short_date(stats.since)
      ),
      summary(stats),
      String::new(),
      "Who mentions you most:".to_owned(),
   ];
   for person in ranked_people(stats).iter().take(PEOPLE_SHOWN) {
      lines.push(format!("{}: {}", person.name, person_detail(person)));
   }
   lines.push(String::new());
   lines.push("Where:".to_owned());
   for server in ranked_servers(stats).iter().take(SERVERS_SHOWN) {
      lines.push(format!(
         "{}: {}",
         server.name,
         wording::count(server.count, "mention", "mentions")
      ));
   }
   lines.join("\n")
}

async fn reset() {
   if !page::confirm(
      "Reset mention stats?",
      "This deletes every count and starts counting again from now.",
      "Reset",
   )
   .await
   {
      screen::toast("All of it is still there");
      return;
   }
   let Some(me) = app::me() else {
      return;
   };
   with_stats(me, |stats| {
      *stats = Stats {
         since: app::clock(),
         ..Stats::default()
      };
   });
   save_now();
   SECTION_MARK.with_borrow(|section| {
      if let Some(section) = section {
         section.refresh(None);
      }
   });
   refresh_page();
   screen::toast("Mention stats reset");
}

fn words_of_section(user: u64) -> Option<String> {
   DATA.with_borrow(|data| {
      let (me, stats) = data.as_ref()?;
      if *me == user {
         return None;
      }
      let person = stats
         .people
         .iter()
         .find(|person| person.id == user && person.count > 0)?;
      Some(format!(
         "Mentioned you {}, last {}",
         wording::count(person.count, "time", "times"),
         when(person.last)
      ))
   })
}

struct MentionStats;

#[velacord_sdk::plugin(
   description: "Counts who mentions you and where, with a stats page, a /mentionstats command and a line on their profile",
   version: "1.1.2",
   author: "Velacord",
   warning: "Saves who mentioned you, how often and where on this PC. The text is not saved",
   enabled: false,
)]
impl Plugin for MentionStats {
   async fn start() -> Result<(), String> {
      set_up_settings();
      SKIP_BOTS.set(setting_with_switch("skipBots", true));
      let all = Only::ALL;
      events::listen(HOOK_MESSAGE, events::Event::MessageCreate, all).hold()?;
      Slash::new("mentionstats", "Shows who mentions you most and where").offer(COMMAND);
      SECTION_MARK.set(
         marks::add_section(SECTION, "Mentions", 60).noted("the profile stays without its section"),
      );
      if let Some(me) = app::me() {
         with_stats(me, |_| ());
      }
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      on_message(payload).await;
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn changed(key: String, _value: options::Value) {
      if key == "skipBots" {
         SKIP_BOTS.set(setting_with_switch("skipBots", true));
      }
   }

   async fn pressed(key: String) {
      if key == "open" {
         open_stats();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_stats();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (COPY_TEXT, Touch::Pressed) => {
            if let Some(stats) = current_stats() {
               screen::copy(&as_text(&stats));
               screen::toast("Copied mention stats");
            }
         },
         (RESET, Touch::Pressed) => reset().await,
         _ => {},
      }
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let text = words_of_section(id)?;
      Some(Drawing::words(text, None))
   }
}
