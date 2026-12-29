mod shared;
use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord_sdk::{
   Spot,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   screen::{
      self,
      Shown,
   },
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

use crate::shared::{
   GREY,
   LIST_CAP,
   RED,
   VIOLET,
   YELLOW,
   cell_text,
   created_ms,
   created_on,
   date,
   id_list,
   more_line,
   plural,
   rows,
   user_name,
};

const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 10;
const ROWS: u32 = 1000;
const GROUP_DM: &str = "3";
const FRIEND: &str = "1";
const NAMES_IN_TITLE: usize = 3;

struct Group {
   id:        u64,
   name:      String,
   members:   usize,
   owner:     Option<u64>,
   owned:     bool,
   strangers: usize,
   last:      u64,
}

struct Page {
   _mounted: Shown,
   _root:    Node,
   targets:  Vec<(u64, String)>,
}

thread_local! {
   static REGISTERED: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

async fn friends() -> HashSet<u64> {
   rows(
      "SELECT json_extract(CAST(v AS TEXT), '$.user_id'), json_extract(CAST(v AS TEXT), '$.id'), k \
       FROM relationships WHERE CAST(json_extract(CAST(v AS TEXT), '$.type') AS TEXT) = ?",
      vec![FRIEND.to_owned()],
   )
   .await
   .iter()
   .filter_map(|row| {
      [row.first(), row.get(1), row.get(2)]
         .into_iter()
         .filter_map(cell_text)
         .find_map(|text| text.parse::<u64>().ok().filter(|id| *id != 0))
   })
   .collect()
}

async fn group_name(given: Option<String>, others: &[u64]) -> String {
   if let Some(name) = given {
      return name;
   }
   let mut names = Vec::new();
   for &person in others.iter().take(NAMES_IN_TITLE) {
      names.push(
         user_name(person)
            .await
            .unwrap_or_else(|| "someone".to_owned()),
      );
   }
   if names.is_empty() {
      return "Empty group".to_owned();
   }
   if others.len() > NAMES_IN_TITLE {
      names.push(format!("{} more", others.len() - NAMES_IN_TITLE));
   }
   names.join(", ")
}

async fn my_groups(me: u64) -> Vec<Group> {
   let friends = friends().await;
   let found = rows(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.owner_id'), \
       json_extract(CAST(v AS TEXT), '$.last_message_id'), json_extract(CAST(v AS TEXT), '$.recipient_ids'), \
       json_extract(CAST(v AS TEXT), '$.recipients') FROM channels \
       WHERE k LIKE ? AND CAST(json_extract(CAST(v AS TEXT), '$.type') AS TEXT) = ?",
      vec![format!("{:020}:%", 0), GROUP_DM.to_owned()],
   )
   .await;
   let mut groups = Vec::new();
   for row in &found {
      let Some(id) = cell_text(row.first()).and_then(|key| {
         key.split_once(':')
            .and_then(|(_, id)| id.parse::<u64>().ok())
      }) else {
         continue;
      };
      let mut others = [row.get(4), row.get(5)]
         .into_iter()
         .filter_map(cell_text)
         .map(|text| id_list(&text))
         .find(|ids| !ids.is_empty())
         .unwrap_or_default();
      others.retain(|&person| person != me);
      others.sort_unstable();
      others.dedup();
      let owner = cell_text(row.get(2)).and_then(|text| text.parse::<u64>().ok());
      let last = cell_text(row.get(3))
         .and_then(|text| text.parse::<u64>().ok())
         .map_or_else(|| created_ms(id), created_ms);
      groups.push(Group {
         id,
         name: group_name(cell_text(row.get(1)), &others).await,
         members: others.len() + 1,
         owner,
         owned: owner == Some(me),
         strangers: others
            .iter()
            .filter(|person| !friends.contains(person))
            .count(),
         last,
      });
   }
   groups.sort_by_key(|group| std::cmp::Reverse(group.last));
   groups
}

async fn group_node(group: &Group, index: u32) -> Option<Node> {
   let starter = match (group.owned, group.owner) {
      (true, _) | (false, None) => None,
      (false, Some(owner)) => {
         Some(
            user_name(owner)
               .await
               .unwrap_or_else(|| format!("User {owner}")),
         )
      },
   };
   let entry = build::column(0, Gap::Tiny)?;
   let head = build::row(0, Gap::Small)?;
   build::add(&head, build::text(&group.name, Lettering::Label));
   if group.owned {
      build::add(&head, build::badge("You own this group", YELLOW));
   }
   if group.strangers > 0 {
      build::add(
         &head,
         build::badge(
            &format!(
               "{} not your friends",
               plural(group.strangers, "member", "members")
            ),
            RED,
         ),
      );
   }
   entry.put(&head, None);
   let mut facts = vec![plural(group.members, "member", "members")];
   if let Some(starter) = starter {
      facts.push(format!("owned by {starter}"));
   }
   facts.push(format!("created {}", created_on(group.id)));
   build::add(&entry, build::text(&facts.join(" · "), Lettering::Normal));
   build::add(
      &entry,
      build::text(
         &format!("Last activity {}", date(group.last)),
         Lettering::Quiet,
      ),
   );
   build::add(
      &entry,
      build::button(
         ROWS + index,
         &format!("Open {}", group.name),
         ButtonLook::Second,
      ),
   );
   build::add(&entry, build::line());
   Some(entry)
}

async fn open_overview() {
   let Some(me) = app::me() else {
      screen::toast("Discord is still starting. Try again in a moment.");
      return;
   };
   let groups = my_groups(me).await;
   if groups.is_empty() {
      screen::toast("You aren't in any group chats");
      return;
   }
   let mut rows_built = Vec::new();
   for (index, group) in (0u32..).zip(groups.iter().take(LIST_CAP)) {
      rows_built.push(group_node(group, index).await);
   }
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      let card = build::card(Some("Your group chats"), Some(VIOLET))?;
      let grid = build::row(0, Gap::Small)?;
      build::add(
         &grid,
         build::stat("Groups", &groups.len().to_string(), None, None),
      );
      build::add(
         &grid,
         build::stat(
            "Groups you own",
            &groups
               .iter()
               .filter(|group| group.owned)
               .count()
               .to_string(),
            None,
            None,
         ),
      );
      let with_strangers = groups.iter().filter(|group| group.strangers > 0).count();
      build::add(
         &grid,
         build::stat(
            "Groups with strangers",
            &with_strangers.to_string(),
            Some("People who aren't your friends"),
            if with_strangers > 0 { Some(RED) } else { None },
         ),
      );
      card.put(&grid, None);
      root.put(&card, None);
      build::add(
         &root,
         build::colored(
            "Friends are counted from the friend list Discord has loaded on this device.",
            Lettering::Quiet,
            GREY,
         ),
      );
      let holder = build::scroll()?;
      let list = build::column(0, Gap::Small)?;
      for built in rows_built {
         build::add(&list, built);
      }
      if groups.len() > LIST_CAP {
         build::add(
            &list,
            build::text(&more_line(groups.len() - LIST_CAP), Lettering::Quiet),
         );
      }
      holder.put(&list, None);
      root.put(&holder, None);
      let mounted = screen::open_page("Your group chats", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         _root:    root,
         targets:  groups
            .iter()
            .take(LIST_CAP)
            .map(|group| (group.id, group.name.clone()))
            .collect(),
      })
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open your group chats"),
   }
}

struct GroupOverview;

#[velacord_sdk::plugin(
   description: "Adds a /groups command that lists your group chats with who owns them and how many members aren't your friends",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for GroupOverview {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "groups",
         "Show an overview of your group chats",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /groups: {}", err.name()))?;
      REGISTERED.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_overview().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (tag, Touch::Pressed) if tag >= ROWS => {
            let target = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .targets
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            let Some((id, name)) = target else {
               return;
            };
            match travel::to_channel(None, id) {
               Ok(()) => screen::toast(&format!("Opening {name}")),
               Err(err) => {
                  app::warn(&format!("group-overview: open {id}: {err:?}"));
                  screen::toast("Couldn't open that group chat");
               },
            }
         },
         _ => {},
      }
   }
}
