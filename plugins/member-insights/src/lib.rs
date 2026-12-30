mod shared;

use velacord_sdk::{
   Message,
   Spot,
   app,
   build,
   clock,
   clock::{
      Date,
      Moment,
   },
   menus,
   menus::{
      On,
      Row,
   },
   names,
   past,
   screen,
   screen::Shown,
   view::{
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

use crate::shared::{
   GREY,
   LIST_CAP,
   ONE_DAY,
   VIOLET,
   YELLOW,
   more_line,
   span_words,
};

const MENU: u32 = 1;
const PAGE_ROOT: u32 = 10;
const NEWEST: usize = 20;
const WIDTH_OF_BAR: usize = 24;
const FRESH_ACCOUNT_MS: u64 = 7 * ONE_DAY;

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

velacord_sdk::memory! {
   PAGE: Option<Page>;
}

async fn loaded_members(guild: u64) -> Vec<Member> {
   let found = past::rows("SELECT m.k, json_extract(CAST(m.v AS TEXT), '$.joined_at'), \
       json_extract(CAST(m.v AS TEXT), '$.premium_since'), json_extract(CAST(u.v AS TEXT), '$.bot'), \
       json_extract(CAST(m.v AS TEXT), '$.nick'), json_extract(CAST(u.v AS TEXT), '$.global_name'), \
       json_extract(CAST(u.v AS TEXT), '$.username') \
       FROM members m LEFT JOIN users u ON u.k = substr(m.k, 22) WHERE m.k LIKE ?", vec![format!("{guild:020}:%")])
   .await;
   found
      .iter()
      .filter_map(|row| {
         let user = row.text(0)?.split_once(':')?.1.parse::<u64>().ok()?;
         let bot = row
            .text(3)
            .is_some_and(|value| value == "1" || value == "true");
         let name = row
            .text(4)
            .or_else(|| row.text(5))
            .or_else(|| row.text(6))
            .unwrap_or_else(|| format!("User {user}"));
         Some(Member {
            user,
            name,
            joined: row.text(1).and_then(|text| clock::read(&text)),
            boosting: row.text(2).and_then(|text| clock::read(&text)),
            bot,
         })
      })
      .collect()
}

const MONTHS_SHOWN: usize = 12;

fn month_lines(members: &[Member]) -> Vec<(String, usize)> {
   let mut lines: Vec<(Date, usize)> = Vec::with_capacity(MONTHS_SHOWN);
   let mut first = first_of_month(app::clock());
   for _ in 0..MONTHS_SHOWN {
      lines.push((first, 0));
      first = Date {
         day: 1,
         ..Date::of(first.number() - 1)
      };
   }
   for joined in members.iter().filter_map(|member| member.joined) {
      let month = first_of_month(joined);
      if let Some((_, count)) = lines.iter_mut().find(|(first, _)| *first == month) {
         *count += 1;
      }
   }
   lines
      .into_iter()
      .rev()
      .map(|(first, count)| {
         (
            format!("{} {}", &first.month_name()[..3], first.year),
            count,
         )
      })
      .collect()
}

fn first_of_month(at: u64) -> Date {
   Date {
      day: 1,
      ..Moment::here(at).date()
   }
}

fn bar(count: usize, most: usize) -> String {
   if count == 0 || most == 0 {
      return String::new();
   }
   let width = (count * WIDTH_OF_BAR).div_ceil(most).max(1);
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
      let account_age = at.saturating_sub(clock::made(member.user));
      let joined = member.joined.map(clock::long_date).unwrap_or_default();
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
               clock::long_date(since),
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
   let server = names::server(guild)
      .await
      .unwrap_or_else(|| "this server".to_owned());
   let at = app::clock();
   let joined_within = |days: u64| {
      members
         .iter()
         .filter_map(|member| member.joined)
         .filter(|&joined| at.saturating_sub(joined) <= days * ONE_DAY)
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
            "New within 7 days",
            &joined_within(7).to_string(),
            None,
            None,
         ),
      );
      build::add(
         &grid,
         build::stat(
            "New within 30 days",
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

fn row_for_menu() -> Row {
   Row::new("Member insights", "Group")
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
      let entry = row_for_menu();
      menus::keep(MENU, On::Guild, entry)?;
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
