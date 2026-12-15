mod kit;
mod shared;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   host::now,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      TextStyle,
      UiError,
      add_menu_action,
      add_message_action,
      open_page,
      toast,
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
   _mounted: Mounted,
   _root:    Node,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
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
         let user = cell_text(row.first())?.split_once(':')?.1.parse::<u64>().ok()?;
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
   let (mut year, mut month) = month_of(now());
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
   let card = kit::card(Some("Joins per month"), Some(VIOLET))?;
   let lines = month_lines(members);
   let most = lines.iter().map(|(_, count)| *count).max().unwrap_or(0);
   for (label, count) in &lines {
      kit::add(
         &card,
         kit::text(&format!("{label}  {} {count}", bar(*count, most)), TextStyle::Code),
      );
   }
   Some(card)
}

fn newest_card(members: &[Member]) -> Option<Node> {
   let card = kit::card(Some("Newest members"), None)?;
   let mut newest = members
      .iter()
      .filter(|member| member.joined.is_some())
      .collect::<Vec<_>>();
   newest.sort_by_key(|member| std::cmp::Reverse(member.joined));
   if newest.is_empty() {
      kit::add(&card, kit::text("No join dates are known yet.", TextStyle::Muted));
   }
   let at = now();
   for member in newest.into_iter().take(NEWEST) {
      let entry = kit::column(0, Space::Xs)?;
      let head = kit::row(0, Space::Xs)?;
      kit::add(&head, kit::text(&member.name, TextStyle::Label));
      if member.bot {
         kit::add(&head, kit::badge("Bot", GREY));
      }
      entry.insert(&head, None);
      let account_age = at.saturating_sub(created_ms(member.user));
      let joined = member.joined.map(date).unwrap_or_default();
      if account_age < FRESH_ACCOUNT_MS {
         kit::add(
            &entry,
            kit::tinted(
               &format!("Joined {joined} · new account, only {} old", span_words(account_age)),
               TextStyle::Body,
               YELLOW,
            ),
         );
      } else {
         kit::add(
            &entry,
            kit::text(
               &format!("Joined {joined} · account {} old", span_words(account_age)),
               TextStyle::Muted,
            ),
         );
      }
      card.insert(&entry, None);
   }
   Some(card)
}

fn boosters_card(members: &[Member]) -> Option<Node> {
   let card = kit::card(Some("Boosters"), None)?;
   let mut boosters = members
      .iter()
      .filter(|member| member.boosting.is_some())
      .collect::<Vec<_>>();
   boosters.sort_by_key(|member| member.boosting);
   if boosters.is_empty() {
      kit::add(&card, kit::text("No loaded member is boosting.", TextStyle::Muted));
   }
   let at = now();
   for member in boosters.iter().take(LIST_CAP) {
      let since = member.boosting.unwrap_or(at);
      let entry = kit::column(0, Space::Xs)?;
      kit::add(&entry, kit::text(&member.name, TextStyle::Label));
      kit::add(
         &entry,
         kit::text(
            &format!("Boosting since {} ({})", date(since), span_words(at.saturating_sub(since))),
            TextStyle::Muted,
         ),
      );
      card.insert(&entry, None);
   }
   if boosters.len() > LIST_CAP {
      kit::add(&card, kit::text(&more_line(boosters.len() - LIST_CAP), TextStyle::Muted));
   }
   Some(card)
}

async fn open_insights(guild: u64) {
   toast("Counting members");
   let members = loaded_members(guild).await;
   if members.is_empty() {
      toast("Discord hasn't loaded any members of this server yet");
      return;
   }
   let server = server_name(guild).await.unwrap_or_else(|| "this server".to_owned());
   let at = now();
   let joined_within = |days: u64| {
      members
         .iter()
         .filter_map(|member| member.joined)
         .filter(|&joined| at.saturating_sub(joined) <= days * DAY_MS)
         .count()
   };
   let bots = members.iter().filter(|member| member.bot).count();
   let boosters = members.iter().filter(|member| member.boosting.is_some()).count();
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      kit::add(
         &root,
         kit::tinted(
            "Counts only the members Discord has loaded on this device.",
            TextStyle::Muted,
            GREY,
         ),
      );
      let grid = kit::row(0, Space::Sm)?;
      kit::add(&grid, kit::stat("Loaded members", &members.len().to_string(), None, Some(VIOLET)));
      kit::add(&grid, kit::stat("Bots", &bots.to_string(), Some("Of those Discord knows"), None));
      kit::add(&grid, kit::stat("Boosters", &boosters.to_string(), None, None));
      kit::add(&grid, kit::stat("Joined in 7 days", &joined_within(7).to_string(), None, None));
      kit::add(&grid, kit::stat("Joined in 30 days", &joined_within(30).to_string(), None, None));
      root.insert(&grid, None);
      let holder = kit::scroll()?;
      let body = kit::column(0, Space::Md)?;
      kit::add(&body, months_card(&members));
      kit::add(&body, newest_card(&members));
      kit::add(&body, boosters_card(&members));
      holder.insert(&body, None);
      root.insert(&holder, None);
      let mounted = open_page(&format!("Members of {server}"), &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
      })
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open member insights"),
   }
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Member insights".to_owned(),
         icon:   Some(Icon::Mana("Group".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

struct MemberInsights;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Adds a Member insights row that shows when people joined a server, its newest members and its boosters",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for MemberInsights {
   async fn init() -> Result<(), String> {
      let entry = menu_row();
      let action = match add_menu_action(MENU, MenuTarget::Guild, &entry) {
         Err(UiError::NotOnThisPlatform) => {
            add_message_action(MENU, &MenuAction {
               conditional: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open_insights(id).await;
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => open_insights(guild).await,
         None => toast("This message is not in a server"),
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if tag == PAGE_ROOT && matches!(event, Event::Dismissed) {
         PAGE.set(None);
      }
   }
}
