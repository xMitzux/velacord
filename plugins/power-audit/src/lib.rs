mod page;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Tree,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   options::{
      self,
      Control,
      OptionRow,
   },
   past::{
      self,
      Cell,
   },
   screen,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Touch,
   },
};

use crate::page::Page;

const OPEN: &str = "open";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 10;
const COPY_TEXT: u32 = 11;
const REFRESH: u32 = 12;
const RED: u32 = 0xED_4245;
const GOLD: u32 = 0xF6_C453;
const BLUE: u32 = 0x5B_8DEF;
const ADMINISTRATOR: u64 = 1 << 3;

const RIGHTS: &[(u64, &str)] = &[
   (1 << 5, "Manage server"),
   (1 << 28, "Manage roles"),
   (1 << 29, "Manage webhooks"),
   (1 << 4, "Manage channels"),
   (1 << 2, "Ban"),
   (1 << 1, "Kick"),
   (1 << 40, "Time out"),
   (1 << 13, "Delete messages"),
   (1 << 17, "Ping everyone"),
   (1 << 30, "Manage emojis"),
   (1 << 33, "Manage events"),
   (1 << 24, "Move people"),
];

struct Power {
   server: String,
   owner:  bool,
   admin:  bool,
   rights: Vec<&'static str>,
   from:   Vec<String>,
}

impl Power {
   fn weight(&self) -> (bool, bool, usize) {
      (self.owner, self.admin, self.rights.len())
   }
}

thread_local! {
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn number(value: &Tree) -> Option<u64> {
   value
      .as_id()
      .or_else(|| value.as_text()?.trim().parse().ok())
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
}

fn detail(guild: &Tree, key: &str) -> Option<Tree> {
   let inner = guild
      .at("properties")
      .and_then(|properties| properties.field(key));
   inner.or_else(|| guild.field(key))
}

fn power_in(guild_id: u64, guild: &Tree, my_roles: &[u64], me: u64) -> Option<Power> {
   let server = detail(guild, "name")
      .and_then(|name| name.as_text())
      .unwrap_or_else(|| "Unknown server".to_owned());
   let owner = detail(guild, "owner_id").and_then(|id| number(&id)) == Some(me);
   let mut perms = 0u64;
   let mut from = Vec::new();
   for role in guild.list("roles") {
      let Some(id) = role.at("id").and_then(|id| number(&id)) else {
         continue;
      };
      if id != guild_id && !my_roles.contains(&id) {
         continue;
      }
      let bits = role
         .at("permissions")
         .and_then(|bits| number(&bits))
         .unwrap_or(0);
      perms |= bits;
      let strong = bits & ADMINISTRATOR != 0 || RIGHTS.iter().any(|(bit, _)| bits & bit != 0);
      if strong {
         let name = role.text("name").unwrap_or_default();
         from.push(if id == guild_id {
            "@everyone".to_owned()
         } else {
            format!("@{}", name.trim_start_matches('@'))
         });
      }
   }
   let admin = perms & ADMINISTRATOR != 0;
   let rights = if admin || owner {
      Vec::new()
   } else {
      RIGHTS
         .iter()
         .filter(|(bit, _)| perms & bit != 0)
         .map(|(_, name)| *name)
         .collect::<Vec<_>>()
   };
   (owner || admin || !rights.is_empty()).then_some(Power {
      server,
      owner,
      admin,
      rights,
      from,
   })
}

async fn gather() -> Option<(usize, Vec<Power>)> {
   let me = app::me()?;
   let guilds = match past::ask(
      "SELECT k, CAST(v AS TEXT) FROM guilds".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows.rows,
      Err(err) => {
         app::warn(&format!("power-audit: reading servers: {err}"));
         return None;
      },
   };
   let memberships = match past::ask(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{me:020}")],
   )
   .await
   {
      Ok(rows) => {
         rows
            .rows
            .iter()
            .filter_map(|row| {
               let guild = text_of(row.first())?
                  .split(':')
                  .next()?
                  .trim()
                  .parse::<u64>()
                  .ok()?;
               let roles = Tree::parse(&text_of(row.get(1))?)?
                  .items()
                  .iter()
                  .filter_map(number)
                  .collect::<Vec<_>>();
               Some((guild, roles))
            })
            .collect::<Vec<_>>()
      },
      Err(err) => {
         app::warn(&format!("power-audit: reading memberships: {err}"));
         Vec::new()
      },
   };
   let total = guilds.len();
   let mut powers = Vec::new();
   for row in &guilds {
      let Some(guild_id) = text_of(row.first()).and_then(|key| key.trim().parse::<u64>().ok())
      else {
         continue;
      };
      let Some(guild) = text_of(row.get(1)).and_then(|text| Tree::parse(&text)) else {
         continue;
      };
      let roles = memberships
         .iter()
         .find(|(guild, _)| *guild == guild_id)
         .map(|(_, roles)| roles.as_slice())
         .unwrap_or(&[]);
      if let Some(power) = power_in(guild_id, &guild, roles, me) {
         powers.push(power);
      }
   }
   powers.sort_by(|a, b| {
      b.weight()
         .cmp(&a.weight())
         .then_with(|| a.server.to_lowercase().cmp(&b.server.to_lowercase()))
   });
   Some((total, powers))
}

fn summary(total: usize, powers: &[Power]) -> String {
   if powers.is_empty() {
      return format!(
         "You have no special rights in any of your {total} servers. A stolen account couldn't do much harm there."
      );
   }
   let owned = powers.iter().filter(|power| power.owner).count();
   let admin = powers
      .iter()
      .filter(|power| power.admin && !power.owner)
      .count();
   let mut parts = Vec::new();
   if owned > 0 {
      parts.push(page::plural(
         owned as u64,
         "server you own",
         "servers you own",
      ));
   }
   if admin > 0 {
      parts.push(page::plural(
         admin as u64,
         "server where you are admin",
         "servers where you are admin",
      ));
   }
   let other = powers.len() - owned - admin;
   if other > 0 {
      parts.push(page::plural(
         other as u64,
         "server where you can moderate",
         "servers where you can moderate",
      ));
   }
   format!(
      "{} of your {total} servers give you strong rights: {}. If someone gets into your account, they get these rights too. Give back roles you no longer need.",
      powers.len(),
      parts.join(", ")
   )
}

fn describe(power: &Power) -> String {
   if power.owner {
      "Owner: you can do everything".to_owned()
   } else if power.admin {
      "Administrator: you can do everything".to_owned()
   } else {
      power.rights.join(", ")
   }
}

fn count_or_dash(count: usize) -> String {
   if count == 0 {
      "\u{2014}".to_owned()
   } else {
      count.to_string()
   }
}

async fn fill_page() {
   let Some((total, powers)) = gather().await else {
      screen::toast("Couldn't read your servers yet. Try again in a moment");
      return;
   };
   let Some(content) = build::column(0, Gap::Medium) else {
      return;
   };
   let owned = powers.iter().filter(|power| power.owner).count();
   let admin = powers
      .iter()
      .filter(|power| power.admin && !power.owner)
      .count();
   let moderate = powers.len() - owned - admin;
   if let Some(tiles) = build::row(0, Gap::Small) {
      build::add(
         &tiles,
         build::stat(
            "Servers",
            &total.to_string(),
            Some("you are in"),
            Some(BLUE),
         ),
      );
      build::add(
         &tiles,
         build::stat(
            "Owned",
            &count_or_dash(owned),
            Some("full control"),
            Some(GOLD),
         ),
      );
      build::add(
         &tiles,
         build::stat(
            "Admin",
            &count_or_dash(admin),
            Some("can do everything"),
            Some(RED),
         ),
      );
      build::add(
         &tiles,
         build::stat(
            "Moderate",
            &count_or_dash(moderate),
            Some("some strong rights"),
            None,
         ),
      );
      content.put(&tiles, None);
   }
   build::add(
      &content,
      build::text(&summary(total, &powers), Lettering::Normal),
   );
   if !powers.is_empty()
      && let Some(list) = build::card(Some("Servers with strong rights"), None)
   {
      for (index, power) in powers.iter().enumerate() {
         let Some(line) = build::column(0, Gap::Tiny) else {
            continue;
         };
         let Some(title) = build::row(0, Gap::Small) else {
            continue;
         };
         build::add(&title, build::text(&power.server, Lettering::Label));
         if power.owner {
            build::add(&title, build::badge("Owner", GOLD));
         } else if power.admin {
            build::add(&title, build::badge("Admin", RED));
         }
         line.put(&title, None);
         build::add(&line, build::text(&describe(power), Lettering::Quiet));
         if !power.owner && !power.from.is_empty() {
            build::add(
               &line,
               build::text(&format!("From {}", power.from.join(", ")), Lettering::Quiet),
            );
         }
         if index > 0 {
            build::add(&list, build::line());
         }
         list.put(&line, None);
      }
      content.put(&list, None);
   }
   if let Some(actions) = build::row(0, Gap::Small) {
      build::add(
         &actions,
         build::button(COPY_TEXT, "Copy as text", ButtonLook::Second),
      );
      build::add(
         &actions,
         build::button(REFRESH, "Refresh", ButtonLook::Second),
      );
      content.put(&actions, None);
   }
   PAGE.with_borrow_mut(|page| {
      if let Some(page) = page.as_mut() {
         page.fill(content);
      }
   });
}

async fn open_audit() {
   PAGE.set(None);
   match Page::open("Your server rights", PAGE_ROOT) {
      Some(page) => {
         PAGE.set(Some(page));
         fill_page().await;
      },
      None => screen::toast("Couldn't open your server rights"),
   }
}

async fn copy_text() {
   let Some((total, powers)) = gather().await else {
      screen::toast("Couldn't read your servers yet. Try again in a moment");
      return;
   };
   let mut lines = vec![summary(total, &powers), String::new()];
   for power in &powers {
      let mut line = format!("{}: {}", power.server, describe(power));
      if !power.owner && !power.from.is_empty() {
         line.push_str(&format!(" (from {})", power.from.join(", ")));
      }
      lines.push(line);
   }
   screen::copy(&lines.join("\n"));
   screen::toast("Copied your server rights");
}

struct PowerAudit;

#[velacord_sdk::plugin(
   description: "Lists the servers where your account has strong rights, like admin or ban, so you know what a stolen account could do",
   version: "1.1.3",
   author: "Velacord",
)]
impl Plugin for PowerAudit {
   async fn start() -> Result<(), String> {
      options::show(&[OptionRow {
         key:     OPEN.to_owned(),
         title:   "Open your server rights".to_owned(),
         about:   Some(
            "See every server where you own, admin or moderate. You can also type /serverrights"
               .to_owned(),
         ),
         control: Control::Button(None),
      }]);
      let command = commands::add(
         COMMAND,
         "serverrights",
         "Lists the servers where your account has strong rights",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("power-audit: no /serverrights: {err:?}")))
      .ok();
      HELD.set(command);
      Ok(())
   }

   async fn pressed(key: String) {
      if key == OPEN {
         open_audit().await;
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_audit().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (COPY_TEXT, Touch::Pressed) => copy_text().await,
         (REFRESH, Touch::Pressed) => {
            fill_page().await;
            screen::toast("Updated");
         },
         _ => {},
      }
   }
}
