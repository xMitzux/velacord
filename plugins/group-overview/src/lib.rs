mod kit;
mod shared;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   host::current_user,
   log::{
      Level,
      write,
   },
   navigation::open_channel,
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      open_page,
      toast,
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
   _mounted: Mounted,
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
      names.push(user_name(person).await.unwrap_or_else(|| "someone".to_owned()));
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
      let Some(id) = cell_text(row.first())
         .and_then(|key| key.split_once(':').and_then(|(_, id)| id.parse::<u64>().ok()))
      else {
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
         strangers: others.iter().filter(|person| !friends.contains(person)).count(),
         last,
      });
   }
   groups.sort_by_key(|group| std::cmp::Reverse(group.last));
   groups
}

async fn group_node(group: &Group, index: u32) -> Option<Node> {
   let starter = match (group.owned, group.owner) {
      (true, _) | (false, None) => None,
      (false, Some(owner)) => Some(user_name(owner).await.unwrap_or_else(|| format!("User {owner}"))),
   };
   let entry = kit::column(0, Space::Xs)?;
   let head = kit::row(0, Space::Sm)?;
   kit::add(&head, kit::text(&group.name, TextStyle::Label));
   if group.owned {
      kit::add(&head, kit::badge("You own this group", YELLOW));
   }
   if group.strangers > 0 {
      kit::add(
         &head,
         kit::badge(
            &format!("{} not your friends", plural(group.strangers, "member", "members")),
            RED,
         ),
      );
   }
   entry.insert(&head, None);
   let mut facts = vec![plural(group.members, "member", "members")];
   if let Some(starter) = starter {
      facts.push(format!("owned by {starter}"));
   }
   facts.push(format!("created {}", created_on(group.id)));
   kit::add(&entry, kit::text(&facts.join(" · "), TextStyle::Body));
   kit::add(
      &entry,
      kit::text(&format!("Last activity {}", date(group.last)), TextStyle::Muted),
   );
   kit::add(
      &entry,
      kit::button(ROWS + index, &format!("Open {}", group.name), ButtonStyle::Secondary),
   );
   kit::add(&entry, kit::divider());
   Some(entry)
}

async fn open_overview() {
   let Some(me) = current_user() else {
      toast("Discord is still starting. Try again in a moment.");
      return;
   };
   let groups = my_groups(me).await;
   if groups.is_empty() {
      toast("You aren't in any group chats");
      return;
   }
   let mut rows_built = Vec::new();
   for (index, group) in (0u32..).zip(groups.iter().take(LIST_CAP)) {
      rows_built.push(group_node(group, index).await);
   }
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let card = kit::card(Some("Your group chats"), Some(VIOLET))?;
      let grid = kit::row(0, Space::Sm)?;
      kit::add(&grid, kit::stat("Groups", &groups.len().to_string(), None, None));
      kit::add(
         &grid,
         kit::stat(
            "Groups you own",
            &groups.iter().filter(|group| group.owned).count().to_string(),
            None,
            None,
         ),
      );
      let with_strangers = groups.iter().filter(|group| group.strangers > 0).count();
      kit::add(
         &grid,
         kit::stat(
            "Groups with strangers",
            &with_strangers.to_string(),
            Some("People who aren't your friends"),
            if with_strangers > 0 { Some(RED) } else { None },
         ),
      );
      card.insert(&grid, None);
      root.insert(&card, None);
      kit::add(
         &root,
         kit::tinted(
            "Friends are counted from the friend list Discord has loaded on this device.",
            TextStyle::Muted,
            GREY,
         ),
      );
      let holder = kit::scroll()?;
      let list = kit::column(0, Space::Sm)?;
      for built in rows_built {
         kit::add(&list, built);
      }
      if groups.len() > LIST_CAP {
         kit::add(&list, kit::text(&more_line(groups.len() - LIST_CAP), TextStyle::Muted));
      }
      holder.insert(&list, None);
      root.insert(&holder, None);
      let mounted = open_page("Your group chats", &root).ok()?;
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
      None => toast("Couldn't open your group chats"),
   }
}

struct GroupOverview;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Adds a /groups command that lists your group chats with who owns them and how many members aren't your friends",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for GroupOverview {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "groups", "Show an overview of your group chats", None)
         .map_err(|err| format!("no /groups: {}", err.name()))?;
      REGISTERED.set(Some(command));
      Ok(())
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open_overview().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (tag, Event::Press) if tag >= ROWS => {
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
            match open_channel(None, id) {
               Ok(()) => toast(&format!("Opening {name}")),
               Err(err) => {
                  write(Level::Warn, &format!("group-overview: open {id}: {err:?}"));
                  toast("Couldn't open that group chat");
               },
            }
         },
         _ => {},
      }
   }
}
