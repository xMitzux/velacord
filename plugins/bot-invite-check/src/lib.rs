mod clock;
use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Takes,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   past,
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
      Touch,
   },
};

const ROW: u32 = 1;
const COMMAND: u32 = 2;
const CLOSE: u32 = 3;
const COPY_ID: u32 = 4;
const RED: u32 = 0xF2_3F_43;
const ORANGE: u32 = 0xF0_B2_32;
const GREEN: u32 = 0x23_A5_5A;
const DAY_MS: u64 = 86_400_000;
const VERIFIED_BOT: u64 = 1 << 16;
const NOTE: u32 = 5;
const OPAQUE: u32 = 0xFF00_0000;
const MAX_REMEMBERED: usize = 2000;
const MOST_INLINE: usize = 2;

const DISCORD_HOSTS: [&str; 6] = [
   "discord.com",
   "www.discord.com",
   "ptb.discord.com",
   "canary.discord.com",
   "discordapp.com",
   "www.discordapp.com",
];

const PERMISSIONS: &[(u32, &str, bool)] = &[
   (3, "Administrator", true),
   (5, "Manage server", true),
   (28, "Manage roles", true),
   (4, "Manage channels", true),
   (2, "Ban members", true),
   (1, "Kick members", true),
   (29, "Manage webhooks", true),
   (17, "Mention @everyone, @here and all roles", true),
   (13, "Manage messages", true),
   (40, "Time out members", true),
   (0, "Create invites", false),
   (6, "Add reactions", false),
   (7, "View audit log", false),
   (8, "Priority speaker", false),
   (9, "Video", false),
   (10, "View channels", false),
   (11, "Send messages", false),
   (12, "Send text-to-speech messages", false),
   (14, "Embed links", false),
   (15, "Attach files", false),
   (16, "Read message history", false),
   (18, "Use external emojis", false),
   (19, "View server insights", false),
   (20, "Connect to voice", false),
   (21, "Speak", false),
   (22, "Mute members", false),
   (23, "Deafen members", false),
   (24, "Move members", false),
   (25, "Use voice activity", false),
   (26, "Change nickname", false),
   (27, "Manage nicknames", false),
   (30, "Manage emojis, stickers and sounds", false),
   (31, "Use application commands", false),
   (32, "Request to speak", false),
   (33, "Manage events", false),
   (34, "Manage threads", false),
   (35, "Create public threads", false),
   (36, "Create private threads", false),
   (37, "Use external stickers", false),
   (38, "Send messages in threads", false),
   (39, "Use activities", false),
   (41, "View creator monetization analytics", false),
   (42, "Use soundboard", false),
   (43, "Create emojis, stickers and sounds", false),
   (44, "Create events", false),
   (45, "Use external sounds", false),
   (46, "Send voice messages", false),
   (49, "Create polls", false),
   (50, "Use external apps", false),
   (51, "Pin messages", false),
   (52, "Bypass slowmode", false),
];

const SCOPES: &[(&str, &str, bool)] = &[
   ("bot", "Adds a bot to a server you pick", false),
   (
      "applications.commands",
      "Adds the app's slash commands",
      false,
   ),
   ("identify", "Sees your username, avatar and banner", false),
   ("email", "Shares your email address with the app", true),
   ("guilds", "Sees the list of servers you are in", false),
   ("guilds.join", "Lets the app add you to servers", true),
   (
      "guilds.members.read",
      "Sees your nickname, roles and join date in your servers",
      false,
   ),
   (
      "connections",
      "Sees your linked accounts like Steam or YouTube",
      true,
   ),
   ("gdm.join", "Lets the app add you to group chats", true),
   ("relationships.read", "Sees your friends list", true),
   (
      "dm_channels.read",
      "Sees who you have direct messages with",
      true,
   ),
   (
      "messages.read",
      "Reads the messages in your Discord app",
      true,
   ),
   ("rpc", "Controls your Discord app on this computer", true),
   ("rpc.notifications.read", "Reads your notifications", true),
   ("rpc.voice.read", "Sees your voice settings", true),
   ("rpc.voice.write", "Changes your voice settings", true),
   ("rpc.video.read", "Sees your camera settings", true),
   ("rpc.video.write", "Changes your camera settings", true),
   (
      "rpc.screenshare.read",
      "Sees your screen share settings",
      true,
   ),
   (
      "rpc.screenshare.write",
      "Changes your screen share settings",
      true,
   ),
   ("rpc.activities.write", "Changes your activity", true),
   ("activities.read", "Sees your activities", false),
   ("activities.write", "Updates your activity", false),
   ("voice", "Joins voice chats for you", true),
   (
      "webhook.incoming",
      "Creates a webhook in a channel you pick",
      false,
   ),
   (
      "role_connections.write",
      "Updates your linked role data",
      false,
   ),
   (
      "applications.builds.read",
      "Reads the app's game builds",
      false,
   ),
   ("applications.builds.upload", "Uploads game builds", false),
   (
      "applications.entitlements",
      "Sees what you bought from the app",
      false,
   ),
   (
      "applications.store.update",
      "Changes the app's store listing",
      false,
   ),
   ("openid", "Signs you in to the app", false),
   ("presences.read", "Sees your online status", false),
];

struct Invite {
   link:          String,
   client_id:     u64,
   scopes:        Vec<String>,
   permissions:   u64,
   guild:         Option<u64>,
   redirect:      Option<String>,
   response_type: Option<String>,
}

#[derive(Clone)]
struct App {
   name:     Option<String>,
   about:    Option<String>,
   verified: bool,
   servers:  Option<u64>,
}

struct Shown {
   _mounted:  screen::Shown,
   _nodes:    Vec<Node>,
   client_id: u64,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static DECORATOR: RefCell<Option<Marker>> = const { RefCell::new(None) };
   static NOTES: RefCell<Notes> = RefCell::new(Notes::default());
}

#[derive(Default)]
struct Notes {
   found: HashMap<u64, Option<(String, u32)>>,
   order: VecDeque<u64>,
   apps:  HashMap<u64, Option<App>>,
}

impl Notes {
   fn remember(&mut self, id: u64, note: Option<(String, u32)>) {
      if self.found.insert(id, note).is_none() {
         self.order.push_back(id);
      }
      while self.order.len() > MAX_REMEMBERED {
         if let Some(old) = self.order.pop_front() {
            self.found.remove(&old);
         }
      }
      if self.apps.len() > MAX_REMEMBERED {
         self.apps.clear();
      }
   }
}

fn decode_percent(text: &str) -> String {
   let bytes = text.as_bytes();
   let mut out = Vec::with_capacity(bytes.len());
   let mut index = 0;
   while index < bytes.len() {
      match bytes[index] {
         b'+' => out.push(b' '),
         b'%' if index + 2 < bytes.len() => {
            let digit = |byte: u8| char::from(byte).to_digit(16);
            match (digit(bytes[index + 1]), digit(bytes[index + 2])) {
               (Some(high), Some(low)) => {
                  out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                  index += 2;
               },
               _ => out.push(b'%'),
            }
         },
         byte => out.push(byte),
      }
      index += 1;
   }
   String::from_utf8_lossy(&out).into_owned()
}

fn is_authorize_path(path: &str) -> bool {
   let path = path.trim_end_matches('/').to_ascii_lowercase();
   if path == "/oauth2/authorize" || path == "/api/oauth2/authorize" {
      return true;
   }
   path
      .strip_prefix("/api/v")
      .and_then(|rest| rest.split_once('/'))
      .is_some_and(|(version, rest)| {
         version.chars().all(|digit| digit.is_ascii_digit()) && rest == "oauth2/authorize"
      })
}

fn authorize_links(text: &str) -> Vec<String> {
   let mut found: Vec<String> = Vec::new();
   for piece in text.split(|letter: char| {
      letter.is_whitespace() || matches!(letter, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']')
   }) {
      let bare = piece
         .trim_start_matches("https://")
         .trim_start_matches("http://")
         .trim_end_matches(['.', ',', '!', '*', '_', '|', '~', '`']);
      let (host, rest) = bare
         .find(['/', '?'])
         .map_or((bare, ""), |at| bare.split_at(at));
      if !DISCORD_HOSTS.contains(&host.to_ascii_lowercase().as_str()) {
         continue;
      }
      let path = rest.split(['?', '#']).next().unwrap_or_default();
      if is_authorize_path(path) {
         let link = format!("https://{bare}");
         if !found.contains(&link) {
            found.push(link);
         }
      }
   }
   found
}

fn parse_invite(link: &str) -> Option<Invite> {
   let query = link
      .split_once('?')?
      .1
      .split('#')
      .next()
      .unwrap_or_default();
   let mut invite = Invite {
      link:          link.to_owned(),
      client_id:     0,
      scopes:        Vec::new(),
      permissions:   0,
      guild:         None,
      redirect:      None,
      response_type: None,
   };
   for pair in query.split('&') {
      let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
      let value = decode_percent(value);
      match name.to_ascii_lowercase().as_str() {
         "client_id" => invite.client_id = value.trim().parse().unwrap_or(0),
         "scope" => {
            invite.scopes = value
               .split([' ', ','])
               .map(str::trim)
               .filter(|scope| !scope.is_empty())
               .map(str::to_owned)
               .collect();
         },
         "permissions" => invite.permissions = value.trim().parse().unwrap_or(0),
         "guild_id" => invite.guild = value.trim().parse().ok(),
         "redirect_uri" => invite.redirect = Some(value).filter(|uri| !uri.is_empty()),
         "response_type" => invite.response_type = Some(value).filter(|kind| !kind.is_empty()),
         _ => {},
      }
   }
   (invite.client_id != 0).then_some(invite)
}

fn host_of(link: &str) -> Option<String> {
   let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
   let host = rest.split(['/', '?', '#']).next()?;
   let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
   let host = host.split(':').next()?.to_ascii_lowercase();
   (!host.is_empty()).then_some(host)
}

fn is_discord_host(host: &str) -> bool {
   ["discord.com", "discordapp.com", "discord.gg"]
      .iter()
      .any(|root| host == *root || host.ends_with(&format!(".{root}")))
}

async fn app_info(client_id: u64) -> Option<App> {
   let response = match rest::get(format!("/applications/{client_id}/rpc")).await {
      Ok(response) => response,
      Err(err) => {
         let reason = match err {
            Trouble::NotReady => "no session yet",
            Trouble::Offline => "network",
            _ => "bad path",
         };
         app::note(&format!("bot-invite-check: app lookup failed: {reason}"));
         return None;
      },
   };
   if response.status != 200 {
      app::note(&format!(
         "bot-invite-check: app lookup answered {}",
         response.status
      ));
      return None;
   }
   let json = response.body.tree()?;
   let text = |key: &str| {
      json
         .field(key)
         .and_then(|value| value.as_text())
         .filter(|text| !text.trim().is_empty())
   };
   let bot_flags = json.id("bot/public_flags").unwrap_or(0);
   let verified = bot_flags & VERIFIED_BOT != 0
      || json.truth("is_verified") == Some(true)
      || json.truth("verified") == Some(true);
   Some(App {
      name: text("name"),
      about: text("description").or_else(|| text("summary")),
      verified,
      servers: json.id("approximate_guild_count"),
   })
}

fn granted(permissions: u64) -> (Vec<&'static str>, Vec<String>) {
   let mut dangerous = Vec::new();
   let mut ordinary = Vec::new();
   for bit in 0..64u32 {
      if permissions & (1u64 << bit) == 0 {
         continue;
      }
      match PERMISSIONS.iter().find(|(known, _, _)| *known == bit) {
         Some((_, name, true)) => dangerous.push(*name),
         Some((_, name, false)) => ordinary.push((*name).to_owned()),
         None => ordinary.push(format!("Unknown permission (number {bit})")),
      }
   }
   let order = |name: &&str| {
      PERMISSIONS
         .iter()
         .position(|(_, known, _)| known == name)
         .unwrap_or(usize::MAX)
   };
   dangerous.sort_by_key(order);
   (dangerous, ordinary)
}

fn scope_notes(invite: &Invite) -> Vec<(String, bool)> {
   let mut notes = invite
      .scopes
      .iter()
      .map(|scope| {
         SCOPES
            .iter()
            .find(|(known, _, _)| known == scope)
            .map_or_else(
               || {
                  (
                     format!("{scope}: an access right Velacord does not know"),
                     false,
                  )
               },
               |(_, meaning, risky)| (format!("{scope}: {meaning}"), *risky),
            )
      })
      .collect::<Vec<_>>();
   if let Some(redirect) = &invite.redirect {
      match host_of(redirect) {
         Some(host) if !is_discord_host(&host) => notes.push((
            format!("Sends you to {host} afterwards. This is a site outside Discord, so make sure you trust it"),
            true,
         )),
         Some(_) => {},
         None => notes.push(("Sends you to an unreadable address afterwards".to_owned(), true)),
      }
   }
   if invite
      .response_type
      .as_deref()
      .is_some_and(|kind| kind.eq_ignore_ascii_case("token"))
   {
      notes.push((
         "Hands a login token for your account straight to that site".to_owned(),
         true,
      ));
   }
   notes
}

fn verdict(dangerous: &[&str]) -> (String, u32) {
   if dangerous.contains(&"Administrator") {
      return (
         "Asks for Administrator: full control of your server".to_owned(),
         RED,
      );
   }
   match dangerous.len() {
      0 => ("No dangerous rights".to_owned(), GREEN),
      1 => ("Asks for 1 dangerous right".to_owned(), ORANGE),
      many => (format!("Asks for {many} dangerous rights"), ORANGE),
   }
}

fn show(invite: &Invite, app: Option<&App>) -> Option<()> {
   let root = build::column(0, Gap::Medium)?;
   let name = app
      .and_then(|app| app.name.clone())
      .unwrap_or_else(|| "Unknown app".to_owned());
   build::add(&root, build::text(&name, Lettering::Title));
   if let Some(about) = app.and_then(|app| app.about.as_ref()) {
      build::add(&root, build::text(about, Lettering::Quiet));
   }
   if app.is_none() {
      build::add(
         &root,
         build::text(
            "Discord did not share details about this app. It may have been deleted.",
            Lettering::Quiet,
         ),
      );
   }
   let (dangerous, ordinary) = granted(invite.permissions);
   let (summary, color) = verdict(&dangerous);
   let created = clock::snowflake_ms(invite.client_id);
   let age_days = app::clock().saturating_sub(created) / DAY_MS;
   let stats = build::row(0, Gap::Small)?;
   build::add(&stats, build::stat("Verdict", &summary, None, Some(color)));
   let age_hint = format!("Created {}", clock::date(created));
   let age_color = (age_days < 30).then_some(ORANGE);
   build::add(
      &stats,
      build::stat(
         "App age",
         &clock::span(app::clock().saturating_sub(created)),
         Some(age_hint.as_str()),
         age_color,
      ),
   );
   if let Some(app) = app {
      let (badge, hint) = if app.verified {
         ("Verified", "Discord checked who runs this bot")
      } else {
         ("No badge", "No verified badge was found")
      };
      build::add(&stats, build::stat("Verified", badge, Some(hint), None));
      if let Some(servers) = app.servers {
         build::add(
            &stats,
            build::stat("Servers", &format!("About {servers}"), None, None),
         );
      }
   }
   build::add(&root, Some(stats));
   if age_days < 30 {
      build::add(
         &root,
         build::colored(
            "This app is less than a month old. Scam bots are often brand new.",
            Lettering::Label,
            ORANGE,
         ),
      );
   }
   let rights = build::card(
      Some("Rights in your server"),
      (!dangerous.is_empty()).then_some(RED),
   )?;
   if dangerous.is_empty() && ordinary.is_empty() {
      build::add(
         &rights,
         build::text("No server rights requested", Lettering::Quiet),
      );
   }
   for name in &dangerous {
      build::add(&rights, build::colored(name, Lettering::Label, RED));
   }
   if !ordinary.is_empty() {
      build::add(
         &rights,
         build::text(&ordinary.join(", "), Lettering::Normal),
      );
   }
   build::add(&root, Some(rights));
   let notes = scope_notes(invite);
   let risky = notes.iter().filter(|(_, risky)| *risky).count();
   let access = build::card(
      Some("Access to your account"),
      (risky > 0).then_some(ORANGE),
   )?;
   if notes.is_empty() {
      build::add(
         &access,
         build::text("No access rights listed", Lettering::Quiet),
      );
   }
   for (note, risky) in notes
      .iter()
      .filter(|(_, risky)| *risky)
      .chain(notes.iter().filter(|(_, risky)| !*risky))
   {
      if *risky {
         build::add(&access, build::colored(note, Lettering::Label, ORANGE));
      } else {
         build::add(&access, build::text(note, Lettering::Normal));
      }
   }
   build::add(&root, Some(access));
   let mut facts = vec![format!("App ID: {}", invite.client_id)];
   if let Some(guild) = invite.guild {
      facts.push(format!("Picks the server with ID {guild} for you"));
   }
   for fact in facts {
      build::add(&root, build::text(&fact, Lettering::Quiet));
   }
   build::add(
      &root,
      build::text("This check never opens the link.", Lettering::Quiet),
   );
   let footer = build::row(0, Gap::Small)?;
   build::add(&footer, build::button(CLOSE, "Close", ButtonLook::Second));
   build::add(
      &footer,
      build::button(COPY_ID, "Copy app ID", ButtonLook::Second),
   );
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Bot invite check".to_owned(),
         subtitle: Some(shortened_link(&invite.link)),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| app::warn(&format!("bot-invite-check: dialog: {}", err.name())))
   .ok()?;
   SHOWN.set(Some(Shown {
      _mounted:  mounted,
      _nodes:    vec![root, footer],
      client_id: invite.client_id,
   }));
   Some(())
}

fn shortened_link(link: &str) -> String {
   if link.chars().count() <= 80 {
      return link.to_owned();
   }
   format!("{}…", link.chars().take(80).collect::<String>())
}

async fn check(link: &str) {
   let Some(invite) = parse_invite(link) else {
      screen::toast("That link has no app ID, so it can't be checked");
      return;
   };
   screen::toast("Checking the bot invite");
   let app = app_info(invite.client_id).await;
   SHOWN.set(None);
   if show(&invite, app.as_ref()).is_none() {
      screen::toast("The check could not be shown");
   }
}

fn rank(color: u32) -> u8 {
   match color {
      RED => 2,
      ORANGE => 1,
      _ => 0,
   }
}

fn invite_line(invite: &Invite, app: Option<&App>) -> (String, u32) {
   let name = app
      .and_then(|app| app.name.clone())
      .unwrap_or_else(|| "an unknown app".to_owned());
   let (dangerous, _) = granted(invite.permissions);
   let (summary, mut color) = verdict(&dangerous);
   let mut parts = vec![format!("Bot invite for {name}"), summary];
   let age = app::clock().saturating_sub(clock::snowflake_ms(invite.client_id));
   if age / DAY_MS < 30 {
      parts.push(format!("only {} old", clock::span(age)));
      if rank(color) < rank(ORANGE) {
         color = ORANGE;
      }
   }
   let risky = scope_notes(invite)
      .iter()
      .filter(|(_, risky)| *risky)
      .count();
   if risky > 0 {
      parts.push(if risky == 1 {
         "1 risky account right".to_owned()
      } else {
         format!("{risky} risky account rights")
      });
      if rank(color) < rank(ORANGE) {
         color = ORANGE;
      }
   }
   if app.is_some_and(|app| app.verified) {
      parts.push("verified".to_owned());
   }
   (parts.join(" \u{b7} "), color)
}

async fn note_for(message: &Message) -> Option<(String, u32)> {
   let invites = authorize_links(&message.content().unwrap_or_default())
      .iter()
      .filter_map(|link| parse_invite(link))
      .take(MOST_INLINE)
      .collect::<Vec<_>>();
   if invites.is_empty() {
      return None;
   }
   let mut lines = Vec::new();
   let mut color = GREEN;
   for invite in &invites {
      let known = NOTES.with_borrow(|notes| notes.apps.get(&invite.client_id).cloned());
      let app = match known {
         Some(app) => app,
         None => {
            let app = app_info(invite.client_id).await;
            if app.is_some() {
               NOTES.with_borrow_mut(|notes| notes.apps.insert(invite.client_id, app.clone()));
            }
            app
         },
      };
      let (line, tone) = invite_line(invite, app.as_ref());
      if rank(tone) > rank(color) {
         color = tone;
      }
      lines.push(line);
   }
   Some((lines.join("\n"), color))
}

async fn look_up(id: u64) {
   let note = match past::message(id).await {
      Some(message) => note_for(&message).await,
      None => None,
   };
   let shown = note.is_some();
   NOTES.with_borrow_mut(|notes| notes.remember(id, note));
   if shown {
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.refresh(Some(id));
         }
      });
   }
}

struct BotInviteCheck;

#[velacord_sdk::plugin(
   description: "Checks bot invite links in the chat before you use them and shows right under the link which app it is, how old it is and whether it asks for dangerous rights",
   version: "1.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for BotInviteCheck {
   async fn start() -> Result<(), String> {
      match menus::add(ROW, Menu::Message, &Row {
         face:       Choice {
            label:  "Check bot invite".to_owned(),
            icon:   Some(Icon::Named("MagnifyingGlass".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      }) {
         Ok(action) => ACTION.set(Some(action)),
         Err(err) => {
            app::note(&format!(
               "bot-invite-check: no message action: {}",
               err.name()
            ))
         },
      }
      match commands::add(
         COMMAND,
         "botinvite",
         "Check a bot invite link without opening it",
         None,
         &Form::Fields(vec![Field {
            name: "link".to_owned(),
            about: "The bot invite link to check".to_owned(),
            takes: Takes::Text,
            needed: true,
            ..Field::default()
         }]),
      ) {
         Ok(command) => SLASH.set(Some(command)),
         Err(err) => app::note(&format!("bot-invite-check: no command: {err:?}")),
      }
      match marks::add(NOTE, Place::MessageContent, 0) {
         Ok(decorator) => DECORATOR.set(Some(decorator)),
         Err(err) => app::note(&format!("bot-invite-check: no chat line: {}", err.name())),
      }
      if ACTION.with_borrow(Option::is_none)
         && SLASH.with_borrow(Option::is_none)
         && DECORATOR.with_borrow(Option::is_none)
      {
         return Err("This Discord version has no place to show the check".to_owned());
      }
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let (text, color) = NOTES.with_borrow_mut(|notes| {
         match notes.found.get(&id) {
            Some(note) => note.clone(),
            None => {
               notes.remember(id, None);
               app::later(NOTE, id);
               None
            },
         }
      })?;
      Some(Drawing {
         pieces: vec![Piece {
            text,
            color: Some(OPAQUE | color),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(_tag: u32, id: u64) {
      look_up(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      !authorize_links(&message.content().unwrap_or_default()).is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let links = authorize_links(&message.content().unwrap_or_default());
      let link = if links.len() > 1 {
         let rows = links
            .iter()
            .map(|link| {
               Choice {
                  label:  shortened_link(link),
                  icon:   None,
                  danger: false,
               }
            })
            .collect();
         let Some(picked) = screen::ask(Some("Check which invite?".to_owned()), None, rows).await
         else {
            return;
         };
         usize::try_from(picked)
            .ok()
            .and_then(|index| links.get(index).cloned())
      } else {
         links.into_iter().next()
      };
      match link {
         Some(link) => check(&link).await,
         None => screen::toast("This message has no bot invite link"),
      }
   }

   async fn run(
      _tag: u32,
      Call {
         given: arguments, ..
      }: Call,
   ) -> commands::Answer {
      let typed = arguments.iter().find_map(|argument| {
         match &argument.1 {
            commands::Given::Text(text) => Some(text.clone()),
            _ => None,
         }
      });
      let Some(typed) = typed.filter(|text| !text.trim().is_empty()) else {
         screen::toast("Paste a bot invite link after /botinvite");
         return commands::Answer::Nothing;
      };
      match authorize_links(&typed).into_iter().next() {
         Some(link) => check(&link).await,
         None => screen::toast("That is not a Discord bot invite link"),
      }
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (CLOSE, Touch::Pressed) | (_, Touch::Closed) => SHOWN.set(None),
         (COPY_ID, Touch::Pressed) => {
            match SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.client_id)) {
               Some(id) => {
                  screen::copy(&id.to_string());
                  screen::toast("App ID copied");
               },
               None => screen::toast("The check is no longer open"),
            }
         },
         _ => {},
      }
   }
}
