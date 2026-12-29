mod clock;
use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
   app,
   build,
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   rest,
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Scroll,
      Touch,
   },
};

const MENU: u32 = 1;
const ROOT: u32 = 10;
const CLOSE: u32 = 11;
const ROWS: u32 = 1000;
const SHOWN_LIMIT: usize = 100;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const ORANGE: u32 = 0xF0_B232;
const BLUE: u32 = 0x5B_8DEF;

struct Invite {
   code:      String,
   channel:   String,
   creator:   Option<(u64, String)>,
   uses:      u64,
   max_uses:  u64,
   expires:   Option<u64>,
   temporary: bool,
}

struct Shown {
   _mounted: screen::Shown,
   links:    Vec<String>,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn iso_millis(text: &str) -> Option<u64> {
   let (moment, rest) = text.split_at_checked(19)?;
   let numbers = moment
      .split(|sign: char| !sign.is_ascii_digit())
      .map(|digits| digits.parse::<i64>().ok())
      .collect::<Option<Vec<_>>>()?;
   let [year, month, day, hour, minute, second] = numbers[..] else {
      return None;
   };
   if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
      return None;
   }
   let offset: i64 = match rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit()) {
      zone if zone.len() >= 6 && (zone.starts_with('+') || zone.starts_with('-')) => {
         let sign = if zone.starts_with('-') { -1 } else { 1 };
         let hours: i64 = zone.get(1..3)?.parse().ok()?;
         let minutes: i64 = zone.get(4..6)?.parse().ok()?;
         sign * (hours * 3600 + minutes * 60)
      },
      _ => 0,
   };
   let days = clock::day_number(year, usize::try_from(month).ok()?, day);
   u64::try_from((((days * 24 + hour) * 60 + minute) * 60 + second - offset) * 1000).ok()
}

fn number(value: &Tree, key: &str) -> u64 {
   value
      .field(key)
      .and_then(|found| found.as_id())
      .unwrap_or(0)
}

fn word(value: &Tree, key: &str) -> Option<String> {
   value
      .field(key)
      .and_then(|found| found.as_text())
      .filter(|text| !text.trim().is_empty())
}

fn person(user: &Tree) -> Option<(u64, String)> {
   let id = user.id("id")?;
   let name = word(user, "global_name")
      .or_else(|| word(user, "username"))
      .unwrap_or_else(|| format!("User {id}"));
   Some((id, name))
}

fn read_invite(invite: &Tree) -> Option<Invite> {
   let code = word(invite, "code")?;
   let channel = invite
      .at("channel")
      .and_then(|channel| word(&channel, "name"))
      .map_or_else(|| "Unknown channel".to_owned(), |name| format!("#{name}"));
   let max_age = number(invite, "max_age");
   let expires = word(invite, "expires_at")
      .and_then(|at| iso_millis(&at))
      .or_else(|| {
         (max_age > 0)
            .then(|| word(invite, "created_at").and_then(|at| iso_millis(&at)))
            .flatten()
            .map(|created| created + max_age * 1000)
      });
   Some(Invite {
      code,
      channel,
      creator: invite.at("inviter").and_then(|user| person(&user)),
      uses: number(invite, "uses"),
      max_uses: number(invite, "max_uses"),
      expires,
      temporary: invite.truth("temporary").unwrap_or(false),
   })
}

fn uses_text(invite: &Invite) -> String {
   match (invite.uses, invite.max_uses) {
      (1, 0) => "Used once, no limit".to_owned(),
      (uses, 0) => format!("Used {uses} times, no limit"),
      (uses, most) => format!("Used {uses} of {most} times"),
   }
}

fn invite_card(invite: &Invite, index: u32) -> Option<Node> {
   let accent = if invite.expires.is_none() {
      ORANGE
   } else {
      BLUE
   };
   let card = build::card(Some(&format!("discord.gg/{}", invite.code)), Some(accent))?;
   let creator = invite
      .creator
      .as_ref()
      .map_or("Created by an unknown person".to_owned(), |(_, name)| {
         format!("Created by {name}")
      });
   build::add(
      &card,
      build::text(
         &format!("{} \u{b7} {creator}", invite.channel),
         Lettering::Normal,
      ),
   );
   build::add(&card, build::text(&uses_text(invite), Lettering::Normal));
   let expiry = match invite.expires {
      Some(at) => format!("Expires {}", clock::stamp(at)),
      None => "Never expires".to_owned(),
   };
   build::add(&card, build::text(&expiry, Lettering::Quiet));
   let line = build::row(0, Gap::Small)?;
   if invite.temporary {
      build::add(&line, build::badge("Temporary membership", ORANGE));
   }
   build::add(
      &line,
      build::button(ROWS + index, "Copy invite link", ButtonLook::Second),
   );
   card.put(&line, None);
   Some(card)
}

fn build(server: &str, invites: &[Invite]) -> Option<(Node, Node)> {
   let root = build::column(ROOT, Gap::Medium)?;
   let tiles = build::row(0, Gap::Small)?;
   let total: u64 = invites.iter().map(|invite| invite.uses).sum();
   let never = invites
      .iter()
      .filter(|invite| invite.expires.is_none())
      .count();
   let mut by_creator: HashMap<u64, (String, u64, u64)> = HashMap::new();
   for invite in invites {
      if let Some((id, name)) = &invite.creator {
         let entry = by_creator
            .entry(*id)
            .or_insert_with(|| (name.clone(), 0, 0));
         entry.1 += invite.uses;
         entry.2 += 1;
      }
   }
   let top = by_creator
      .values()
      .max_by_key(|(_, uses, count)| (*uses, *count))
      .cloned();
   build::add(
      &tiles,
      build::stat(
         "Invites",
         &invites.len().to_string(),
         Some("active right now"),
         Some(VIOLET),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Total uses",
         &total.to_string(),
         Some("people who joined with them"),
         Some(GREEN),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Never expire",
         &never.to_string(),
         Some("work until deleted"),
         Some(ORANGE),
      ),
   );
   let (top_name, top_hint) = match top {
      Some((name, uses, _)) => {
         (
            name,
            Some(if uses == 1 {
               "1 use".to_owned()
            } else {
               format!("{uses} uses")
            }),
         )
      },
      None => ("\u{2014}".to_owned(), None),
   };
   build::add(
      &tiles,
      build::stat("Top inviter", &top_name, top_hint.as_deref(), Some(BLUE)),
   );
   root.put(&tiles, None);
   let scroll = Node::new(
      0,
      &Part::Scroll(Scroll {
         tallest: Some(460),
         columns: 1,
      }),
   )
   .ok()?;
   let list = build::column(0, Gap::Small)?;
   if invites.is_empty() {
      build::add(
         &list,
         build::text(
            &format!("{server} has no active invites."),
            Lettering::Quiet,
         ),
      );
   }
   for (index, invite) in (0u32..).zip(invites.iter().take(SHOWN_LIMIT)) {
      build::add(&list, invite_card(invite, index));
   }
   if invites.len() > SHOWN_LIMIT {
      build::add(
         &list,
         build::text(
            &format!("And {} more with fewer uses.", invites.len() - SHOWN_LIMIT),
            Lettering::Quiet,
         ),
      );
   }
   scroll.put(&list, None);
   root.put(&scroll, None);
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Main));
   Some((root, footer))
}

async fn open(guild: u64) {
   screen::toast("Loading invites");
   let response = match rest::get(format!("/guilds/{guild}/invites")).await {
      Ok(response) => response,
      Err(err) => {
         app::warn(&format!("invite-overview: {}", err.name()));
         screen::toast(match err {
            Trouble::NotReady => "Discord is still starting. Try again in a moment",
            _ => "Couldn't load the invites. Try again in a moment",
         });
         return;
      },
   };
   match response.status {
      200 => {},
      403 => {
         screen::toast("You need the Manage Server permission to see this server's invites");
         return;
      },
      429 => {
         screen::toast("Discord asked to slow down. Try again in a few seconds");
         return;
      },
      other => {
         app::warn(&format!("invite-overview: HTTP {other}"));
         screen::toast("Couldn't load the invites. Try again in a moment");
         return;
      },
   }
   let Some(list) = response.body.tree() else {
      screen::toast("Couldn't read the invites");
      return;
   };
   let items = list.items();
   let server = items
      .iter()
      .find_map(|invite| invite.at("guild").and_then(|guild| word(&guild, "name")))
      .unwrap_or_else(|| "This server".to_owned());
   let mut invites = items.iter().filter_map(read_invite).collect::<Vec<_>>();
   invites.sort_by(|left, right| {
      right
         .uses
         .cmp(&left.uses)
         .then_with(|| left.code.cmp(&right.code))
   });
   let Some((root, footer)) = build(&server, &invites) else {
      screen::toast("Couldn't open the invite overview");
      return;
   };
   let subtitle = match invites.len() {
      0 => format!("{server} \u{b7} No active invites"),
      1 => format!("{server} \u{b7} 1 active invite, most used first"),
      count => format!("{server} \u{b7} {count} active invites, most used first"),
   };
   SHOWN.set(None);
   match screen::open_dialog(
      &Dialog {
         title:    "Invites".to_owned(),
         subtitle: Some(subtitle),
         size:     DialogSize::Large,
      },
      &root,
      Some(&footer),
   ) {
      Ok(mounted) => {
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            links:    invites
               .iter()
               .take(SHOWN_LIMIT)
               .map(|invite| format!("https://discord.gg/{}", invite.code))
               .collect(),
         }));
      },
      Err(err) => {
         app::warn(&format!("invite-overview: dialog: {}", err.name()));
         screen::toast("Couldn't open the invite overview");
      },
   }
}

struct InviteOverview;

#[velacord_sdk::plugin(
   description: "Adds an Invite overview row to the server menu that lists every invite with its uses, creator and expiry",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for InviteOverview {
   async fn start() -> Result<(), String> {
      let action = menus::add(MENU, On::Guild, &Row {
         face:       Choice {
            label:  "Invite overview".to_owned(),
            icon:   Some(Icon::Named("GroupPlus".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open(id).await;
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (CLOSE, Touch::Pressed) | (_, Touch::Closed) => SHOWN.set(None),
         (tag, Touch::Pressed) if tag >= ROWS => {
            let link = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()?
                  .links
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some(link) = link {
               screen::copy(&link);
               screen::toast("Invite link copied");
            }
         },
         _ => {},
      }
   }
}
