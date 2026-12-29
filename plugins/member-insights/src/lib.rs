mod shared;
use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
   build,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
   screen::{
      self,
      Shown,
   },
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

use crate::shared::{
   DAY_MS,
   GREY,
   LIST_CAP,
   VIOLET,
   YELLOW,
   cell_text,
   created_ms,
   date,
   iso_ms,
   month_of,
   more_line,
   rows,
   server_name,
   short_month,
   span_words,
};

const MENU: u32 = 1;
const PAGE_ROOT: u32 = 10;
const NEWEST: usize = 20;
const BAR_WIDTH: usize = 24;
const FRESH_ACCOUNT_MS: u64 = 7 * DAY_MS;

struct Member {
   user:     u64,
   name:     String,
   joined:   Option<u64>,
   boosting: Option<u64>,
   bot:      bool,
}

struct Page {
   _mounted: Shown,
   _root:    Node,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

async fn loaded_members(guild: u64) -> Vec<Member> {
   let found = rows(
      "SELECT m.k, json_extract(CAST(m.v AS TEXT), '$.joined_at'), \
       json_extract(CAST(m.v AS TEXT), '$.premium_since'), json_extract(CAST(u.v AS TEXT), '$.bot'), \
       json_extract(CAST(m.v AS TEXT), '$.nick'), json_extract(CAST(u.v AS TEXT), '$.global_name'), \
       json_extract(CAST(u.v AS TEXT), '$.username') \
       FROM members m LEFT JOIN users u ON u.k = substr(m.k, 22) WHERE m.k LIKE ?",
      vec![format!("{guild:020}:%")],
   )
   .await;
   found
      .iter()
      .filter_map(|row| {
         let user = cell_text(row.first())?
            .split_once(':')?
            .1
            .parse::<u64>()
            .ok()?;
         let bot = cell_text(row.get(3)).is_some_and(|value| value == "1" || value == "true");
         let name = cell_text(row.get(4))
            .or_else(|| cell_text(row.get(5)))
            .or_else(|| cell_text(row.get(6)))
            .unwrap_or_else(|| format!("User {user}"));
         Some(Member {
            user,
            name,
            joined: cell_text(row.get(1)).and_then(|text| iso_ms(&text)),
            boosting: cell_text(row.get(2)).and_then(|text| iso_ms(&text)),
            bot,
         })
      })
      .collect()
}

fn month_lines(members: &[Member]) -> Vec<(String, usize)> {
   let (mut year, mut month) = month_of(app::clock());
   let mut months = Vec::new();
   for _ in 0..12 {
      months.push((year, month));
      if month == 0 {
         month = 11;
         year -= 1;
      } else {
         month -= 1;
      }
   }
   months.reverse();
   months
      .into_iter()
      .map(|(year, month)| {
         let count = members
            .iter()
            .filter_map(|member| member.joined)
            .filter(|&joined| month_of(joined) == (year, month))
            .count();
         (short_month(year, month), count)
      })
      .collect()
}

fn bar(count: usize, most: usize) -> String {
   if count == 0 || most == 0 {
      return String::new();
   }
   let width = (count * BAR_WIDTH).div_ceil(most).max(1);
   "█".repeat(width)
}

fn months_card(members: &[Member]) -> Option<Node> {
   let card = build::card(Some("Joins per month"), Some(VIOLET))?;
   let lines = month_lines(members);
   let most = lines.iter().map(|(_, count)| *count).max().unwrap_or(0);
   for (label, count) in &lines {
      build::add(
         &card,
         build::text(
            &format!("{label}  {} {count}", bar(*count, most)),
            Lettering::Code,
         ),
      );
   }
   Some(card)
}

fn newest_card(members: &[Member]) -> Option<Node> {
   let card = build::card(Some("Newest members"), None)?;
   let mut newest = members
      .iter()
      .filter(|member| member.joined.is_some())
      .collect::<Vec<_>>();
   newest.sort_by_key(|member| std::cmp::Reverse(member.joined));
   if newest.is_empty() {
      build::add(
         &card,
         build::text("No join dates are known yet.", Lettering::Quiet),
      );
   }
   let at = app::clock();
   for member in newest.into_iter().take(NEWEST) {
      let entry = build::column(0, Gap::Tiny)?;
      let head = build::row(0, Gap::Tiny)?;
      build::add(&head, build::text(&member.name, Lettering::Label));
      if member.bot {
         build::add(&head, build::badge("Bot", GREY));
      }
      entry.put(&head, None);
      let account_age = at.saturating_sub(created_ms(member.user));
      let joined = member.joined.map(date).unwrap_or_default();
      if account_age < FRESH_ACCOUNT_MS {
         build::add(
            &entry,
            build::colored(
               &format!(
                  "Joined {joined} · new account, only {} old",
                  span_words(account_age)
               ),
               Lettering::Normal,
               YELLOW,
            ),
         );
      } else {
         build::add(
            &entry,
            build::text(
               &format!("Joined {joined} · account {} old", span_words(account_age)),
               Lettering::Quiet,
            ),
         );
      }
      card.put(&entry, None);
   }
   Some(card)
}

fn boosters_card(members: &[Member]) -> Option<Node> {
   let card = build::card(Some("Boosters"), None)?;
   let mut boosters = members
      .iter()
      .filter(|member| member.boosting.is_some())
      .collect::<Vec<_>>();
   boosters.sort_by_key(|member| member.boosting);
   if boosters.is_empty() {
      build::add(
         &card,
         build::text("No loaded member is boosting.", Lettering::Quiet),
      );
   }
   let at = app::clock();
   for member in boosters.iter().take(LIST_CAP) {
      let since = member.boosting.unwrap_or(at);
      let entry = build::column(0, Gap::Tiny)?;
      build::add(&entry, build::text(&member.name, Lettering::Label));
      build::add(
         &entry,
         build::text(
            &format!(
               "Boosting since {} ({})",
               date(since),
               span_words(at.saturating_sub(since))
            ),
            Lettering::Quiet,
         ),
      );
      card.put(&entry, None);
   }
   if boosters.len() > LIST_CAP {
      build::add(
         &card,
         build::text(&more_line(boosters.len() - LIST_CAP), Lettering::Quiet),
      );
   }
   Some(card)
}

async fn open_insights(guild: u64) {
   screen::toast("Counting members");
   let members = loaded_members(guild).await;
   if members.is_empty() {
      screen::toast("Discord hasn't loaded any members of this server yet");
      return;
   }
   let server = server_name(guild)
      .await
      .unwrap_or_else(|| "this server".to_owned());
   let at = app::clock();
   let joined_within = |days: u64| {
      members
         .iter()
         .filter_map(|member| member.joined)
         .filter(|&joined| at.saturating_sub(joined) <= days * DAY_MS)
         .count()
   };
   let bots = members.iter().filter(|member| member.bot).count();
   let boosters = members
      .iter()
      .filter(|member| member.boosting.is_some())
      .count();
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      build::add(
         &root,
         build::colored(
            "Counts only the members Discord has loaded on this device.",
            Lettering::Quiet,
            GREY,
         ),
      );
      let grid = build::row(0, Gap::Small)?;
      build::add(
         &grid,
         build::stat(
            "Loaded members",
            &members.len().to_string(),
            None,
            Some(VIOLET),
         ),
      );
      build::add(
         &grid,
         build::stat(
            "Bots",
            &bots.to_string(),
            Some("Of those Discord knows"),
            None,
         ),
      );
      build::add(
         &grid,
         build::stat("Boosters", &boosters.to_string(), None, None),
      );
      build::add(
         &grid,
         build::stat(
            "Joined in 7 days",
            &joined_within(7).to_string(),
            None,
            None,
         ),
      );
      build::add(
         &grid,
         build::stat(
            "Joined in 30 days",
            &joined_within(30).to_string(),
            None,
            None,
         ),
      );
      root.put(&grid, None);
      let holder = build::scroll()?;
      let body = build::column(0, Gap::Medium)?;
      build::add(&body, months_card(&members));
      build::add(&body, newest_card(&members));
      build::add(&body, boosters_card(&members));
      holder.put(&body, None);
      root.put(&holder, None);
      let mounted = screen::open_page(&format!("Members of {server}"), &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
      })
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open member insights"),
   }
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Member insights".to_owned(),
         icon:   Some(Icon::Named("Group".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   }
}

struct MemberInsights;

#[velacord_sdk::plugin(
   description: "Adds a Member insights row that shows when people joined a server, its newest members and its boosters",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MemberInsights {
   async fn start() -> Result<(), String> {
      let entry = menu_row();
      let action = match menus::add(MENU, On::Guild, &entry) {
         Err(Trouble::OtherSystem) => {
            menus::add(MENU, Menu::Message, &Row {
               asks_first: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open_insights(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_insights(guild).await,
         None => screen::toast("This message is not in a server"),
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
         PAGE.set(None);
      }
   }
}
