mod clock;
mod kit;

use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::{
      RequestError,
      get,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Scroll,
      Space,
      TextStyle,
      add_menu_action,
      copy,
      open_dialog,
      toast,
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
   _mounted: Mounted,
   links:    Vec<String>,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn iso_millis(text: &str) -> Option<u64> {
   let year: i64 = text.get(0..4)?.parse().ok()?;
   let month: i64 = text.get(5..7)?.parse().ok()?;
   let day: i64 = text.get(8..10)?.parse().ok()?;
   let hour: i64 = text.get(11..13)?.parse().ok()?;
   let minute: i64 = text.get(14..16)?.parse().ok()?;
   let second: i64 = text.get(17..19)?.parse().ok()?;
   if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
      return None;
   }
   let offset: i64 = match text.get(19..).map(|rest| rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit())) {
      Some(zone) if zone.len() >= 6 && (zone.starts_with('+') || zone.starts_with('-')) => {
         let sign = if zone.starts_with('-') { -1 } else { 1 };
         let hours: i64 = zone.get(1..3)?.parse().ok()?;
         let minutes: i64 = zone.get(4..6)?.parse().ok()?;
         sign * (hours * 3600 + minutes * 60)
      },
      _ => 0,
   };
   let shift = (14 - month) / 12;
   let years = year + 4800 - shift;
   let months = month + 12 * shift - 3;
   let julian =
      day + (153 * months + 2) / 5 + 365 * years + years / 4 - years / 100 + years / 400 - 32045;
   let days = julian - 2_440_588;
   u64::try_from((days * 86_400 + hour * 3600 + minute * 60 + second - offset) * 1000).ok()
}

fn number(value: &Value, key: &str) -> u64 {
   value.get(key).and_then(|found| found.unsigned()).unwrap_or(0)
}

fn word(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)
      .and_then(|found| found.text())
      .filter(|text| !text.trim().is_empty())
}

fn person(user: &Value) -> Option<(u64, String)> {
   let id = user.get("id").and_then(|id| id.unsigned())?;
   let name = word(user, "global_name")
      .or_else(|| word(user, "username"))
      .unwrap_or_else(|| format!("User {id}"));
   Some((id, name))
}

fn read_invite(invite: &Value) -> Option<Invite> {
   let code = word(invite, "code")?;
   let channel = invite
      .get("channel")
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
      creator: invite.get("inviter").and_then(|user| person(&user)),
      uses: number(invite, "uses"),
      max_uses: number(invite, "max_uses"),
      expires,
      temporary: invite.get("temporary").and_then(|flag| flag.boolean()).unwrap_or(false),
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
   let accent = if invite.expires.is_none() { ORANGE } else { BLUE };
   let card = kit::card(Some(&format!("discord.gg/{}", invite.code)), Some(accent))?;
   let creator = invite
      .creator
      .as_ref()
      .map_or("Created by an unknown person".to_owned(), |(_, name)| format!("Created by {name}"));
   kit::add(&card, kit::text(&format!("{} \u{b7} {creator}", invite.channel), TextStyle::Body));
   kit::add(&card, kit::text(&uses_text(invite), TextStyle::Body));
   let expiry = match invite.expires {
      Some(at) => format!("Expires {}", clock::stamp(at)),
      None => "Never expires".to_owned(),
   };
   kit::add(&card, kit::text(&expiry, TextStyle::Muted));
   let line = kit::row(0, Space::Sm)?;
   if invite.temporary {
      kit::add(&line, kit::badge("Temporary membership", ORANGE));
   }
   kit::add(&line, kit::button(ROWS + index, "Copy invite link", ButtonStyle::Secondary));
   card.insert(&line, None);
   Some(card)
}

fn build(server: &str, invites: &[Invite]) -> Option<(Node, Node)> {
   let root = kit::column(ROOT, Space::Md)?;
   let tiles = kit::row(0, Space::Sm)?;
   let total: u64 = invites.iter().map(|invite| invite.uses).sum();
   let never = invites.iter().filter(|invite| invite.expires.is_none()).count();
   let mut by_creator: HashMap<u64, (String, u64, u64)> = HashMap::new();
   for invite in invites {
      if let Some((id, name)) = &invite.creator {
         let entry = by_creator.entry(*id).or_insert_with(|| (name.clone(), 0, 0));
         entry.1 += invite.uses;
         entry.2 += 1;
      }
   }
   let top = by_creator
      .values()
      .max_by_key(|(_, uses, count)| (*uses, *count))
      .cloned();
   kit::add(&tiles, kit::stat("Invites", &invites.len().to_string(), Some("active right now"), Some(VIOLET)));
   kit::add(&tiles, kit::stat("Total uses", &total.to_string(), Some("people who joined with them"), Some(GREEN)));
   kit::add(&tiles, kit::stat("Never expire", &never.to_string(), Some("work until deleted"), Some(ORANGE)));
   let (top_name, top_hint) = match top {
      Some((name, uses, _)) => (name, Some(if uses == 1 { "1 use".to_owned() } else { format!("{uses} uses") })),
      None => ("\u{2014}".to_owned(), None),
   };
   kit::add(&tiles, kit::stat("Top inviter", &top_name, top_hint.as_deref(), Some(BLUE)));
   root.insert(&tiles, None);
   let scroll = Node::create(
      0,
      &Component::Scroll(Scroll {
         max_height: Some(460),
         columns:    1,
      }),
   )
   .ok()?;
   let list = kit::column(0, Space::Sm)?;
   if invites.is_empty() {
      kit::add(&list, kit::text(&format!("{server} has no active invites."), TextStyle::Muted));
   }
   for (index, invite) in (0u32..).zip(invites.iter().take(SHOWN_LIMIT)) {
      kit::add(&list, invite_card(invite, index));
   }
   if invites.len() > SHOWN_LIMIT {
      kit::add(
         &list,
         kit::text(
            &format!("And {} more with fewer uses.", invites.len() - SHOWN_LIMIT),
            TextStyle::Muted,
         ),
      );
   }
   scroll.insert(&list, None);
   root.insert(&scroll, None);
   let footer = kit::row(0, Space::Sm)?;
   kit::add(&footer, kit::button(CLOSE, "Close", ButtonStyle::Primary));
   Some((root, footer))
}

async fn open(guild: u64) {
   toast("Loading invites");
   let response = match get(format!("/guilds/{guild}/invites")).await {
      Ok(response) => response,
      Err(err) => {
         write(Level::Warn, &format!("invite-overview: {}", err.name()));
         toast(match err {
            RequestError::NoSessionYet => "Discord is still starting. Try again in a moment",
            _ => "Couldn't load the invites. Try again in a moment",
         });
         return;
      },
   };
   match response.status {
      200 => {},
      403 => {
         toast("You need the Manage Server permission to see this server's invites");
         return;
      },
      429 => {
         toast("Discord asked to slow down. Try again in a few seconds");
         return;
      },
      other => {
         write(Level::Warn, &format!("invite-overview: HTTP {other}"));
         toast("Couldn't load the invites. Try again in a moment");
         return;
      },
   }
   let Some(list) = Value::parse(&response.body) else {
      toast("Couldn't read the invites");
      return;
   };
   let items = list.items();
   let server = items
      .iter()
      .find_map(|invite| invite.get("guild").and_then(|guild| word(&guild, "name")))
      .unwrap_or_else(|| "This server".to_owned());
   let mut invites = items.iter().filter_map(read_invite).collect::<Vec<_>>();
   invites.sort_by(|left, right| right.uses.cmp(&left.uses).then_with(|| left.code.cmp(&right.code)));
   let Some((root, footer)) = build(&server, &invites) else {
      toast("Couldn't open the invite overview");
      return;
   };
   let subtitle = match invites.len() {
      0 => format!("{server} \u{b7} No active invites"),
      1 => format!("{server} \u{b7} 1 active invite, most used first"),
      count => format!("{server} \u{b7} {count} active invites, most used first"),
   };
   SHOWN.set(None);
   match open_dialog(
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
         write(Level::Warn, &format!("invite-overview: dialog: {}", err.name()));
         toast("Couldn't open the invite overview");
      },
   }
}

struct InviteOverview;

#[velacord_sdk::plugin(
   grants: [discord_read],
   description: "Adds an Invite overview row to the server menu that lists every invite with its uses, creator and expiry",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for InviteOverview {
   async fn init() -> Result<(), String> {
      let action = add_menu_action(MENU, MenuTarget::Guild, &MenuAction {
         row:         Choice {
            label:  "Invite overview".to_owned(),
            icon:   Some(Icon::Mana("GroupPlus".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open(id).await;
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (CLOSE, Event::Press) | (_, Event::Dismissed) => SHOWN.set(None),
         (tag, Event::Press) if tag >= ROWS => {
            let link = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()?
                  .links
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some(link) = link {
               copy(&link);
               toast("Invite link copied");
            }
         },
         _ => {},
      }
   }
}
