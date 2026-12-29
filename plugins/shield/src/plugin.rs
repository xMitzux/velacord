use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   FromJson as _,
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
   Verdict,
   app,
   events::{
      self,
      Heard,
      Listener,
      Only,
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
   options::{
      self,
      Control,
      OptionRow,
      Switch,
   },
   past::{
      self,
      Table,
   },
   rest,
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   store,
   typing::{
      self,
      Moment,
   },
   view::{
      self,
      Align,
      Badge,
      Button,
      ButtonLook,
      Card,
      Gap,
      Lettering,
      Node,
      Stack,
      Stat,
      Touch,
      Words,
   },
   web,
};

use crate::detect::{
   archive::{
      TAIL_BYTES,
      find_directory,
      list_zip,
      listing,
      read_directory,
      read_entry,
   },
   documents::{
      Hit,
      Judgement,
      Part,
      check_excel_query,
      check_extension_manifest,
      check_html,
      check_office_old,
      check_office_zip,
      check_one_note,
      check_pdf,
      check_rtf,
      check_windows_link,
      decode_text,
      extract_strings,
      judge,
   },
   extra::{
      BotAuthor,
      FriendRequest,
      Server,
      SpamTracker,
      authorization_risk,
      copied_server,
      fake_bot,
      fake_webhook,
      friend_request_risk,
      spam_finding,
   },
   files::{
      FileLevel,
      MS_LINK,
      NoteLevel,
      assess,
      disguised_as,
      is_quiet_when_clean,
      latin1,
      looks_harmless,
   },
   fold::fold_name,
   invites::{
      InviteInput,
      InviteLevel,
      assess_invite,
      invite_codes,
   },
   links::{
      DEFAULT_GRABBERS,
      DEFAULT_TRUSTED,
      LinkContext,
      LinkLevel,
      LinkVerdict,
      check_link,
      host_listed,
      links_in,
      split_list,
   },
   rules::{
      Analysis,
      Author,
      Embed,
      Finding,
      Level,
      PASSWORD_HINT,
      ScanInput,
      Severity,
      analyze,
      extension_of,
      file_risk,
   },
   scam_list::{
      CHECK_EVERY_MS,
      IDENTITY,
      LIST_URL,
      MAX_AGE_MS,
      MIN_PLAUSIBLE,
      ScamList,
   },
   token::contains_own_token,
};

const CLYDE: u64 = 1_081_004_946_872_352_958;
const RED: u32 = 0xED4245;
const AMBER: u32 = 0xF0B232;
const GREEN: u32 = 0x23A55A;
const OPAQUE: u32 = 0xFF00_0000;
const BLUE: u32 = 0x5B8DEF;

const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const VERIFIED_BOT_FLAG: u64 = 1 << 16;
const CROSSPOST_FLAG: u64 = 1 << 1;
const EPHEMERAL_FLAG: u64 = 1 << 6;
const MAX_REPORTS: usize = 3000;
const MAX_RECENT: usize = 30;
const CACHE_TTL_MS: u64 = 10 * 60 * 1000;
const MAX_DOCUMENT: u64 = 16 * 1024 * 1024;
const MAX_DIRECTORY: u64 = 16 * 1024 * 1024;
const MAX_PART: usize = 16 * 1024 * 1024;
const MAX_TEXT: usize = 24 * 1024 * 1024;
const PARALLEL_DOWNLOADS: u32 = 2;
const PENDING_REQUEST: u64 = 3;
const SAFETY_TIP: &str = "Never send codes, change your email, scan QR codes or run programs because someone asks. If a friend sent this, check with them outside Discord: their account may be hacked.";
const LIST_KEY: &str = "scamList";

const SCAN_SERVERS: &str = "scanServers";
const NOTIFY_DMS: &str = "notifyDms";
const NOTIFY_SERVERS: &str = "notifyServers";
const TOKEN_GUARD: &str = "tokenGuard";
const NEW_ACCOUNT_DAYS: &str = "newAccountDays";
const INVITE_SHOW_ALL: &str = "inviteShowAll";
const CHECK_FILES: &str = "checkFiles";
const SCAM_LIST: &str = "scamList";
const WARN_GRABBERS: &str = "warnGrabbers";
const WARN_LOOKALIKES: &str = "warnLookalikes";
const GRABBER_LIST: &str = "grabberList";
const TRUSTED_SITES: &str = "trustedSites";
const UPDATE_LIST: &str = "updateList";
const OPEN_CENTER: &str = "openCenter";

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   MessageCreate,
   MessageUpdate,
   RelationshipAdd,
   RelationshipChange,
   Scam,
   Invites,
   Files,
   Lookup,
   Why,
   Dialog,
   NotScam,
   Close,
   UpdateList,
   ClearLog,
   Send,
   ListLoop,
}

#[derive(velacord_sdk::FromJson)]
struct RawUser {
   id:           Option<u64>,
   username:     Option<String>,
   global_name:  Option<String>,
   bot:          Option<bool>,
   system:       Option<bool>,
   public_flags: Option<u64>,
}

#[derive(velacord_sdk::FromJson)]
struct RawEmbed {
   title:       Option<String>,
   description: Option<String>,
   url:         Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct RawAttachment {
   filename:     Option<String>,
   url:          Option<String>,
   size:         Option<u64>,
   width:        Option<u64>,
   height:       Option<u64>,
   content_type: Option<String>,
}

#[derive(velacord_sdk::FromJson)]
struct RawMessage {
   id:          Option<u64>,
   channel_id:  Option<u64>,
   guild_id:    Option<u64>,
   author:      Option<RawUser>,
   content:     Option<String>,
   webhook_id:  Option<u64>,
   flags:       Option<u64>,
   #[json(usual)]
   embeds:      Vec<RawEmbed>,
   #[json(usual)]
   attachments: Vec<RawAttachment>,
   #[json(usual)]
   components:  Vec<Tree>,
}

#[derive(velacord_sdk::FromJson)]
struct RawRelationship {
   id:   Option<u64>,
   #[json(name = "type")]
   kind: Option<u64>,
   user: Option<RawUser>,
}

#[derive(velacord_sdk::FromJson)]
struct RawInviteGuild {
   id:       Option<u64>,
   name:     Option<String>,
   #[json(usual)]
   features: Vec<String>,
}

#[derive(velacord_sdk::FromJson)]
struct RawInvite {
   guild: Option<RawInviteGuild>,
}

#[derive(Clone)]
struct Attachment {
   filename:     String,
   url:          String,
   size:         u64,
   width:        u64,
   height:       u64,
   content_type: String,
}

#[derive(Clone)]
struct Seen {
   id:           u64,
   guild:        Option<u64>,
   channel:      u64,
   author_id:    u64,
   username:     String,
   display_name: String,
   bot:          bool,
   system:       bool,
   verified_bot: bool,
   webhook:      bool,
   crosspost:    bool,
   ephemeral:    bool,
   content:      String,
   embeds:       Vec<Embed>,
   attachments:  Vec<Attachment>,
   hidden_links: Vec<String>,
}

impl Seen {
   fn shown_name(&self) -> String {
      if !self.display_name.is_empty() {
         self.display_name.clone()
      } else if !self.username.is_empty() {
         self.username.clone()
      } else {
         "Someone".to_owned()
      }
   }

   fn sent_at(&self) -> i64 {
      i64::try_from((self.id >> 22) + DISCORD_EPOCH_MS).unwrap_or(0)
   }
}

fn collect_links(components: &[Tree], out: &mut Vec<String>) {
   for component in components {
      out.extend(component.text("url"));
      collect_links(&component.list("components"), out);
   }
}

fn seen_from(message: &Message) -> Option<Seen> {
   let raw = RawMessage::from_tree(message)?;
   let author = raw.author?;
   let mut hidden_links = Vec::new();
   collect_links(&raw.components, &mut hidden_links);
   hidden_links.extend(raw.embeds.iter().filter_map(|embed| embed.url.clone()));
   Some(Seen {
      id: raw.id.or_else(|| message.id("id"))?,
      guild: raw.guild_id.or_else(|| message.guild()),
      channel: raw.channel_id.or_else(|| message.channel()).unwrap_or(0),
      author_id: author.id.unwrap_or(0),
      username: author.username.unwrap_or_default(),
      display_name: author.global_name.unwrap_or_default(),
      bot: author.bot.unwrap_or(false),
      system: author.system.unwrap_or(false),
      verified_bot: author.system.unwrap_or(false)
         || author.id == Some(CLYDE)
         || author.bot.unwrap_or(false)
            && author.public_flags.unwrap_or(0) & VERIFIED_BOT_FLAG != 0,
      webhook: raw.webhook_id.is_some(),
      crosspost: raw.flags.unwrap_or(0) & CROSSPOST_FLAG != 0,
      ephemeral: raw.flags.unwrap_or(0) & EPHEMERAL_FLAG != 0,
      content: raw.content.unwrap_or_default(),
      embeds: raw
         .embeds
         .into_iter()
         .map(|embed| {
            Embed {
               title:       embed.title.unwrap_or_default(),
               description: embed.description.unwrap_or_default(),
               url:         embed.url.unwrap_or_default(),
            }
         })
         .collect(),
      attachments: raw
         .attachments
         .into_iter()
         .filter_map(|attachment| {
            Some(Attachment {
               filename:     attachment.filename?,
               url:          attachment.url?,
               size:         attachment.size.unwrap_or(0),
               width:        attachment.width.unwrap_or(0),
               height:       attachment.height.unwrap_or(0),
               content_type: attachment.content_type.unwrap_or_default(),
            })
         })
         .collect(),
      hidden_links,
   })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tone {
   Info,
   Ok,
   Warn,
   Danger,
}

impl Tone {
   const fn color(self) -> Option<u32> {
      match self {
         Self::Danger => Some(RED),
         Self::Warn => Some(AMBER),
         Self::Ok => Some(GREEN),
         Self::Info => None,
      }
   }

   const fn icon(self) -> &'static str {
      match self {
         Self::Danger => "⛔",
         Self::Warn => "⚠️",
         Self::Ok => "🛡️",
         Self::Info => "•",
      }
   }
}

#[derive(Clone)]
struct Note {
   tone: Tone,
   text: String,
}

#[derive(Clone, Default)]
struct Report {
   author:  String,
   is_dm:   bool,
   scam:    Option<Analysis>,
   invites: Vec<Note>,
   files:   Vec<Note>,
}

fn worst(notes: &[Note]) -> Option<Tone> {
   notes.iter().map(|note| note.tone).max()
}

impl Report {
   fn flagged(&self) -> bool {
      self.scam.is_some()
         || worst(&self.invites).is_some_and(|tone| tone >= Tone::Warn)
         || worst(&self.files).is_some_and(|tone| tone >= Tone::Warn)
   }

   fn headline(&self) -> Option<String> {
      if let Some(scam) = &self.scam {
         return scam.findings.first().map(|finding| finding.text.clone());
      }
      self
         .files
         .iter()
         .chain(&self.invites)
         .filter(|note| note.tone >= Tone::Warn)
         .max_by_key(|note| note.tone)
         .map(|note| note.text.clone())
   }
}

#[derive(Default)]
struct Friends {
   loaded_at: u64,
   ids:       HashSet<u64>,
   names:     HashMap<String, String>,
}

#[derive(Default)]
struct State {
   reports:    HashMap<u64, Report>,
   order:      VecDeque<u64>,
   asked:      HashSet<u64>,
   dismissed:  HashSet<u64>,
   notified:   HashSet<u64>,
   spam:       SpamTracker,
   friends:    Friends,
   places:     HashMap<u64, (Option<u64>, bool)>,
   servers:    Vec<Server>,
   servers_at: u64,
   invites:    HashMap<String, Option<InviteInfo>>,
   scam_list:  ScamList,
   checked:    u64,
   warned:     u64,
   recent:     VecDeque<(u64, String)>,
}

impl State {
   fn forget_reports(&mut self) {
      self.reports.clear();
      self.order.clear();
      self.asked.clear();
   }
}

#[derive(Clone)]
struct InviteInfo {
   guild_id:   u64,
   guild_name: String,
   verified:   bool,
}

struct Held {
   _subscriptions: Vec<Listener>,
   _action:        Option<Entry>,
   _send:          typing::Watch,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
   static DECORATORS: RefCell<Vec<Marker>> = const { RefCell::new(Vec::new()) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static DIALOG: RefCell<Option<(Shown, Option<u64>)>> = const { RefCell::new(None) };
   static DOWNLOADS: Cell<u32> = const { Cell::new(0) };
   static REFRESHING: Cell<bool> = const { Cell::new(false) };
}

struct Options {
   scan_servers:     bool,
   notify_dms:       bool,
   notify_servers:   bool,
   token_guard:      bool,
   new_account_days: i64,
   invite_show_all:  bool,
   check_files:      bool,
   scam_list:        bool,
   warn_grabbers:    bool,
   warn_lookalikes:  bool,
   grabbers:         Vec<String>,
   trusted:          Vec<String>,
}

fn switch(key: &str, default: bool) -> bool {
   match options::read(key) {
      options::Value::Switch(on) => on,
      _ => default,
   }
}

fn text_setting(key: &str, default: &str) -> String {
   match options::read(key) {
      options::Value::Text(text) => text,
      _ => default.to_owned(),
   }
}

fn number_setting(key: &str, default: f64) -> f64 {
   match options::read(key) {
      options::Value::Number(number) if number.is_finite() => number,
      _ => default,
   }
}

impl Options {
   fn load() -> Self {
      Self {
         scan_servers:     switch(SCAN_SERVERS, true),
         notify_dms:       switch(NOTIFY_DMS, true),
         notify_servers:   switch(NOTIFY_SERVERS, false),
         token_guard:      switch(TOKEN_GUARD, true),
         new_account_days: number_setting(NEW_ACCOUNT_DAYS, 30.0)
            .clamp(0.0, 3650.0)
            .round() as i64,
         invite_show_all:  switch(INVITE_SHOW_ALL, true),
         check_files:      switch(CHECK_FILES, true),
         scam_list:        switch(SCAM_LIST, true),
         warn_grabbers:    switch(WARN_GRABBERS, true),
         warn_lookalikes:  switch(WARN_LOOKALIKES, true),
         grabbers:         split_list(&text_setting(GRABBER_LIST, DEFAULT_GRABBERS)),
         trusted:          split_list(&text_setting(TRUSTED_SITES, DEFAULT_TRUSTED)),
      }
   }
}

fn spec(key: &str, title: &str, description: Option<&str>, kind: Control) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   description.map(str::to_owned),
      control: kind,
   }
}

fn on(default: bool) -> Control {
   Control::Switch(Switch {
      on:    default,
      holds: None,
   })
}

fn define_settings() {
   options::show(&[
      spec(
         SCAN_SERVERS,
         "Protect in servers too",
         Some("Protect in servers too, not only in DMs and group DMs (messages and files)."),
         on(true),
      ),
      spec(
         NOTIFY_DMS,
         "Notify me about dangerous DMs",
         Some(
            "Notify me when someone sends me a dangerous file or a likely scam in DMs, even before I open the chat.",
         ),
         on(true),
      ),
      spec(
         NOTIFY_SERVERS,
         "Notify me about dangerous server messages",
         Some("Also notify me when a message in a server looks like a scam."),
         on(false),
      ),
      spec(
         TOKEN_GUARD,
         "Stop me from sending my login token",
         Some(
            "Hold back a message that contains your own Discord login token, so nobody can trick you into sharing it.",
         ),
         on(true),
      ),
      spec(
         NEW_ACCOUNT_DAYS,
         "New account age in days",
         Some(
            "Accounts younger than this many days count as new, which makes other warning signs stronger.",
         ),
         Control::Number(30.0),
      ),
      spec(
         INVITE_SHOW_ALL,
         "Show the age of every invited server",
         Some("Show how old every invited server is, not only when something looks wrong."),
         on(true),
      ),
      spec(
         CHECK_FILES,
         "Look inside files",
         Some(
            "Read documents and ZIP files from chats to find hidden programs, macros and fake file types. Nothing is run or uploaded.",
         ),
         on(true),
      ),
      spec(
         SCAM_LIST,
         "Use the scam site list",
         Some(
            "Warn about links to known scam and phishing sites. The list comes from phish.sinking.yachts, is refreshed every 12 hours and checked on your PC, so nobody learns which links you open.",
         ),
         on(true),
      ),
      spec(
         WARN_GRABBERS,
         "Warn about IP-logger links",
         Some("Warn about links to known IP-logger / grabber services."),
         on(true),
      ),
      spec(
         WARN_LOOKALIKES,
         "Warn about lookalike links",
         Some(
            "Warn about links that imitate Discord, Steam, Epic Games or Roblox (lookalike letters, typos, fake Nitro/gift domains), or whose text shows a different site than they open.",
         ),
         on(true),
      ),
      spec(
         GRABBER_LIST,
         "IP-logger sites",
         Some(
            "Known IP-logger hosts. Comma-separated; an entry without a dot matches one whole part of the domain (grabify catches grabify.link, not notgrabify.org).",
         ),
         Control::Line(DEFAULT_GRABBERS.to_owned()),
      ),
      spec(
         TRUSTED_SITES,
         "Trusted sites",
         Some(
            "Trusted hosts that are never flagged as lookalikes. Comma-separated (subdomains match automatically).",
         ),
         Control::Line(DEFAULT_TRUSTED.to_owned()),
      ),
      spec(
         OPEN_CENTER,
         "Open the protection center",
         Some("See what is active, what was checked and what was found."),
         Control::Button(None),
      ),
      spec(
         UPDATE_LIST,
         "Update the scam list now",
         None,
         Control::Button(None),
      ),
   ]);
}

fn log(text: &str) {
   app::warn(&format!("shield: {text}"));
}

fn me() -> u64 {
   app::me().unwrap_or(0)
}

fn now_ms() -> i64 {
   i64::try_from(app::clock()).unwrap_or(i64::MAX)
}

fn created_at(id: u64) -> i64 {
   i64::try_from((id >> 22) + DISCORD_EPOCH_MS).unwrap_or(0)
}

fn json_path(path: &str) -> String {
   format!("json_extract(CAST(v AS TEXT), '$.{path}')")
}

fn plain_id(key: &str) -> Option<u64> {
   key.rsplit(':').next()?.trim().parse::<u64>().ok()
}

fn cell_text(rows: &Table, column: &str, row: usize) -> Option<String> {
   let index = rows.columns.iter().position(|name| name == column)?;
   match rows.rows.get(row)?.get(index)? {
      past::Cell::Text(text) => Some(text.clone()),
      past::Cell::Whole(value) => Some(value.to_string()),
      past::Cell::Number(value) => Some(format!("{value}")),
      past::Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      past::Cell::Nothing => None,
   }
}

async fn load_friends() -> Option<Friends> {
   let relationships = past::ask(
      format!(
         "SELECT {} AS id FROM relationships WHERE {} = 1",
         json_path("user_id"),
         json_path("type")
      ),
      Vec::new(),
   )
   .await
   .ok()?;
   let ids = (0..relationships.rows.len())
      .filter_map(|row| cell_text(&relationships, "id", row).and_then(|id| plain_id(&id)))
      .collect::<HashSet<_>>();
   let mut names = HashMap::new();
   if !ids.is_empty() {
      let users = past::ask(
         format!(
            "SELECT k, {} AS username, {} AS global_name FROM users",
            json_path("username"),
            json_path("global_name")
         ),
         Vec::new(),
      )
      .await
      .ok()?;
      for row in 0..users.rows.len() {
         let Some(id) = cell_text(&users, "k", row).and_then(|key| plain_id(&key)) else {
            continue;
         };
         if !ids.contains(&id) {
            continue;
         }
         let username = cell_text(&users, "username", row).unwrap_or_default();
         let global = cell_text(&users, "global_name", row).unwrap_or_default();
         let shown = if global.is_empty() {
            username.clone()
         } else {
            global.clone()
         };
         for name in [global, username] {
            let folded = fold_name(&name);
            if folded.chars().count() >= 3 {
               names.insert(folded, shown.clone());
            }
         }
      }
   }
   Some(Friends {
      loaded_at: app::clock(),
      ids,
      names,
   })
}

async fn load_servers() -> Option<Vec<Server>> {
   let rows = past::ask(
      format!(
         "SELECT k, COALESCE({}, {}) AS name FROM guilds",
         json_path("properties.name"),
         json_path("name")
      ),
      Vec::new(),
   )
   .await
   .ok()?;
   Some(
      (0..rows.rows.len())
         .filter_map(|row| {
            Some(Server {
               id:   cell_text(&rows, "k", row).and_then(|key| plain_id(&key))?,
               name: cell_text(&rows, "name", row)?,
            })
         })
         .collect(),
   )
}

async fn refresh_caches() {
   let at = app::clock();
   let stale_friends =
      STATE.with_borrow(|state| at.saturating_sub(state.friends.loaded_at) > CACHE_TTL_MS);
   if stale_friends && let Some(friends) = load_friends().await {
      STATE.with_borrow_mut(|state| state.friends = friends);
   }
   let stale_servers =
      STATE.with_borrow(|state| at.saturating_sub(state.servers_at) > CACHE_TTL_MS);
   if stale_servers && let Some(servers) = load_servers().await {
      STATE.with_borrow_mut(|state| {
         state.servers = servers;
         state.servers_at = at;
      });
   }
}

async fn place_of(channel: u64) -> Option<(Option<u64>, bool)> {
   if let Some(known) = STATE.with_borrow(|state| state.places.get(&channel).copied()) {
      return Some(known);
   }
   let rows = past::ask(
      format!(
         "SELECT k, {} AS kind FROM channels WHERE k LIKE ? LIMIT 1",
         json_path("type")
      ),
      vec![format!("%:{channel:020}")],
   )
   .await
   .ok()?;
   let key = cell_text(&rows, "k", 0)?;
   let guild = key
      .split(':')
      .next()
      .and_then(|part| part.parse::<u64>().ok())
      .filter(|guild| *guild != 0);
   let group = cell_text(&rows, "kind", 0).is_some_and(|kind| kind == GROUP_DM);
   STATE.with_borrow_mut(|state| state.places.insert(channel, (guild, group)));
   Some((guild, group))
}

async fn mutual_servers(user: u64) -> usize {
   let Ok(rows) = past::ask(
      "SELECT COUNT(*) AS n FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{user:020}")],
   )
   .await
   else {
      return 0;
   };
   cell_text(&rows, "n", 0)
      .and_then(|count| count.parse::<usize>().ok())
      .unwrap_or(0)
}

fn link_verdict(
   state: &State,
   options: &Options,
   url: &str,
   anchor: Option<&str>,
) -> Option<LinkVerdict> {
   let trusted = |host: &str| host_listed(host, &options.trusted);
   let scam = |host: &str| options.scam_list && state.scam_list.is_scam_host(host);
   let grabbers = if options.warn_grabbers {
      options.grabbers.clone()
   } else {
      Vec::new()
   };
   check_link(url, &LinkContext {
      is_trusted:       &trusted,
      is_scam_host:     &scam,
      grabbers:         &grabbers,
      check_lookalikes: options.warn_lookalikes,
      anchor_text:      anchor,
   })
}

fn link_finding(verdict: &LinkVerdict, hidden: bool) -> Finding {
   let severity = if verdict.level == LinkLevel::Block {
      Severity::High
   } else {
      Severity::Medium
   };
   let text = match (hidden, verdict.level) {
      (true, _) => {
         format!(
            "A button or preview links to {}: {}.",
            verdict.host, verdict.reason
         )
      },
      (false, LinkLevel::Block) => {
         format!("Dangerous link to {}: {}.", verdict.host, verdict.reason)
      },
      (false, LinkLevel::Warn) => {
         format!(
            "Possible phishing link to {}: {}.",
            verdict.host, verdict.reason
         )
      },
   };
   let prefix = if hidden { "button" } else { "link" };
   Finding::new(&format!("{prefix}-{}", verdict.host), severity, text)
}

const FIRST_REAL_ID: u64 = 1 << 32;
const GROUP_DM: &str = "3";

fn from_discord_itself(seen: &Seen) -> bool {
   seen.author_id < FIRST_REAL_ID || seen.ephemeral
}

fn scam_analysis(
   seen: &Seen,
   options: &Options,
   state: &State,
   is_group: bool,
) -> Option<Analysis> {
   let is_dm = seen.guild.is_none();
   let input = ScanInput {
      content: seen.content.clone(),
      attachments: Vec::new(),
      embeds: seen.embeds.clone(),
      author: Author {
         username:     seen.username.clone(),
         display_name: seen.display_name.clone(),
         verified_bot: seen.verified_bot,
         created_at:   created_at(seen.author_id),
      },
      is_dm,
      is_group,
      author_is_friend: state.friends.ids.contains(&seen.author_id),
      friend_names: &state.friends.names,
      now: now_ms(),
      new_account_days: options.new_account_days,
   };
   let base = analyze(&input);
   let mut extra = Vec::new();

   if let Some(finding) = (!from_discord_itself(seen))
      .then(|| {
         fake_bot(&BotAuthor {
            username:     &seen.username,
            display_name: &seen.display_name,
            bot:          seen.bot,
            verified_bot: seen.verified_bot,
         })
      })
      .flatten()
   {
      extra.push(finding);
   }
   let hook_name = if seen.display_name.is_empty() {
      &seen.username
   } else {
      &seen.display_name
   };
   if let Some(finding) = fake_webhook(seen.webhook, hook_name, seen.crosspost) {
      extra.push(finding);
   }

   let content_links = links_in(&seen.content);
   if !seen.verified_bot {
      for url in content_links
         .iter()
         .map(|link| link.url.as_str())
         .chain(seen.hidden_links.iter().map(String::as_str))
      {
         if let Some(finding) = authorization_risk(url) {
            extra.push(finding);
         }
      }
   }
   for link in &content_links {
      if let Some(verdict) = link_verdict(state, options, &link.url, link.anchor.as_deref()) {
         extra.push(link_finding(&verdict, false));
      }
   }
   for url in &seen.hidden_links {
      if let Some(verdict) = link_verdict(state, options, url, None) {
         extra.push(link_finding(&verdict, true));
      }
   }
   if let Some(finding) = spam_finding(state.spam.channels_for(
      &seen.author_id.to_string(),
      &seen.content,
      now_ms(),
   )) {
      extra.push(finding);
   }

   if extra.is_empty() {
      return base;
   }
   let had_base = base.is_some();
   let mut findings: Vec<Finding> = Vec::new();
   for finding in extra
      .into_iter()
      .chain(base.map(|base| base.findings).unwrap_or_default())
   {
      if !findings.iter().any(|known| known.id == finding.id) {
         findings.push(finding);
      }
   }
   let high = findings
      .iter()
      .any(|finding| finding.severity == Severity::High);
   if !high
      && !had_base
      && !findings
         .iter()
         .any(|finding| finding.severity == Severity::Medium)
   {
      return None;
   }
   Some(Analysis {
      level: if high { Level::High } else { Level::Medium },
      findings,
   })
}

fn lower_first(text: &str) -> String {
   let mut chars = text.chars();
   chars.next().map_or_else(String::new, |first| {
      first.to_lowercase().chain(chars).collect()
   })
}

fn name_notes(seen: &Seen) -> Vec<Note> {
   let mut notes = Vec::new();
   let mut has_archive = false;
   for attachment in &seen.attachments {
      let Some(risk) = file_risk(&attachment.filename) else {
         continue;
      };
      if risk.id == "file-archive" {
         has_archive = true;
         if extension_of(&attachment.filename) == "zip" {
            continue;
         }
      }
      let tone = if risk.severity == Severity::High {
         Tone::Danger
      } else {
         Tone::Info
      };
      let text = if risk.severity == Severity::High {
         format!("{} {}", tone.icon(), risk.text)
      } else {
         format!(
            "{} {}: {}",
            tone.icon(),
            attachment.filename,
            lower_first(&risk.text)
         )
      };
      notes.push(Note { tone, text });
   }
   if has_archive && PASSWORD_HINT.test(&seen.content) {
      notes.push(Note {
         tone: Tone::Danger,
         text: "⛔ Sends a password-protected archive. The password is there so virus scanners can't look inside.".to_owned(),
      });
   }
   notes
}

async fn download(url: &str, range: Option<(u64, u64)>) -> Option<Vec<u8>> {
   while DOWNLOADS.get() >= PARALLEL_DOWNLOADS {
      app::sleep(150).await;
   }
   DOWNLOADS.set(DOWNLOADS.get() + 1);
   let headers = range
      .map(|(from, to)| vec![("Range".to_owned(), format!("bytes={from}-{to}"))])
      .unwrap_or_default();
   let response = web::fetch(web::Request {
      method: web::Method::Get,
      url: url.to_owned(),
      headers,
      body: None,
   })
   .await;
   DOWNLOADS.set(DOWNLOADS.get().saturating_sub(1));
   match response {
      Ok(response) if response.status == 200 || response.status == 206 => Some(response.body),
      Ok(response) => {
         log(&format!("download answered {}", response.status));
         None
      },
      Err(err) => {
         log(&format!("download failed: {err:?}"));
         None
      },
   }
}

async fn zip_notes(attachment: &Attachment) -> Option<Vec<Note>> {
   let size = attachment.size;
   if size < 22 {
      return None;
   }
   let tail_start = size.saturating_sub(TAIL_BYTES);
   let tail = download(&attachment.url, Some((tail_start, size - 1))).await?;
   let (entries, incomplete) = if tail.len() as u64 == size && tail_start > 0 {
      list_zip(&tail)?
   } else {
      let directory = find_directory(&tail, tail_start)?;
      if directory.offset >= tail_start {
         let from = usize::try_from(directory.offset - tail_start).ok()?;
         read_directory(tail.get(from..)?, directory.entries)
      } else {
         if directory.size > MAX_DIRECTORY || directory.size == 0 {
            return None;
         }
         let bytes = download(
            &attachment.url,
            Some((directory.offset, directory.offset + directory.size - 1)),
         )
         .await?;
         read_directory(&bytes, directory.entries)
      }
   };
   let assessment = assess(&listing(&entries, incomplete));
   let tone = match assessment.level {
      FileLevel::Danger => Tone::Danger,
      FileLevel::Warn => Tone::Warn,
      FileLevel::Unknown => Tone::Info,
      FileLevel::Ok => Tone::Ok,
   };
   let mut notes = vec![Note {
      tone,
      text: format!("{} {}", tone.icon(), attachment.filename),
   }];
   for finding in assessment.findings {
      let tone = match finding.level {
         NoteLevel::Danger => Tone::Danger,
         NoteLevel::Warn => Tone::Warn,
         NoteLevel::Info => Tone::Info,
      };
      notes.push(Note {
         tone,
         text: format!("   {}", finding.text),
      });
   }
   Some(notes)
}

fn office_hits(bytes: &[u8]) -> Vec<Hit> {
   let Some((entries, _)) = list_zip(bytes) else {
      return Vec::new();
   };
   let office = entries
      .iter()
      .any(|entry| entry.entry.name == "[Content_Types].xml");
   let mut parts = Vec::new();
   let mut manifest = None;
   for entry in &entries {
      let name = entry.entry.name.to_lowercase();
      if name.ends_with("manifest.json") && manifest.is_none() {
         manifest = read_entry(bytes, entry, MAX_PART)
            .map(|data| String::from_utf8_lossy(&data).into_owned());
         continue;
      }
      if !(name.ends_with("vbaproject.bin") || name.ends_with(".rels")) {
         continue;
      }
      if let Some(data) = read_entry(bytes, entry, MAX_PART) {
         parts.push((entry.entry.name.clone(), extract_strings(&data, MAX_TEXT)));
      }
   }
   if office {
      let views = parts
         .iter()
         .map(|(name, text)| Part { name, text })
         .collect::<Vec<_>>();
      return check_office_zip(&views);
   }
   manifest
      .map(|text| check_extension_manifest(&text))
      .unwrap_or_default()
}

fn document_hits(name: &str, bytes: &[u8]) -> Vec<Hit> {
   let ext = extension_of(name);
   if bytes.starts_with(b"PK") {
      return office_hits(bytes);
   }
   if bytes.starts_with(b"Cr24") {
      let start = bytes
         .windows(4)
         .position(|window| window == [0x50, 0x4b, 3, 4]);
      return start
         .map(|at| office_hits(&bytes[at..]))
         .unwrap_or_default();
   }
   if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
      return check_office_old(&extract_strings(bytes, MAX_TEXT));
   }
   if bytes.starts_with(b"%PDF") {
      return check_pdf(&latin1(&bytes[..bytes.len().min(MAX_TEXT)]));
   }
   if bytes.starts_with(b"{\\rt") {
      return check_rtf(&latin1(&bytes[..bytes.len().min(MAX_TEXT)]));
   }
   if ext == "one" {
      return check_one_note(&extract_strings(bytes, MAX_TEXT));
   }
   if ext == "html" || ext == "htm" || ext == "svg" {
      return check_html(&decode_text(bytes, MAX_TEXT), ext == "svg");
   }
   if MS_LINK.test(name) {
      return check_windows_link(&decode_text(bytes, MAX_TEXT));
   }
   if ext == "iqy" || ext == "slk" {
      return check_excel_query(&decode_text(bytes, MAX_TEXT), &ext);
   }
   if name.to_lowercase().ends_with("manifest.json") {
      return check_extension_manifest(&decode_text(bytes, MAX_TEXT));
   }
   Vec::new()
}

fn wants_document_check(name: &str) -> bool {
   is_quiet_when_clean(name) || MS_LINK.test(name) || name.to_lowercase().ends_with("manifest.json")
}

fn needs_spoof_check(attachment: &Attachment) -> bool {
   if !looks_harmless(&attachment.filename) {
      return false;
   }
   let ext = extension_of(&attachment.filename);
   let media = [
      "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "heic", "mp4", "mov", "webm", "mkv", "avi",
   ]
   .contains(&ext.as_str());
   let kind = attachment.content_type.to_lowercase();
   let suspicious_type = [
      "x-msdownload",
      "x-dosexec",
      "x-msdos-program",
      "zip",
      "rar",
      "7z",
      "x-sh",
      "javascript",
      "hta",
   ]
   .iter()
   .any(|word| kind.contains(word));
   suspicious_type || !media || !(attachment.width > 0 && attachment.height > 0)
}

fn spoof_note(attachment: &Attachment, head: &[u8]) -> Option<Note> {
   let real = disguised_as(&attachment.filename, head)?;
   let ext = extension_of(&attachment.filename);
   let what = if [
      "pdf", "txt", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt",
   ]
   .contains(&ext.as_str())
   {
      "document"
   } else {
      "picture or video"
   };
   Some(Note {
      tone: Tone::Danger,
      text: format!(
         "⛔ {}: Pretends to be a {what}, but is really {real}. Don't open it.",
         attachment.filename
      ),
   })
}

async fn content_notes(seen: &Seen) -> Vec<Note> {
   let mut notes = Vec::new();
   for attachment in &seen.attachments {
      let ext = extension_of(&attachment.filename);
      if ext == "zip" {
         match zip_notes(attachment).await {
            Some(found) => notes.extend(found),
            None => notes.push(Note {
               tone: Tone::Info,
               text: format!(
                  "• {}: contains an archive (.zip) that can hide programs. Couldn't look inside.",
                  attachment.filename
               ),
            }),
         }
         continue;
      }
      let document = wants_document_check(&attachment.filename) && attachment.size <= MAX_DOCUMENT;
      let spoofable = needs_spoof_check(attachment);
      if !document && !spoofable {
         continue;
      }
      let bytes = if document {
         download(&attachment.url, None).await
      } else {
         download(&attachment.url, Some((0, 15))).await
      };
      let Some(bytes) = bytes else {
         continue;
      };
      if spoofable && let Some(note) = spoof_note(attachment, &bytes[..bytes.len().min(16)]) {
         notes.push(note);
         continue;
      }
      if !document {
         continue;
      }
      let hits = document_hits(&attachment.filename, &bytes);
      let reasons = hits
         .iter()
         .map(|hit| hit.text.clone())
         .collect::<Vec<_>>()
         .join(", ");
      match judge(&hits) {
         Judgement::Danger => {
            notes.push(Note {
               tone: Tone::Danger,
               text: format!("⛔ {}: signs of malware: {reasons}.", attachment.filename),
            })
         },
         Judgement::Warn => {
            notes.push(Note {
               tone: Tone::Warn,
               text: format!("⚠️ {}: looks suspicious: {reasons}.", attachment.filename),
            })
         },
         Judgement::Ok => {},
      }
   }
   notes
}

async fn invite_info(code: &str) -> Option<InviteInfo> {
   if let Some(known) = STATE.with_borrow(|state| state.invites.get(code).cloned()) {
      return known;
   }
   let response = rest::get(format!("/invites/{code}?with_counts=true"))
      .await
      .ok()?;
   if response.status == 429 || response.status >= 500 {
      return None;
   }
   let info = if response.status == 200 {
      response
         .read::<RawInvite>()
         .and_then(|invite| invite.guild)
         .and_then(|guild| {
            Some(InviteInfo {
               guild_id:   guild.id?,
               guild_name: guild.name.unwrap_or_default(),
               verified:   guild
                  .features
                  .iter()
                  .any(|feature| feature == "VERIFIED" || feature == "PARTNERED"),
            })
         })
   } else {
      None
   };
   STATE.with_borrow_mut(|state| {
      if state.invites.len() > 500 {
         state.invites.clear();
      }
      state.invites.insert(code.to_owned(), info.clone());
   });
   info
}

async fn invite_notes(seen: &Seen, options: &Options) -> Vec<Note> {
   let mut notes = Vec::new();
   for code in invite_codes(&seen.content) {
      let Some(info) = invite_info(&code).await else {
         continue;
      };
      let mut assessment = assess_invite(&InviteInput {
         guild_name:       &info.guild_name,
         guild_created_at: created_at(info.guild_id),
         message_sent_at:  seen.sent_at(),
         verified:         info.verified,
         now:              now_ms(),
      });
      let copied = if info.verified {
         None
      } else {
         STATE.with_borrow(|state| copied_server(info.guild_id, &info.guild_name, &state.servers))
      };
      let mut lines = Vec::new();
      if let Some(copied) = copied {
         assessment.level = InviteLevel::High;
         lines.push(format!(
            "Copies the name of your server \"{copied}\", but is a different server. Scammers use this to fake \"please verify again\" links."
         ));
      }
      lines.extend(
         assessment
            .findings
            .iter()
            .map(|finding| finding.text.clone()),
      );
      let tone = match assessment.level {
         InviteLevel::High => Tone::Danger,
         InviteLevel::Medium => Tone::Warn,
         InviteLevel::Ok => Tone::Ok,
      };
      if tone == Tone::Ok && !options.invite_show_all {
         continue;
      }
      let verified = if info.verified {
         " · ✔ verified by Discord"
      } else {
         ""
      };
      notes.push(Note {
         tone,
         text: format!(
            "{} {}: server created {}{verified}",
            tone.icon(),
            info.guild_name,
            assessment.age_text
         ),
      });
      for line in lines {
         notes.push(Note {
            tone,
            text: format!("   {line}"),
         });
      }
   }
   notes
}

fn redraw(id: Option<u64>) {
   DECORATORS.with_borrow(|decorators| {
      for decorator in decorators {
         decorator.refresh(id);
      }
   });
}

fn store(id: u64, report: Report) {
   STATE.with_borrow_mut(|state| {
      if state.reports.insert(id, report).is_none() {
         state.order.push_back(id);
      }
      while state.reports.len() > MAX_REPORTS {
         let Some(oldest) = state.order.pop_front() else {
            break;
         };
         state.reports.remove(&oldest);
         state.asked.remove(&oldest);
      }
   });
   redraw(Some(id));
}

fn remember(text: String) {
   STATE.with_borrow_mut(|state| {
      state.recent.retain(|(_, known)| *known != text);
      state.recent.push_front((app::clock(), text));
      state.recent.truncate(MAX_RECENT);
   });
}

fn wanted(seen: &Seen, options: &Options) -> bool {
   let mine = me();
   !seen.system
      && (mine == 0 || seen.author_id != mine)
      && (seen.guild.is_none() || options.scan_servers)
}

async fn scan(seen: &Seen, live: bool) {
   let options = Options::load();
   if !wanted(seen, &options) {
      store(seen.id, Report::default());
      return;
   }
   refresh_caches().await;
   let mut placed = seen.clone();
   let mut is_group = false;
   if placed.guild.is_none()
      && let Some((guild, group)) = place_of(placed.channel).await
   {
      placed.guild = guild;
      is_group = group;
   }
   let seen = &placed;
   if !wanted(seen, &options) {
      store(seen.id, Report::default());
      return;
   }
   let mut report = STATE.with_borrow(|state| {
      Report {
         author:  seen.shown_name(),
         is_dm:   seen.guild.is_none(),
         scam:    scam_analysis(seen, &options, state, is_group),
         invites: Vec::new(),
         files:   name_notes(seen),
      }
   });
   store(seen.id, report.clone());

   report.invites = invite_notes(seen, &options).await;
   if options.check_files {
      report.files.extend(content_notes(seen).await);
   }
   let flagged = report.flagged();
   let headline = report.headline();
   store(seen.id, report.clone());

   STATE.with_borrow_mut(|state| {
      state.checked += 1;
      if flagged {
         state.warned += 1;
      }
   });
   if let (true, Some(why)) = (flagged, &headline) {
      remember(format!("{}: {why}", report.author));
   }
   if live {
      notify_if_needed(seen, &report, &options);
   }
}

fn notify_if_needed(seen: &Seen, report: &Report, options: &Options) {
   let allowed = if report.is_dm {
      options.notify_dms
   } else {
      options.notify_servers
   };
   if !allowed || STATE.with_borrow(|state| state.notified.contains(&seen.id)) {
      return;
   }
   let from = report.author.clone();
   let dangerous_file = report.files.iter().find(|note| note.tone == Tone::Danger);
   let scam_high = report
      .scam
      .as_ref()
      .filter(|scam| scam.level == Level::High)
      .and_then(|scam| {
         scam
            .findings
            .iter()
            .find(|finding| finding.severity == Severity::High)
      });
   let bad_invite = report.invites.iter().find(|note| note.tone == Tone::Danger);
   let (title, body) = if let Some(note) = dangerous_file {
      (
         format!("⛔ {from} sent you a dangerous file"),
         note.text.trim_start_matches("⛔ ").to_owned(),
      )
   } else if let Some(finding) = scam_high {
      (format!("⛔ Likely scam from {from}"), finding.text.clone())
   } else if let Some(note) = bad_invite {
      (
         format!("⛔ Dangerous invite from {from}"),
         note.text.trim_start_matches("⛔ ").to_owned(),
      )
   } else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      state.notified.insert(seen.id);
   });
   screen::notify(&screen::Note::new(&title, &body));
}

fn render_scam(report: &Report) -> Option<Drawing> {
   let scam = report.scam.as_ref()?;
   let high = scam.level == Level::High;
   let title = if high {
      "⚠️ Likely scam"
   } else {
      "⚠️ Possible scam"
   };
   let mut text = title.to_owned();
   for finding in &scam.findings {
      text.push_str("\n• ");
      text.push_str(&finding.text);
   }
   let color = if high { RED } else { AMBER };
   Some(Drawing {
      pieces: vec![Piece {
         text,
         color: Some(OPAQUE | color),
         symbols: Vec::new(),
      }],
      wash:   high.then_some(OPAQUE | RED),
   })
}

fn render_notes(notes: &[Note]) -> Option<Drawing> {
   let tone = worst(notes)?;
   let text = notes
      .iter()
      .map(|note| note.text.as_str())
      .collect::<Vec<_>>()
      .join("\n");
   Some(Drawing {
      pieces: vec![Piece {
         text,
         color: tone.color().map(|color| OPAQUE | color),
         symbols: Vec::new(),
      }],
      wash:   None,
   })
}

async fn refresh_scam_list(force: bool) -> Result<usize, String> {
   let fetched_at = STATE.with_borrow(|state| state.scam_list.fetched_at);
   if !force && app::clock().saturating_sub(fetched_at) < MAX_AGE_MS {
      return Ok(STATE.with_borrow(|state| state.scam_list.len()));
   }
   if REFRESHING.get() {
      return Err("already updating".to_owned());
   }
   REFRESHING.set(true);
   let response = web::fetch(web::Request {
      method:  web::Method::Get,
      url:     LIST_URL.to_owned(),
      headers: vec![("X-Identity".to_owned(), IDENTITY.to_owned())],
      body:    None,
   })
   .await;
   REFRESHING.set(false);
   let response = response.map_err(|err| format!("{err:?}"))?;
   if response.status != 200 {
      return Err(format!("HTTP {}", response.status));
   }
   let body = String::from_utf8_lossy(&response.body);
   let list =
      ScamList::from_list(&body, app::clock()).ok_or_else(|| "unexpected response".to_owned())?;
   if list.len() < MIN_PLAUSIBLE {
      return Err(format!("only {} entries", list.len()));
   }
   let count = list.len();
   if let Err(err) = store::write(LIST_KEY, &list.to_json()) {
      log(&format!("saving the scam list: {err:?}"));
   }
   STATE.with_borrow_mut(|state| {
      state.scam_list = list;
      state.forget_reports();
   });
   redraw(None);
   Ok(count)
}

async fn scam_list_loop() {
   if let Some(saved) = store::read(LIST_KEY).and_then(|text| ScamList::from_json(&text)) {
      STATE.with_borrow_mut(|state| {
         if state.scam_list.is_empty() {
            state.scam_list = saved;
         }
      });
      redraw(None);
   }
   loop {
      if Options::load().scam_list
         && let Err(err) = refresh_scam_list(false).await
      {
         log(&format!("scam list update failed: {err}"));
      }
      app::sleep(CHECK_EVERY_MS).await;
   }
}

async fn update_list_now() {
   match refresh_scam_list(true).await {
      Ok(_) => screen::toast("Scam list updated"),
      Err(err) => {
         log(&format!("scam list update failed: {err}"));
         screen::toast("Update failed. Check your connection and try again.");
      },
   }
}

fn stack(gap: Gap) -> Stack {
   Stack {
      gap,
      align: Align::Stretch,
      wraps: false,
   }
}

fn flow(gap: Gap) -> Stack {
   Stack {
      gap,
      align: Align::Middle,
      wraps: true,
   }
}

fn line(root: &Node, value: String, style: Lettering, color: Option<u32>) -> Result<(), Trouble> {
   let node = Node::new(
      Hook::Dialog.into(),
      &view::Part::Words(Words {
         text: value,
         lettering: style,
         color,
      }),
   )?;
   root.put(&node, None);
   Ok(())
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   Node::new(
      tag.into(),
      &view::Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     style,
         active:   false,
         disabled: false,
      }),
   )
}

fn card(root: &Node, title: Option<&str>, accent: Option<u32>) -> Result<Node, Trouble> {
   let made = Node::new(
      Hook::Dialog.into(),
      &view::Part::Card(Card {
         title: title.map(str::to_owned),
         edge:  accent,
      }),
   )
   .or_else(|_| {
      let fallback = Node::new(Hook::Dialog.into(), &view::Part::Column(stack(Gap::Small)))?;
      if let Some(title) = title {
         line(&fallback, title.to_owned(), Lettering::Title, accent)?;
      }
      Ok::<Node, Trouble>(fallback)
   })?;
   root.put(&made, None);
   Ok(made)
}

fn stat(
   root: &Node,
   label: &str,
   value: String,
   hint: Option<String>,
   accent: Option<u32>,
) -> Result<(), Trouble> {
   match Node::new(
      Hook::Dialog.into(),
      &view::Part::Stat(Stat {
         label: label.to_owned(),
         value: value.clone(),
         hint:  hint.clone(),
         color: accent,
      }),
   ) {
      Ok(tile) => root.put(&tile, None),
      Err(_) => {
         let fallback = Node::new(Hook::Dialog.into(), &view::Part::Column(stack(Gap::Tiny)))?;
         line(&fallback, label.to_owned(), Lettering::Label, None)?;
         line(&fallback, value, Lettering::Title, accent)?;
         if let Some(hint) = hint {
            line(&fallback, hint, Lettering::Quiet, None)?;
         }
         root.put(&fallback, None);
      },
   }
   Ok(())
}

fn badge(root: &Node, value: &str, color: u32) -> Result<(), Trouble> {
   let made = Node::new(
      Hook::Dialog.into(),
      &view::Part::Badge(Badge {
         text:  value.to_owned(),
         color: Some(color),
      }),
   )
   .or_else(|_| {
      Node::new(
         Hook::Dialog.into(),
         &view::Part::Words(Words {
            text:      value.to_owned(),
            lettering: Lettering::Label,
            color:     Some(color),
         }),
      )
   })?;
   root.put(&made, None);
   Ok(())
}

fn divider(root: &Node) -> Result<(), Trouble> {
   let made = Node::new(Hook::Dialog.into(), &view::Part::Line)?;
   root.put(&made, None);
   Ok(())
}

fn severity_color(severity: Severity) -> Option<u32> {
   match severity {
      Severity::High => Some(RED),
      Severity::Medium => Some(AMBER),
      Severity::Info => None,
   }
}

fn severity_badge(severity: Severity) -> (&'static str, u32) {
   match severity {
      Severity::High => ("Risk", RED),
      Severity::Medium => ("Caution", AMBER),
      Severity::Info => ("Note", BLUE),
   }
}

fn tone_accent(notes: &[Note]) -> u32 {
   if notes.iter().any(|note| matches!(note.tone, Tone::Danger)) {
      RED
   } else if notes.iter().any(|note| matches!(note.tone, Tone::Warn)) {
      AMBER
   } else if notes.iter().any(|note| matches!(note.tone, Tone::Ok)) {
      GREEN
   } else {
      BLUE
   }
}

fn open_why(id: u64, report: &Report) -> Result<(), Trouble> {
   let root = Node::new(Hook::Dialog.into(), &view::Part::Column(stack(Gap::Medium)))?;
   if let Some(scam) = &report.scam {
      let (title, accent) = if scam.level == Level::High {
         ("Likely scam", RED)
      } else {
         ("Possible scam", AMBER)
      };
      let section = card(&root, Some(title), Some(accent))?;
      for (index, finding) in scam.findings.iter().enumerate() {
         if index > 0 {
            divider(&section)?;
         }
         let entry = Node::new(Hook::Dialog.into(), &view::Part::Row(flow(Gap::Small)))?;
         let (word, color) = severity_badge(finding.severity);
         badge(&entry, word, color)?;
         line(
            &entry,
            finding.text.clone(),
            Lettering::Normal,
            severity_color(finding.severity),
         )?;
         section.put(&entry, None);
      }
   }
   for (title, notes) in [("Invites", &report.invites), ("Files", &report.files)] {
      if notes.is_empty() {
         continue;
      }
      let section = card(&root, Some(title), Some(tone_accent(notes)))?;
      for (index, note) in notes.iter().enumerate() {
         if index > 0 {
            divider(&section)?;
         }
         line(
            &section,
            note.text.trim_start().to_owned(),
            Lettering::Normal,
            note.tone.color(),
         )?;
      }
   }
   let tip = card(&root, Some("Stay safe"), Some(BLUE))?;
   line(&tip, SAFETY_TIP.to_owned(), Lettering::Quiet, None)?;
   let footer = Node::new(Hook::Dialog.into(), &view::Part::Row(stack(Gap::Small)))?;
   footer.put(
      &button(Hook::NotScam, "Not a scam", ButtonLook::Second)?,
      None,
   );
   footer.put(&button(Hook::Close, "Close", ButtonLook::Main)?, None);
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Why Shield flagged this".to_owned(),
         subtitle: Some(format!("Message from {}", report.author)),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )?;
   DIALOG.set(Some((mounted, Some(id))));
   Ok(())
}

fn age_of(at: u64) -> String {
   let minutes = (app::clock().saturating_sub(at) / 60_000).max(1);
   if minutes < 60 {
      format!("{minutes} min ago")
   } else {
      format!("{} h ago", (minutes + 30) / 60)
   }
}

fn clock_of(at: u64) -> String {
   let offset = i64::from(app::utc_offset(at).unwrap_or(0));
   let local = i64::try_from(at / 1000).unwrap_or(0).saturating_add(offset);
   let today = i64::try_from(app::clock() / 1000)
      .unwrap_or(0)
      .saturating_add(offset);
   if local.div_euclid(86_400) == today.div_euclid(86_400) {
      let seconds = local.rem_euclid(86_400);
      format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60)
   } else {
      let ago = (today.div_euclid(86_400) - local.div_euclid(86_400)).max(1);
      if ago == 1 {
         "yesterday".to_owned()
      } else {
         format!("{ago} days ago")
      }
   }
}

fn open_center() -> Result<(), Trouble> {
   let (count, fetched_at, checked, warned, recent) = STATE.with_borrow(|state| {
      (
         state.scam_list.len(),
         state.scam_list.fetched_at,
         state.checked,
         state.warned,
         state.recent.iter().cloned().collect::<Vec<_>>(),
      )
   });
   let options = Options::load();
   let root = Node::new(Hook::Dialog.into(), &view::Part::Column(stack(Gap::Medium)))?;
   let status = card(
      &root,
      Some("\u{1F6E1}\u{FE0F} Protection active"),
      Some(GREEN),
   )?;
   line(
      &status,
      format!(
         "Links: IP loggers, scam sites, lookalikes. Messages and invites: scam patterns. Files: \
          disguised programs, macros and hidden programs inside documents and archives. {}",
         if options.scan_servers {
            "In DMs and servers."
         } else {
            "In DMs only."
         }
      ),
      Lettering::Quiet,
      None,
   )?;
   line(
      &root,
      if !options.scam_list {
         "Scam list: turned off.".to_owned()
      } else if count == 0 {
         "Scam list not loaded yet.".to_owned()
      } else {
         format!(
            "Scam list: {count} domains, updated {}.",
            age_of(fetched_at)
         )
      },
      Lettering::Normal,
      None,
   )?;
   let tiles = Node::new(Hook::Dialog.into(), &view::Part::Row(flow(Gap::Small)))?;
   stat(
      &tiles,
      "\u{1F4AC} Messages checked",
      checked.to_string(),
      None,
      None,
   )?;
   stat(
      &tiles,
      "\u{26D4} Threats found",
      warned.to_string(),
      None,
      Some(if warned == 0 { GREEN } else { RED }),
   )?;
   root.put(&tiles, None);
   line(&root, "Found".to_owned(), Lettering::Title, None)?;
   if recent.is_empty() {
      line(
         &root,
         "Nothing dangerous found yet.".to_owned(),
         Lettering::Quiet,
         None,
      )?;
   }
   let list = Node::new(Hook::Dialog.into(), &view::Part::Column(stack(Gap::Small)))?;
   for (at, entry) in recent {
      let row = Node::new(
         Hook::Dialog.into(),
         &view::Part::Row(Stack {
            gap:   Gap::Medium,
            align: Align::Start,
            wraps: false,
         }),
      )?;
      line(&row, clock_of(at), Lettering::Quiet, None)?;
      line(&row, entry, Lettering::Normal, None)?;
      list.put(&row, None);
   }
   root.put(&list, None);
   let footer = Node::new(Hook::Dialog.into(), &view::Part::Row(stack(Gap::Small)))?;
   if checked > 0 || warned > 0 || STATE.with_borrow(|state| !state.recent.is_empty()) {
      footer.put(
         &button(Hook::ClearLog, "Clear log", ButtonLook::Second)?,
         None,
      );
   }
   footer.put(
      &button(Hook::UpdateList, "Update now", ButtonLook::Second)?,
      None,
   );
   footer.put(&button(Hook::Close, "Close", ButtonLook::Main)?, None);
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Shield".to_owned(),
         subtitle: Some("Protection center".to_owned()),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )?;
   DIALOG.set(Some((mounted, None)));
   Ok(())
}

async fn check_friend_request(payload: &Heard) {
   let Some(relationship) = RawRelationship::from_tree(payload) else {
      return;
   };
   STATE.with_borrow_mut(|state| state.friends.loaded_at = 0);
   if relationship.kind != Some(PENDING_REQUEST) {
      return;
   }
   let user = relationship.user;
   let Some(id) = user.as_ref().and_then(|user| user.id).or(relationship.id) else {
      return;
   };
   refresh_caches().await;
   let username = user
      .as_ref()
      .and_then(|user| user.username.clone())
      .unwrap_or_default();
   let display_name = user
      .as_ref()
      .and_then(|user| user.global_name.clone())
      .unwrap_or_default();
   let mutual = mutual_servers(id).await;
   let findings = STATE.with_borrow(|state| {
      friend_request_risk(&FriendRequest {
         username:       &username,
         display_name:   &display_name,
         created_at:     created_at(id),
         mutual_servers: mutual,
         friend_names:   &state.friends.names,
         now:            now_ms(),
      })
   });
   let Some(worst) = findings
      .iter()
      .find(|finding| finding.severity == Severity::High)
      .or_else(|| findings.first())
   else {
      return;
   };
   let name = if display_name.is_empty() {
      if username.is_empty() {
         "someone".to_owned()
      } else {
         username.clone()
      }
   } else {
      display_name.clone()
   };
   let icon = if worst.severity == Severity::High {
      "⛔"
   } else {
      "⚠️"
   };
   let body = findings
      .iter()
      .map(|finding| finding.text.as_str())
      .collect::<Vec<_>>()
      .join(" ");
   remember(format!("Friend request from {name}: {}", worst.text));
   screen::notify(&screen::Note::new(
      &format!("{icon} Suspicious friend request from {name}"),
      &body,
   ));
}

async fn on_message_create(payload: &Heard) {
   let Some(seen) = payload.message().and_then(seen_from) else {
      return;
   };
   if !seen.bot {
      STATE.with_borrow_mut(|state| {
         state.spam.add(
            &seen.author_id.to_string(),
            &seen.channel.to_string(),
            &seen.content,
            now_ms(),
         );
      });
   }
   STATE.with_borrow_mut(|state| {
      state.asked.insert(seen.id);
   });
   scan(&seen, true).await;
}

async fn on_message_update(payload: &Heard) {
   let Some(id) = payload.id("id") else {
      return;
   };
   if !STATE.with_borrow(|state| state.reports.contains_key(&id)) {
      return;
   }
   app::sleep(400).await;
   let found = past::message(id).await;
   if let Some(seen) = found
      .as_ref()
      .or_else(|| payload.message())
      .and_then(seen_from)
   {
      scan(&seen, false).await;
   }
}

struct Shield;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Looks for warning signs in DMs and servers: disguised programs, macros and hidden programs in documents and ZIPs, IP loggers, scam sites, lookalike links, scam messages and fake invites. It does not scan for known viruses, so keep your own antivirus. Nothing is run or uploaded.",
   warning: "Downloads files from your chats by itself to check them, even in chats you haven't opened. They come from Discord. Also looks up invites at Discord and gets a list of scam sites from phish.sinking.yachts every 12 hours. Your messages, links and files are not sent there",
   version: "1.1.9",
   author: "Velacord",
)]
impl Plugin for Shield {
   async fn start() -> Result<(), String> {
      define_settings();
      let all = Only::ALL;
      let subscriptions = vec![
         events::listen(Hook::MessageCreate, events::Event::MessageCreate, all)?,
         events::listen(Hook::MessageUpdate, events::Event::MessageUpdate, all)?,
         events::listen(Hook::RelationshipAdd, events::Event::RelationshipAdd, all)?,
         events::listen(
            Hook::RelationshipChange,
            events::Event::RelationshipUpdate,
            all,
         )?,
         events::listen(
            Hook::RelationshipChange,
            events::Event::RelationshipRemove,
            all,
         )?,
      ];
      let content = Place::MessageContent.name();
      let decorators = vec![
         marks::add(Hook::Scam, content, 5)?,
         marks::add(Hook::Invites, content, 4)?,
         marks::add(Hook::Files, content, 3)?,
      ];
      DECORATORS.set(decorators);
      let action = menus::add(Hook::Why, Menu::Message, &Row {
         face:       Choice {
            label:  "Why is this flagged?".to_owned(),
            icon:   Some(Icon::Named("Shield".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .ok();
      HELD.set(Some(Held {
         _subscriptions: subscriptions,
         _action:        action,
         _send:          typing::follow(Hook::Send, Moment::Send)?,
      }));
      app::later(Hook::ListLoop, 0);
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      match tag {
         Hook::ListLoop => scam_list_loop().await,
         Hook::Lookup => {
            let seen = past::message(id).await.as_ref().and_then(seen_from);
            match seen {
               Some(seen) => scan(&seen, false).await,
               None => store(id, Report::default()),
            }
         },
         _ => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::MessageCreate => on_message_create(payload).await,
         Hook::MessageUpdate => on_message_update(payload).await,
         Hook::RelationshipAdd => check_friend_request(payload).await,
         Hook::RelationshipChange => {
            STATE.with_borrow_mut(|state| state.friends.loaded_at = 0);
         },
         _ => {},
      }
   }

   fn draw(tag: Hook, id: u64) -> Option<Drawing> {
      let report = STATE.with_borrow_mut(|state| {
         if state.dismissed.contains(&id) {
            return None;
         }
         let report = state.reports.get(&id).cloned();
         if report.is_none() && state.asked.insert(id) {
            app::later(Hook::Lookup, id);
         }
         report
      })?;
      match tag {
         Hook::Scam => render_scam(&report),
         Hook::Invites => render_notes(&report.invites),
         Hook::Files => render_notes(&report.files),
         _ => None,
      }
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      let Some(id) = message.id("id") else {
         return false;
      };
      STATE.with_borrow(|state| {
         !state.dismissed.contains(&id) && state.reports.get(&id).is_some_and(Report::flagged)
      })
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      let Some(id) = message.id("id") else {
         screen::toast("Couldn't read this message. Please try again.");
         return;
      };
      if !STATE.with_borrow(|state| state.reports.contains_key(&id))
         && let Some(seen) = seen_from(message)
      {
         scan(&seen, false).await;
      }
      let Some(report) = STATE.with_borrow(|state| state.reports.get(&id).cloned()) else {
         screen::toast("Shield hasn't checked this message yet. Please try again in a moment.");
         return;
      };
      if !report.flagged() {
         screen::toast("Shield found nothing wrong with this message");
         return;
      }
      DIALOG.take();
      if let Err(err) = open_why(id, &report) {
         log(&format!("opening the details: {}", err.name()));
         screen::toast("Couldn't open the details. Please try again.");
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Dialog, Touch::Closed) | (Hook::Close, Touch::Pressed) => {
            DIALOG.take();
         },
         (Hook::NotScam, Touch::Pressed) => {
            let id = DIALOG.take().and_then(|(_, id)| id);
            if let Some(id) = id {
               STATE.with_borrow_mut(|state| {
                  state.dismissed.insert(id);
               });
               redraw(Some(id));
            }
            screen::toast("Marked as not a scam");
         },
         (Hook::UpdateList, Touch::Pressed) => {
            DIALOG.take();
            update_list_now().await;
         },
         (Hook::ClearLog, Touch::Pressed) => {
            STATE.with_borrow_mut(|state| {
               state.checked = 0;
               state.warned = 0;
               state.recent.clear();
            });
            DIALOG.take();
            if let Err(err) = open_center() {
               log(&format!("opening the protection center: {}", err.name()));
            }
         },
         _ => {},
      }
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| {
         state.forget_reports();
         state.friends = Friends::default();
         state.places.clear();
         state.servers_at = 0;
      });
      redraw(None);
   }

   async fn changed(key: String, _value: options::Value) {
      if key == SCAM_LIST && Options::load().scam_list {
         update_list_now().await;
         return;
      }
      STATE.with_borrow_mut(State::forget_reports);
      redraw(None);
   }

   async fn pressed(key: String) {
      if key == UPDATE_LIST {
         update_list_now().await;
      } else if key == OPEN_CENTER {
         DIALOG.take();
         if let Err(err) = open_center() {
            log(&format!("opening the protection center: {}", err.name()));
            screen::toast("Couldn't open the protection center. Please try again.");
         }
      }
   }

   fn before_send(_tag: Hook, text: String, _place: Spot) -> Verdict {
      if !Options::load().token_guard {
         return Verdict::Keep;
      }
      let mine = me();
      if mine == 0 || !contains_own_token(&text, &mine.to_string()) {
         return Verdict::Keep;
      }
      remember("You tried to send your login token: Shield held the message back".to_owned());
      screen::toast("Message not sent: it contains your login token. Never share it with anyone.");
      Verdict::Drop
   }
}
