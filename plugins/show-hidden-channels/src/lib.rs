use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   rewrite_handler::Verdict,
   voice_join_handler::Verdict as JoinVerdict,
};
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
      get,
   },
   discord_write::{
      intercept_requests,
      respond_locally,
   },
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      sleep,
   },
   json::{
      Kind as JsonKind,
      Value,
   },
   lists::{
      Rules,
      SideList,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   navigation::open_message,
   rewrite::{
      enqueue,
      intercept,
   },
   settings::{
      Value as Setting,
      set,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      Decorator,
      Glyph,
      GlyphArt,
      MenuAction,
      MenuTarget,
      Mounted,
      Piece,
      Rendered,
      add_menu_action,
      current_place,
      decorate,
      hook_voice_join_requests,
      place_moved,
      toast,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const RELOAD_PAUSE_MS: u32 = 1_500;
const VIEW_CHANNEL: u64 = 1 << 10;
const ADMINISTRATOR: u64 = 1 << 3;
const CONNECT: u64 = 1 << 20;
const MEMBER_OVERWRITE: u64 = 1;
const OBFUSCATED: u64 = 1 << 17;
const LOCK: &str = "🔒 ";
const ORIGINAL_PREFIX: &str = "original:";
const FINE_PREFIX: &str = "fine:";
const HIDDEN_NAME: &str = "___hidden___";
const NO_ACCESS: &str = "No access";
const CANT_JOIN: &str = "This voice channel is locked, you can't join it";
const LOCKED_TOPIC: &str = "Locked. Discord hides the name and messages of this channel from you.";
const LISTED: usize = 20;
const UPDATE_PAUSE_MS: u32 = 300;
const LOOK_PAUSE_MS: u32 = 100;
const PLACE_WAIT_MS: u32 = 600_000;
const SETTLE_PAUSES_MS: [u32; 2] = [3_000, 9_000];
const JUST_STOPPED: &str = "stopped";
const MOST_FADED: usize = 20_000;
const EYE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><defs><mask id="cut"><rect width="24" height="24" fill="#fff"/><path d="M5 2.5 22 19.5" stroke="#000" stroke-width="3" stroke-linecap="round"/></mask></defs><g mask="url(#cut)"><path fill="#000" fill-rule="evenodd" d="M12 5c4.8 0 8.6 2.9 10.3 6.2a1.7 1.7 0 0 1 0 1.6C20.6 16.1 16.8 19 12 19s-8.6-2.9-10.3-6.2a1.7 1.7 0 0 1 0-1.6C3.4 7.9 7.2 5 12 5Zm0 2.8a4.2 4.2 0 1 0 0 8.4 4.2 4.2 0 0 0 0-8.4Zm0 1.9a2.3 2.3 0 1 1 0 4.6 2.3 2.3 0 0 1 0-4.6Z"/></g><path d="M3.5 3.5 20.5 20.5" stroke="#000" stroke-width="2" stroke-linecap="round"/></svg>"##;
const SHOWN_TYPES: [u64; 7] = [0, 2, 4, 5, 13, 15, 16];
const VOICE_TYPES: [u64; 2] = [2, 13];
const CATEGORY: u64 = 4;
const SHOW_AGAIN: &str = "showAgain";
const SWITCHES: [(&str, &str, fn(&Options) -> bool); 4] = [
   ("showHidden", "Show hidden channels", |options| options.show_hidden),
   ("markLocked", "Lock in front of the name", |options| options.mark_locked),
   ("grayOut", "Show in gray", |options| options.gray_out),
   ("crossedEye", "Crossed-out eye", |options| options.crossed_eye),
];

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "showHidden",
      title = "Show hidden channels",
      description = "Turn this off to hide them again without turning the plugin off",
      default = true
   )]
   show_hidden: bool,
   #[setting(
      key = "markLocked",
      title = "Mark hidden channels with a lock",
      description = "Puts a lock in front of the names of channels you can't open",
      default = true
   )]
   mark_locked: bool,
   #[setting(
      key = "grayOut",
      title = "Show hidden channels in gray",
      description = "Fades them, like channels you muted",
      default = false
   )]
   gray_out: bool,
   #[setting(
      key = "crossedEye",
      title = "Mark hidden channels with a crossed-out eye",
      description = "Puts the eye at the right end of the row, in place of the invite button",
      default = false
   )]
   crossed_eye: bool,
   #[setting(
      key = "showAgain",
      title = "Show the channels you hid",
      description = "Right-click a hidden channel and click \"Hide this channel\" to hide only that one. This button brings them all back"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   show_again: (),
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Guild,
   Channel,
   Role,
   RoleDelete,
   Member,
   Messages,
   Reload,
   Access,
   Open,
   Settle,
   Look,
   Eye,
   Hide,
   Menu,
   TurnOn,
   TurnOff,
   Back,
   Join,
   Page,
   Watch,
}

#[derive(Default, Clone)]
struct GuildInfo {
   owner:     Option<u64>,
   roles:     HashMap<u64, u64>,
   positions: HashMap<u64, u64>,
   mine:      HashMap<u64, Vec<u64>>,
}

#[derive(Default)]
struct State {
   hooks:  Vec<Subscription>,
   guards: Vec<Interceptor>,
   guilds: HashMap<u64, GuildInfo>,
   lost:   HashMap<u64, Vec<u64>>,
   leaving: bool,
   shown:  HashMap<u64, u64>,
   stale:  bool,
   rows:   Option<Rules>,
   eye:    Option<Decorator>,
   closed: BTreeSet<u64>,
   menus:  Vec<Action>,
   joins:  Option<Mounted>,
   page:   Option<u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn note_shown(channel: u64, guild: u64, shown: bool) {
   let ask = STATE.with_borrow_mut(|state| {
      let before = if shown { state.shown.insert(channel, guild) } else { state.shown.remove(&channel) };
      before.is_some() != shown && !std::mem::replace(&mut state.stale, true)
   });
   if ask {
      defer(Hook::Look.into(), 0);
   }
}

fn closed_key(me: u64) -> String {
   format!("closed:{me}")
}

fn load_closed() {
   let closed = current_user()
      .and_then(|me| storage::get(&closed_key(me)))
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default();
   STATE.with_borrow_mut(|state| state.closed = closed);
}

fn save_closed(me: u64, closed: BTreeSet<u64>) -> bool {
   let ids = closed.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   if let Err(err) = storage::set(&closed_key(me), &format!("[{ids}]")) {
      write(Level::Warn, &format!("show-hidden-channels: could not save the channels you hid: {}", err.name()));
      toast("Could not save that change, please try again");
      return false;
   }
   STATE.with_borrow_mut(|state| state.closed = closed);
   true
}

fn kind_of(channel: &Value) -> u64 {
   channel.get("type").and_then(|kind| kind.unsigned()).unwrap_or(0)
}

fn choice(label: String, icon: &str) -> Choice {
   Choice {
      label,
      icon: Some(Icon::Mana(icon.to_owned())),
      danger: false,
   }
}

fn add_menus() {
   let rows = [
      (Hook::Hide, MenuTarget::Channel, choice("Hide this channel".to_owned(), "EyeSlash"), Vec::new()),
      (Hook::Menu, MenuTarget::Channel, choice("Hidden channels".to_owned(), "Eye"), menu_rows(None)),
      (Hook::TurnOn, MenuTarget::Guild, choice("Show hidden channels".to_owned(), "Eye"), Vec::new()),
      (Hook::TurnOff, MenuTarget::Guild, choice("Stop showing hidden channels".to_owned(), "EyeSlash"), Vec::new()),
      (Hook::Back, MenuTarget::Guild, choice("Show the channels you hid".to_owned(), "Eye"), Vec::new()),
   ];
   let menus = rows
      .into_iter()
      .filter_map(|(hook, target, row, children)| {
         let action = MenuAction {
            row,
            priority: 0,
            conditional: true,
            children,
         };
         add_menu_action(hook.into(), target, &action)
            .inspect_err(|err| write(Level::Info, &format!("show-hidden-channels: no menu row: {}", err.name())))
            .ok()
      })
      .collect();
   STATE.with_borrow_mut(|state| state.menus = menus);
}

fn menu_rows(guild: Option<u64>) -> Vec<Choice> {
   let options = Options::load();
   let mut rows = SWITCHES
      .iter()
      .map(|(_, label, on)| {
         let mark = if on(&options) { "velacord:check-on" } else { "velacord:check-off" };
         choice((*label).to_owned(), mark)
      })
      .collect::<Vec<_>>();
   match guild.map_or(0, |guild| closed_in(guild).len()) {
      0 => {},
      1 => rows.push(choice("Show the channel you hid".to_owned(), "Eye")),
      count => rows.push(choice(format!("Show the {count} channels you hid"), "Eye")),
   }
   rows
}

fn closed_in(guild: u64) -> Vec<u64> {
   let Some(me) = current_user() else {
      return Vec::new();
   };
   let closed = STATE.with_borrow(|state| state.closed.clone());
   closed
      .into_iter()
      .filter(|&id| original_of(me, id).and_then(|original| id_of(original.get("guild_id"))) == Some(guild))
      .collect()
}

fn guild_of(target: MenuTarget, id: u64) -> Option<u64> {
   match target {
      MenuTarget::Guild => Some(id),
      MenuTarget::Channel => STATE.with_borrow(|state| state.shown.get(&id).copied()),
      MenuTarget::User => None,
   }
}

fn turn(key: &str, on: bool) {
   if !set(key, &Setting::Switch(on)) {
      toast("Could not save that change, please try again");
   }
}

async fn hide_one(me: u64, id: u64) {
   let mut closed = STATE.with_borrow(|state| state.closed.clone());
   closed.insert(id);
   if save_closed(me, closed) {
      open_cached(&Options::load(), guild_of(MenuTarget::Channel, id)).await;
      toast("Channel hidden. Right-click the server to bring it back");
   }
}

async fn bring_back(me: u64, guild: Option<u64>) {
   let mut closed = STATE.with_borrow(|state| state.closed.clone());
   let before = closed.len();
   match guild {
      Some(guild) => {
         let here = closed_in(guild);
         closed.retain(|id| !here.contains(id));
      },
      None => closed.clear(),
   }
   if closed.len() == before {
      toast("You didn't hide any channels");
      return;
   }
   if !save_closed(me, closed) {
      return;
   }
   let options = Options::load();
   if options.show_hidden {
      open_cached(&options, guild).await;
   }
   toast("The channels you hid are back");
}

fn forget_shown() {
   STATE.with_borrow_mut(|state| state.shown.clear());
   refresh_look(&Options::load());
}

fn refresh_look(options: &Options) {
   let (gray, eye) = (options.show_hidden && options.gray_out, options.show_hidden && options.crossed_eye);
   STATE.with_borrow_mut(|state| {
      state.stale = false;
      if (gray || eye) && state.rows.is_none() {
         match rules_for(SideList::Channels) {
            Ok(rows) => state.rows = Some(rows),
            Err(err) => write(Level::Warn, &format!("show-hidden-channels: rows stay as they are: {}", err.name())),
         }
      }
      if let Some(rows) = &state.rows {
         let picked = |on: bool| state.shown.keys().copied().filter(|_| on).take(MOST_FADED).collect::<Vec<_>>();
         if let Err(err) = rows.fade(&picked(gray)).and_then(|()| rows.hide_buttons(&picked(eye))) {
            write(Level::Warn, &format!("show-hidden-channels: rows stay as they are: {}", err.name()));
         }
      }
      if !eye {
         state.eye = None;
      } else if let Some(decorator) = &state.eye {
         decorator.invalidate(None);
      } else {
         match decorate(Hook::Eye.into(), Decoration::ChannelEnd.name(), 0) {
            Ok(decorator) => state.eye = Some(decorator),
            Err(err) => write(Level::Warn, &format!("show-hidden-channels: no eye: {}", err.name())),
         }
      }
   });
}

fn id_of(value: Option<Value>) -> Option<u64> {
   value.and_then(|value| value.unsigned())
}

fn items_of(value: &Value) -> Vec<Value> {
   match value.kind() {
      JsonKind::Array => value.items(),
      JsonKind::Object => value.entries().into_iter().map(|(_, value)| value).collect(),
      _ => Vec::new(),
   }
}

fn list(value: Option<Value>) -> Vec<Value> {
   value.as_ref().map(items_of).unwrap_or_default()
}

fn absorb_roles(info: &mut GuildInfo, roles: Vec<Value>) {
   for role in roles {
      if let (Some(id), Some(permissions)) = (id_of(role.get("id")), id_of(role.get("permissions"))) {
         info.roles.insert(id, permissions);
         let position = role.get("position").and_then(|position| position.unsigned()).unwrap_or(0);
         info.positions.insert(id, position);
      }
   }
}

fn member_roles(member: &Value) -> Vec<u64> {
   list(member.get("roles")).iter().filter_map(|role| role.unsigned()).collect()
}

fn member_user(member: &Value) -> Option<u64> {
   id_of(member.get("user_id")).or_else(|| id_of(member.get("user").and_then(|user| user.get("id"))))
}

fn absorb_guild(guild: &Value, me: Option<u64>, extra_members: Vec<Value>) -> Option<u64> {
   let id = id_of(guild.get("id"))
      .or_else(|| id_of(guild.get("properties").and_then(|properties| properties.get("id"))))?;
   let owner = id_of(guild.get("properties").and_then(|properties| properties.get("owner_id")))
      .or_else(|| id_of(guild.get("owner_id")));
   let mut roles = list(guild.get("roles"));
   if let Some(partial) = guild.get("partial_updates") {
      roles.extend(list(partial.get("roles")));
   }
   let mut members = list(guild.get("members"));
   members.extend(extra_members);
   let mine = me.and_then(|me| {
      let member = members.iter().find(|member| member_user(member) == Some(me))?;
      Some((me, member_roles(member)))
   });
   STATE.with_borrow_mut(|state| {
      let info = state.guilds.entry(id).or_default();
      if owner.is_some() {
         info.owner = owner;
      }
      absorb_roles(info, roles);
      if let Some((me, roles)) = mine {
         info.mine.insert(me, roles);
      }
   });
   Some(id)
}

fn can_view(guild: u64, me: u64, overwrites: &[Value]) -> Option<bool> {
   STATE.with_borrow(|state| {
      let info = state.guilds.get(&guild)?;
      if info.owner? == me {
         return Some(true);
      }
      may(info, guild, me, info.mine.get(&me)?, overwrites, VIEW_CHANNEL)
   })
}

fn may(info: &GuildInfo, guild: u64, me: u64, mine: &[u64], overwrites: &[Value], needed: u64) -> Option<bool> {
   let everyone = *info.roles.get(&guild)?;
   let mut permissions = everyone;
   for role in mine {
      permissions |= info.roles.get(role).copied().unwrap_or(0);
   }
   if permissions & ADMINISTRATOR != 0 {
      return Some(true);
   }
   let read = |overwrite: &Value| {
      (
         id_of(overwrite.get("id")).unwrap_or(0),
         overwrite.get("type").and_then(|kind| kind.unsigned()).unwrap_or(0),
         id_of(overwrite.get("allow")).unwrap_or(0),
         id_of(overwrite.get("deny")).unwrap_or(0),
      )
   };
   let parsed = overwrites.iter().map(read).collect::<Vec<_>>();
   if let Some((_, _, allow, deny)) = parsed.iter().find(|(id, kind, ..)| *id == guild && *kind != MEMBER_OVERWRITE) {
      permissions = (permissions & !deny) | allow;
   }
   let (mut allowed, mut denied) = (0, 0);
   for (id, kind, allow, deny) in &parsed {
      if *kind != MEMBER_OVERWRITE && *id != guild && mine.contains(id) {
         allowed |= allow;
         denied |= deny;
      }
   }
   permissions = (permissions & !denied) | allowed;
   if let Some((_, _, allow, deny)) = parsed.iter().find(|(id, kind, ..)| *id == me && *kind == MEMBER_OVERWRITE) {
      permissions = (permissions & !deny) | allow;
   }
   Some(permissions & needed == needed)
}

fn opened_overwrites(overwrites: &[Value], me: u64, kind: u64) -> String {
   let refused = if VOICE_TYPES.contains(&kind) { CONNECT } else { 0 };
   let mut parts = Vec::with_capacity(overwrites.len() + 1);
   let mut found = false;
   for overwrite in overwrites {
      let is_me = id_of(overwrite.get("id")) == Some(me)
         && overwrite.get("type").and_then(|kind| kind.unsigned()) == Some(MEMBER_OVERWRITE);
      if !is_me {
         parts.push(overwrite.to_text());
         continue;
      }
      found = true;
      let allow = (id_of(overwrite.get("allow")).unwrap_or(0) & !refused) | VIEW_CHANNEL;
      let deny = (id_of(overwrite.get("deny")).unwrap_or(0) & !VIEW_CHANNEL) | refused;
      parts.push(format!("{{\"id\":\"{me}\",\"type\":1,\"allow\":\"{allow}\",\"deny\":\"{deny}\"}}"));
   }
   if !found {
      parts.push(format!("{{\"id\":\"{me}\",\"type\":1,\"allow\":\"{VIEW_CHANNEL}\",\"deny\":\"{refused}\"}}"));
   }
   format!("[{}]", parts.join(","))
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn original_key(me: u64, channel: u64) -> String {
   format!("{ORIGINAL_PREFIX}{me}:{channel}")
}

fn remember_original(me: u64, channel: u64, guild: u64, original: &str) {
   let Some(saved) = Value::parse(original) else {
      return;
   };
   saved.set("guild_id", &quoted(&guild.to_string()));
   if original_of(me, channel).is_some_and(|known| same_but_newer(&known, &saved)) {
      return;
   }
   if storage::set(&original_key(me, channel), &saved.to_text()).is_err() {
      write(Level::Warn, "show-hidden-channels: could not keep a channel's original data");
   }
}

fn same_but_newer(known: &Value, next: &Value) -> bool {
   let bare = |channel: &Value| {
      let mut fields = channel
         .entries()
         .into_iter()
         .filter(|(key, _)| !["last_message_id", "last_pin_timestamp", "version"].contains(&key.as_str()))
         .map(|(key, value)| (key, value.to_text()))
         .collect::<Vec<_>>();
      fields.sort();
      fields
   };
   bare(known) == bare(next)
}

fn original_of(me: u64, channel: u64) -> Option<Value> {
   storage::get(&original_key(me, channel)).and_then(|json| Value::parse(&json))
}

fn drop_shared_originals() {
   for key in storage::keys() {
      if key.strip_prefix(ORIGINAL_PREFIX).is_some_and(|rest| !rest.contains(':')) {
         storage::delete(&key);
      }
   }
}

fn name_of(channel: &Value) -> String {
   channel.get("name").and_then(|name| name.text()).unwrap_or_default()
}

fn is_veiled(channel: &Value) -> bool {
   channel.get("topic").and_then(|topic| topic.text()).as_deref() == Some(LOCKED_TOPIC)
}

fn give_back(channel: &Value, original: &Value) {
   for (field, empty) in [
      ("name", "\"\""),
      ("permission_overwrites", "[]"),
      ("flags", "0"),
      ("topic", "null"),
      ("last_message_id", "null"),
   ] {
      let text = original.get(field).map_or_else(|| empty.to_owned(), |value| value.to_text());
      channel.set(field, &text);
   }
}

fn is_touched(channel: &Value, me: u64) -> bool {
   is_veiled(channel) || name_of(channel).starts_with(LOCK) || opened_for(channel, me)
}

fn without_opening(overwrites: Vec<Value>, me: u64) -> Vec<Value> {
   overwrites
      .into_iter()
      .filter(|overwrite| {
         id_of(overwrite.get("id")) != Some(me)
            || overwrite.get("type").and_then(|kind| kind.unsigned()) != Some(MEMBER_OVERWRITE)
            || id_of(overwrite.get("allow")) != Some(VIEW_CHANNEL)
            || id_of(overwrite.get("deny")).unwrap_or(0) & !CONNECT != 0
      })
      .collect()
}

fn joined(values: &[Value]) -> String {
   let parts = values.iter().map(Value::to_text).collect::<Vec<_>>();
   format!("[{}]", parts.join(","))
}

fn rebuild_original(channel: &Value, guild: u64, me: u64) -> bool {
   let name = name_of(channel);
   if name.strip_prefix(LOCK).unwrap_or(&name) != NO_ACCESS {
      return false;
   }
   let before = without_opening(list(channel.get("permission_overwrites")), me);
   if can_view(guild, me, &before) != Some(false) {
      return false;
   }
   let (Some(id), Some(original)) = (id_of(channel.get("id")), Value::parse(&channel.to_text())) else {
      return false;
   };
   let flags = channel.get("flags").and_then(|flags| flags.unsigned()).unwrap_or(0);
   original.set("name", &quoted(HIDDEN_NAME));
   original.set("flags", &(flags | OBFUSCATED).to_string());
   original.set("topic", "null");
   original.set("permission_overwrites", &joined(&before));
   remember_original(me, id, guild, &original.to_text());
   true
}

fn opened_for(channel: &Value, me: u64) -> bool {
   list(channel.get("permission_overwrites")).iter().any(|overwrite| {
      id_of(overwrite.get("id")) == Some(me)
         && overwrite.get("type").and_then(|kind| kind.unsigned()) == Some(MEMBER_OVERWRITE)
         && id_of(overwrite.get("allow")).unwrap_or(0) & VIEW_CHANNEL != 0
   })
}

fn needed_for(kind: u64) -> u64 {
   if VOICE_TYPES.contains(&kind) { VIEW_CHANNEL | CONNECT } else { VIEW_CHANNEL }
}

fn may_connect(channel: &Value, me: u64) -> bool {
   VOICE_TYPES.contains(&kind_of(channel))
      && !list(channel.get("permission_overwrites")).iter().any(|overwrite| {
         id_of(overwrite.get("id")) == Some(me)
            && overwrite.get("type").and_then(|kind| kind.unsigned()) == Some(MEMBER_OVERWRITE)
            && id_of(overwrite.get("deny")).unwrap_or(0) & CONNECT != 0
      })
}

fn shown_name(original: &str, options: &Options) -> String {
   let plain = original.strip_prefix(LOCK).unwrap_or(original);
   let plain = if plain == HIDDEN_NAME { NO_ACCESS } else { plain };
   if options.mark_locked { format!("{LOCK}{plain}") } else { plain.to_owned() }
}

fn rename(channel: &Value, original: &str, options: &Options) -> bool {
   let wanted = shown_name(original, options);
   let current = channel.get("name").and_then(|name| name.text()).unwrap_or_default();
   if current == wanted {
      return false;
   }
   channel.set("name", &quoted(&wanted));
   true
}

fn unveil(channel: &Value) -> bool {
   let flags = channel.get("flags").and_then(|flags| flags.unsigned()).unwrap_or(0);
   let mut changed = false;
   if flags & OBFUSCATED != 0 {
      channel.set("flags", &(flags & !OBFUSCATED).to_string());
      changed = true;
   }
   if !is_veiled(channel) {
      channel.set("topic", &quoted(LOCKED_TOPIC));
      changed = true;
   }
   if channel.get("last_message_id").is_some_and(|last| last.kind() != JsonKind::Null) {
      channel.set("last_message_id", "null");
      changed = true;
   }
   changed
}

fn open_channel(channel: &Value, guild: u64, me: u64, options: &Options) -> bool {
   let kind = kind_of(channel);
   if !SHOWN_TYPES.contains(&kind) {
      return false;
   }
   let Some(id) = id_of(channel.get("id")) else {
      return false;
   };
   if STATE.with_borrow(|state| state.closed.contains(&id)) {
      let original = original_of(me, id).filter(|_| is_touched(channel, me));
      if let Some(original) = &original {
         give_back(channel, original);
      }
      return original.is_some();
   }
   if let Some(original) = original_of(me, id)
      && is_touched(channel, me)
   {
      let before = list(original.get("permission_overwrites"));
      if can_view(guild, me, &before) == Some(true) {
         give_back(channel, &original);
         storage::delete(&original_key(me, id));
         note_shown(id, guild, false);
         return true;
      }
      let reopened = !opened_for(channel, me) || may_connect(channel, me);
      if reopened {
         channel.set("permission_overwrites", &opened_overwrites(&before, me, kind));
      }
      note_shown(id, guild, true);
      let name = original.get("name").and_then(|name| name.text()).unwrap_or_default();
      let renamed = rename(channel, &name, options);
      return unveil(channel) || renamed || reopened;
   }
   if is_veiled(channel) {
      return false;
   }
   let overwrites = list(channel.get("permission_overwrites"));
   match can_view(guild, me, &overwrites) {
      Some(false) => {},
      Some(true) => {
         storage::delete(&original_key(me, id));
         note_shown(id, guild, false);
         return false;
      },
      None => return false,
   }
   remember_original(me, id, guild, &channel.to_text());
   note_shown(id, guild, true);
   channel.set("permission_overwrites", &opened_overwrites(&overwrites, me, kind));
   let name = channel.get("name").and_then(|name| name.text()).unwrap_or_default();
   rename(channel, &name, options);
   unveil(channel);
   true
}

async fn open_cached(options: &Options, only: Option<u64>) -> usize {
   let Some(me) = current_user() else {
      return 0;
   };
   let query = match only {
      Some(guild) => {
         sql(
            "SELECT CAST(v AS TEXT) FROM channels WHERE k LIKE ?".to_owned(),
            vec![format!("{guild:020}:%")],
         )
      },
      None => sql("SELECT CAST(v AS TEXT) FROM channels".to_owned(), Vec::new()),
   };
   let Ok(rows) = query.await else {
      write(Level::Warn, "show-hidden-channels: could not read the cached channels");
      return 0;
   };
   let mut opened = 0;
   let mut lost: HashMap<u64, Vec<u64>> = HashMap::new();
   for row in &rows.rows {
      let Some(Cell::Text(json)) = row.first() else {
         continue;
      };
      let Some(channel) = Value::parse(json) else {
         continue;
      };
      let Some(guild) = id_of(channel.get("guild_id")) else {
         continue;
      };
      if let Some(id) = id_of(channel.get("id"))
         && is_touched(&channel, me)
         && original_of(me, id).is_none()
         && !rebuild_original(&channel, guild, me)
      {
         if can_view(guild, me, &[]).is_some() && storage::get(&format!("{FINE_PREFIX}{me}:{id}")).is_none() {
            lost.entry(guild).or_default().push(id);
         }
         continue;
      }
      if is_touched(&channel, me) {
         channel.set("topic", &quoted(LOCKED_TOPIC));
      }
      if open_channel(&channel, guild, me, options) && enqueue(Event::ChannelUpdate.name(), &channel.to_text()).is_ok() {
         opened += 1;
      }
   }
   if !lost.is_empty() {
      STATE.with_borrow_mut(|state| state.lost.extend(lost));
      defer(Hook::Reload.into(), 0);
   }
   opened
}

async fn reload(guild: u64, me: u64, wanted: &[u64]) {
   sleep(RELOAD_PAUSE_MS).await;
   let found = match get(format!("/guilds/{guild}/channels")).await {
      Ok(response) if (200..300).contains(&response.status) => Value::parse(&response.body),
      Ok(response) => {
         write(Level::Warn, &format!("show-hidden-channels: channel list returned {}", response.status));
         None
      },
      Err(err) => {
         write(Level::Warn, &format!("show-hidden-channels: channel list failed: {err:?}"));
         None
      },
   };
   let mut fixed = 0;
   for channel in list(found) {
      let Some(id) = id_of(channel.get("id")).filter(|id| wanted.contains(id)) else {
         continue;
      };
      if is_touched(&channel, me) && storage::set(&format!("{FINE_PREFIX}{me}:{id}"), "1").is_err() {
         write(Level::Warn, "show-hidden-channels: could not note a checked channel");
      }
      channel.set("guild_id", &quoted(&guild.to_string()));
      if enqueue(Event::ChannelUpdate.name(), &channel.to_text()).is_ok() {
         fixed += 1;
      }
   }
   write(Level::Info, &format!("show-hidden-channels: loaded {fixed} of {} channels again", wanted.len()));
}

fn on_ready(ready: &Value) -> bool {
   let Some(account) = id_of(ready.get("user").and_then(|user| user.get("id"))) else {
      return false;
   };
   let merged = list(ready.get("merged_members"));
   for (index, guild) in list(ready.get("guilds")).iter().enumerate() {
      let extra = merged.get(index).map(items_of).unwrap_or_default();
      absorb_guild(guild, Some(account), extra);
   }
   current_user() == Some(account)
}

async fn seed_from_cache() {
   let Some(me) = current_user() else {
      return;
   };
   let text = |cell: &Cell| {
      match cell {
         Cell::Text(text) => Some(text.clone()),
         Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
         _ => None,
      }
   };
   if let Ok(rows) = sql("SELECT CAST(v AS TEXT) FROM guilds".to_owned(), Vec::new()).await {
      for row in &rows.rows {
         if let Some(guild) = row.first().and_then(text).and_then(|json| Value::parse(&json)) {
            absorb_guild(&guild, None, Vec::new());
         }
      }
   }
   let mine = sql(
      "SELECT k, CAST(v AS TEXT) FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{me:020}")],
   )
   .await;
   if let Ok(rows) = mine {
      for row in &rows.rows {
         let guild = row
            .first()
            .and_then(text)
            .and_then(|key| key.split(':').next().map(|part| part.trim_start_matches('0').to_owned()))
            .and_then(|digits| digits.parse::<u64>().ok());
         let member = row.get(1).and_then(text).and_then(|json| Value::parse(&json));
         if let (Some(guild), Some(member)) = (guild, member) {
            let roles = member_roles(&member);
            STATE.with_borrow_mut(|state| {
               let info = state.guilds.entry(guild).or_default();
               info.mine.entry(me).or_insert(roles);
            });
         }
      }
   }
}

fn may_open(original: &Value) -> bool {
   let (Some(guild), Some(me)) = (id_of(original.get("guild_id")), current_user()) else {
      return false;
   };
   can_view(guild, me, &list(original.get("permission_overwrites"))) == Some(true)
}

fn hidden_target(path: &str) -> Option<(u64, String)> {
   let bare = path.split(['?', '#']).next().unwrap_or(path);
   let rest = bare.trim_start_matches('/').strip_prefix("channels/")?;
   let (id, tail) = rest.split_once('/').unwrap_or((rest, ""));
   let channel = id.parse::<u64>().ok()?;
   original_of(current_user()?, channel).filter(|original| !may_open(original))?;
   Some((channel, tail.trim_end_matches('/').to_owned()))
}

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

fn civil_from_days(days: i64) -> (i64, usize, i64) {
   let guess = 1970 + (days * 400).div_euclid(146_097);
   let year = guess + i64::from(new_year(guess + 1) <= days) - i64::from(new_year(guess) > days);
   let mut left = days - new_year(year);
   let mut month = 0;
   for length in month_lengths(year) {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, left + 1)
}

fn iso_time(millis: u64) -> String {
   let secs = millis / 1000;
   let day_secs = secs % 86_400;
   let (year, month, day) = civil_from_days(i64::try_from(secs / 86_400).unwrap_or(0));
   format!(
      "{year:04}-{:02}-{day:02}T{:02}:{:02}:{:02}.{:03}000+00:00",
      month + 1,
      day_secs / 3_600,
      day_secs / 60 % 60,
      day_secs % 60,
      millis % 1000
   )
}

fn listed(mentions: &[String]) -> String {
   let mut text = mentions.iter().take(LISTED).cloned().collect::<Vec<_>>().join("\n");
   if mentions.len() > LISTED {
      text.push_str(&format!("\nand {} more", mentions.len() - LISTED));
   }
   text
}

fn roles_with_access(info: &GuildInfo, guild: u64, overwrites: &[Value], needed: u64) -> Vec<String> {
   let mut roles = info
      .roles
      .keys()
      .copied()
      .filter(|role| *role != guild && may(info, guild, 0, &[*role], overwrites, needed) == Some(true))
      .collect::<Vec<_>>();
   roles.sort_by_key(|role| (std::cmp::Reverse(info.positions.get(role).copied().unwrap_or(0)), *role));
   roles.iter().map(|role| format!("<@&{role}>")).collect()
}

async fn members_with_access(info: &GuildInfo, guild: u64, overwrites: &[Value], needed: u64) -> Vec<String> {
   let rows = sql(
      "SELECT k, json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("{guild:020}:%")],
   )
   .await;
   let rows = match rows {
      Ok(rows) => rows.rows,
      Err(err) => {
         write(Level::Warn, &format!("show-hidden-channels: could not read the members: {err}"));
         return Vec::new();
      },
   };
   let mut members = Vec::new();
   for row in &rows {
      let (Some(Cell::Text(key)), Some(Cell::Text(roles))) = (row.first(), row.get(1)) else {
         continue;
      };
      let user = key.rsplit(':').next().and_then(|id| id.trim_start_matches('0').parse::<u64>().ok());
      let Some(user) = user.filter(|user| info.owner != Some(*user)) else {
         continue;
      };
      let roles = list(Value::parse(roles)).iter().filter_map(|role| role.unsigned()).collect::<Vec<_>>();
      if may(info, guild, user, &roles, overwrites, needed) == Some(true) {
         members.push(format!("<@{user}>"));
      }
   }
   members
}

fn field(name: &str, value: &str) -> String {
   format!("{{\"name\":{},\"value\":{},\"inline\":true}}", quoted(name), quoted(value))
}

fn lock_embed(original: &Value, info: &GuildInfo, guild: u64, members: &[String]) -> String {
   let kind = kind_of(original);
   let (title, description) = if VOICE_TYPES.contains(&kind) {
      ("🔒 Locked voice channel", "You can't join this voice channel or read its chat. Velacord sent nothing to Discord.")
   } else {
      (
         "🔒 Locked channel",
         "Discord hides the name and messages of this channel from you, so there is nothing to read here. \
          Velacord sent nothing to Discord.",
      )
   };
   let roles = roles_with_access(info, guild, &list(original.get("permission_overwrites")), needed_for(kind));
   let mut people = info.owner.map(|owner| format!("<@{owner}> (owner)")).into_iter().collect::<Vec<_>>();
   people.extend_from_slice(members);
   let mut fields = Vec::new();
   if !roles.is_empty() {
      fields.push(field(&format!("Roles with access ({})", roles.len()), &listed(&roles)));
   }
   if !people.is_empty() {
      fields.push(field(&format!("Members with access ({})", people.len()), &listed(&people)));
   }
   let note = if name_of(original) == HIDDEN_NAME {
      "The owner and everyone with Administrator can open every channel. Discord doesn't say who else can, for example who opened a ticket. \
       You only see members your Discord has loaded."
   } else {
      "You only see members your Discord has loaded."
   };
   format!(
      "{{\"type\":\"rich\",\"title\":{},\"description\":{},\"color\":9133302,\"fields\":[{}],\"footer\":{{\"text\":{}}}}}",
      quoted(title),
      quoted(description),
      fields.join(","),
      quoted(note),
   )
}

fn lock_message(channel: u64, guild: u64, embed: &str) -> String {
   let created = (channel >> 22) + 1_420_070_400_000;
   format!(
      concat!(
         "{{\"id\":\"{c}\",\"channel_id\":\"{c}\",\"guild_id\":\"{g}\",\"type\":0,\"content\":\"\",",
         "\"webhook_id\":\"{c}\",",
         "\"author\":{{\"id\":\"{c}\",\"username\":\"Velacord\",\"global_name\":null,",
         "\"discriminator\":\"0000\",\"avatar\":null,\"bot\":true,\"public_flags\":0}},",
         "\"embeds\":[{e}],",
         "\"attachments\":[],\"mentions\":[],\"mention_roles\":[],\"components\":[],",
         "\"pinned\":false,\"mention_everyone\":false,\"tts\":false,\"flags\":0,",
         "\"timestamp\":\"{t}\",\"edited_timestamp\":null}}"
      ),
      c = channel,
      g = guild,
      e = embed,
      t = iso_time(created),
   )
}

fn lock_parts(channel: u64) -> Option<(Value, GuildInfo, u64)> {
   let original = original_of(current_user()?, channel)?;
   let guild = id_of(original.get("guild_id"))?;
   let info = STATE.with_borrow(|state| state.guilds.get(&guild).cloned())?;
   Some((original, info, guild))
}

fn lock_page(channel: u64) -> String {
   let Some((original, info, guild)) = lock_parts(channel) else {
      return "[]".to_owned();
   };
   format!("[{}]", lock_message(channel, guild, &lock_embed(&original, &info, guild, &[])))
}

async fn add_members(channel: u64) {
   let Some((original, info, guild)) = lock_parts(channel) else {
      return;
   };
   let overwrites = list(original.get("permission_overwrites"));
   let members = members_with_access(&info, guild, &overwrites, needed_for(kind_of(&original))).await;
   if members.is_empty() {
      return;
   }
   sleep(UPDATE_PAUSE_MS).await;
   let message = lock_message(channel, guild, &lock_embed(&original, &info, guild, &members));
   if let Err(err) = enqueue(Event::MessageUpdate.name(), &message) {
      write(Level::Warn, &format!("show-hidden-channels: could not list the members: {}", err.name()));
   }
}

fn show_page(channel: u64) -> bool {
   STATE.with_borrow_mut(|state| state.page = Some(channel));
   open_message(guild_of(MenuTarget::Channel, channel), channel, channel)
      .inspect_err(|err| {
         write(Level::Info, &format!("show-hidden-channels: page of a locked voice channel not opened: {}", err.name()));
      })
      .is_ok()
}

fn is_locked_voice(channel: u64) -> bool {
   STATE.with_borrow(|state| state.shown.contains_key(&channel))
      && current_user()
         .and_then(|me| original_of(me, channel))
         .is_some_and(|original| VOICE_TYPES.contains(&kind_of(&original)))
}

async fn watch_place() {
   while !STATE.with_borrow(|state| state.leaving) {
      let here = current_place().channel;
      if STATE.with_borrow(|state| state.page) != here {
         match here.filter(|&channel| is_locked_voice(channel)) {
            Some(channel) => {
               show_page(channel);
            },
            None => STATE.with_borrow_mut(|state| state.page = None),
         }
      }
      place_moved(PLACE_WAIT_MS).await;
   }
}

async fn restore_all(forget: bool) -> usize {
   let Some(me) = current_user() else {
      return 0;
   };
   let Ok(rows) = sql("SELECT CAST(v AS TEXT) FROM channels".to_owned(), Vec::new()).await else {
      write(Level::Warn, "show-hidden-channels: could not read the cached channels");
      return 0;
   };
   let mut restored = 0;
   for row in &rows.rows {
      let Some(Cell::Text(json)) = row.first() else {
         continue;
      };
      let Some(channel) = Value::parse(json).filter(|channel| is_touched(channel, me)) else {
         continue;
      };
      let Some(id) = id_of(channel.get("id")) else {
         continue;
      };
      let key = original_key(me, id);
      let Some(original) = storage::get(&key) else {
         continue;
      };
      if enqueue(Event::ChannelUpdate.name(), &original).is_err() {
         continue;
      }
      restored += 1;
      if forget {
         storage::delete(&key);
      }
   }
   restored
}

struct ShowHiddenChannels;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [rewrite, discord_write, navigation],
   min_velacord: "2026.12.25.1905",
   description: "Shows the channels a server hides from you, marked with a lock, a crossed-out eye or in gray. Open one to see which roles and members can always get in",
   warning: "Changes the channel data Discord keeps on this PC so locked channels show, and keeps the original on this PC to undo it. Also remembers there which channels you hid yourself. When you click a locked voice channel, it opens that channel's page instead of joining. The channels are hidden again when you turn the plugin off or remove it. Sometimes asks Discord for a server's channel list again, but changes nothing there",
   version: "1.3.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ShowHiddenChannels {
   async fn init() -> Result<(), String> {
      let all = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let mut hooks = vec![
         subscribe(Hook::Ready.into(), Event::Ready.name(), all()).map_err(|err| err.name().to_owned())?,
         subscribe(Hook::Guild.into(), Event::GuildCreate.name(), all()).map_err(|err| err.name().to_owned())?,
         intercept(Hook::Channel.into(), Event::ChannelCreate.name(), all()).map_err(|err| err.name().to_owned())?,
         intercept(Hook::Channel.into(), Event::ChannelUpdate.name(), all()).map_err(|err| err.name().to_owned())?,
      ];
      hooks.extend(
         [
            (Hook::Role, "GUILD_ROLE_CREATE"),
            (Hook::Role, "GUILD_ROLE_UPDATE"),
            (Hook::RoleDelete, "GUILD_ROLE_DELETE"),
            (Hook::Member, Event::GuildMemberUpdate.name()),
         ]
         .into_iter()
         .filter_map(|(tag, event)| subscribe(tag.into(), event, all()).ok()),
      );
      let guards = vec![intercept_requests(Hook::Messages.into(), &Route {
         method:   None,
         endpoint: Endpoint::Path(Pattern {
            prefix: "/channels/".to_owned(),
            suffix: None,
         }),
      })];
      let joins = hook_voice_join_requests(Hook::Join.into())
         .inspect_err(|err| {
            write(Level::Info, &format!("show-hidden-channels: only Discord refuses locked voice channels here: {}", err.name()));
         })
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.guards = guards;
         state.joins = joins;
      });
      drop_shared_originals();
      load_closed();
      add_menus();
      seed_from_cache().await;
      let options = Options::load();
      if options.show_hidden {
         let opened = open_cached(&options, None).await;
         write(Level::Info, &format!("show-hidden-channels: opened {opened} hidden channels"));
      }
      defer(Hook::Watch.into(), 0);
      if storage::get(JUST_STOPPED).is_some() {
         storage::delete(JUST_STOPPED);
         defer(Hook::Settle.into(), 0);
      }
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag == Hook::Access {
         add_members(id).await;
         return;
      }
      if tag == Hook::Page {
         if !show_page(id) {
            toast(CANT_JOIN);
         }
         return;
      }
      if tag == Hook::Watch {
         watch_place().await;
         return;
      }
      if tag == Hook::Look {
         sleep(LOOK_PAUSE_MS).await;
         if !STATE.with_borrow(|state| state.leaving) {
            refresh_look(&Options::load());
         }
         return;
      }
      if tag == Hook::Open {
         sleep(RELOAD_PAUSE_MS).await;
         let options = Options::load();
         if options.show_hidden && !STATE.with_borrow(|state| state.leaving) {
            open_cached(&options, (id != 0).then_some(id)).await;
         }
         return;
      }
      if tag == Hook::Settle {
         for pause in SETTLE_PAUSES_MS {
            sleep(pause).await;
            let options = Options::load();
            if options.show_hidden && !STATE.with_borrow(|state| state.leaving) {
               open_cached(&options, None).await;
            }
         }
         return;
      }
      let Some(me) = current_user().filter(|_| tag == Hook::Reload) else {
         return;
      };
      for (guild, channels) in STATE.with_borrow_mut(|state| std::mem::take(&mut state.lost)) {
         if current_user() != Some(me) {
            return;
         }
         reload(guild, me, &channels).await;
      }
   }

   fn discord_request(_tag: Hook, request: Request, _body: &Body) -> RequestVerdict {
      let Some((channel, rest)) = hidden_target(&request.path) else {
         return RequestVerdict::Keep;
      };
      if !Options::load().show_hidden {
         return RequestVerdict::Keep;
      }
      if request.method == Method::Get {
         let paging = request
            .query
            .iter()
            .any(|(key, _)| matches!(key.as_str(), "before" | "after"));
         match rest.as_str() {
            "messages" if !paging => {
               defer(Hook::Access.into(), channel);
               respond_locally(200, &lock_page(channel))
            },
            "messages" | "pins" => respond_locally(200, "[]"),
            "messages/pins" => respond_locally(200, r#"{"items":[],"has_more":false}"#),
            _ => {},
         }
      }
      RequestVerdict::Drop
   }

   fn voice_join_requested(_tag: Hook, channel: u64) -> JoinVerdict {
      if STATE.with_borrow(|state| state.shown.contains_key(&channel)) {
         defer(Hook::Page.into(), channel);
         return JoinVerdict::Drop;
      }
      JoinVerdict::Keep
   }

   fn render(tag: Hook, id: u64) -> Option<Rendered> {
      (tag == Hook::Eye && STATE.with_borrow(|state| state.shown.contains_key(&id))).then(|| {
         Rendered {
            pieces: vec![Piece {
               text:  String::new(),
               color: None,
               icons: vec![Glyph {
                  art:   GlyphArt::Svg(EYE.to_owned()),
                  color: None,
                  uri:   None,
               }],
            }],
            tint:   None,
         }
      })
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      if tag != Hook::Channel || STATE.with_borrow(|state| state.leaving) {
         return Verdict::Keep;
      }
      let options = Options::load();
      let json = payload.json();
      if let (true, Some(guild), Some(me)) = (options.show_hidden, id_of(json.get("guild_id")), current_user()) {
         open_channel(&json, guild, me, &options);
      }
      Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if STATE.with_borrow(|state| state.leaving) {
         return;
      }
      let options = Options::load();
      let json = payload.json();
      match tag {
         Hook::Ready => {
            if on_ready(&json) && options.show_hidden {
               defer(Hook::Open.into(), 0);
            }
         },
         Hook::Guild => {
            if let Some(id) = absorb_guild(&json, current_user(), Vec::new())
               && options.show_hidden
            {
               defer(Hook::Open.into(), id);
            }
         },
         Hook::Role => {
            if let (Some(guild), Some(role)) = (id_of(json.get("guild_id")), json.get("role")) {
               STATE.with_borrow_mut(|state| {
                  absorb_roles(state.guilds.entry(guild).or_default(), vec![role]);
               });
            }
         },
         Hook::RoleDelete => {
            if let (Some(guild), Some(role)) = (id_of(json.get("guild_id")), id_of(json.get("role_id"))) {
               STATE.with_borrow_mut(|state| {
                  if let Some(info) = state.guilds.get_mut(&guild) {
                     info.roles.remove(&role);
                  }
               });
            }
         },
         Hook::Member => {
            let guild = id_of(json.get("guild_id"));
            if let (Some(guild), Some(me)) = (guild, current_user())
               && member_user(&json) == Some(me)
            {
               let roles = member_roles(&json);
               STATE.with_borrow_mut(|state| state.guilds.entry(guild).or_default().mine.insert(me, roles));
            }
         },
         Hook::Channel
         | Hook::Messages
         | Hook::Reload
         | Hook::Access
         | Hook::Open
         | Hook::Settle
         | Hook::Look
         | Hook::Eye
         | Hook::Hide
         | Hook::Menu
         | Hook::TurnOn
         | Hook::TurnOff
         | Hook::Back
         | Hook::Join
         | Hook::Page
         | Hook::Watch => {},
      }
   }

   async fn account_switched(_user: u64) {
      forget_shown();
      load_closed();
      seed_from_cache().await;
      let options = Options::load();
      if options.show_hidden {
         open_cached(&options, None).await;
      } else {
         restore_all(true).await;
      }
   }

   fn menu_action_visible(tag: Hook, target: MenuTarget, id: u64) -> bool {
      let Some(guild) = guild_of(target, id) else {
         return false;
      };
      match tag {
         Hook::Hide => {
            current_user()
               .and_then(|me| original_of(me, id))
               .is_some_and(|original| kind_of(&original) != CATEGORY)
         },
         Hook::Menu => true,
         Hook::TurnOn => !Options::load().show_hidden,
         Hook::TurnOff => STATE.with_borrow(|state| state.shown.values().any(|&other| other == guild)),
         Hook::Back => Options::load().show_hidden && !closed_in(guild).is_empty(),
         _ => false,
      }
   }

   fn menu_children(tag: Hook, target: MenuTarget, id: u64) -> Vec<Choice> {
      if tag == Hook::Menu { menu_rows(guild_of(target, id)) } else { Vec::new() }
   }

   async fn menu_action(tag: Hook, child: Option<u32>, target: MenuTarget, id: u64) {
      let Some(me) = current_user() else {
         return;
      };
      match tag {
         Hook::Hide => hide_one(me, id).await,
         Hook::Back => bring_back(me, Some(id)).await,
         Hook::TurnOn => turn("showHidden", true),
         Hook::TurnOff => turn("showHidden", false),
         Hook::Menu => {
            match child.and_then(|child| usize::try_from(child).ok()).map(|at| SWITCHES.get(at)) {
               Some(Some((key, _, on))) => turn(key, !on(&Options::load())),
               Some(None) => bring_back(me, guild_of(target, id)).await,
               None => {},
            }
         },
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      if let Some(me) = current_user().filter(|_| key == SHOW_AGAIN) {
         bring_back(me, None).await;
      }
   }

   async fn stopping() {
      STATE.with_borrow_mut(|state| state.leaving = true);
      if storage::set(JUST_STOPPED, "1").is_err() {
         write(Level::Warn, "show-hidden-channels: could not note the stop");
      }
      let restored = restore_all(false).await;
      write(Level::Info, &format!("show-hidden-channels: hid {restored} channels again before stopping"));
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::ShowHidden if options.show_hidden => {
            seed_from_cache().await;
            let opened = open_cached(&options, None).await;
            if opened == 1 {
               toast("1 hidden channel is shown");
            } else {
               toast(&format!("{opened} hidden channels are shown"));
            }
         },
         OptionsKey::ShowHidden => {
            forget_shown();
            let restored = restore_all(true).await;
            if restored == 0 {
               toast("Hidden channels are hidden again");
            } else if restored == 1 {
               toast("1 hidden channel is hidden again");
            } else {
               toast(&format!("{restored} hidden channels are hidden again"));
            }
         },
         OptionsKey::MarkLocked if options.show_hidden => {
            open_cached(&options, None).await;
         },
         OptionsKey::MarkLocked => {},
         OptionsKey::GrayOut | OptionsKey::CrossedEye => refresh_look(&options),
         OptionsKey::ShowAgain => {},
      }
   }
}
