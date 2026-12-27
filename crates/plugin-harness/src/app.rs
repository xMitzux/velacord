use std::{
   env,
   fs,
   process::Command,
   thread,
   time::{
      Duration,
      SystemTime,
      UNIX_EPOCH,
   },
};

use phoenix_runtime::{
   Chosen,
   CommandOutcome,
   Decoration,
   Gesture,
   Look,
   MenuTarget,
   MountSlot,
   PageEvent,
   PageKind,
   PageNode,
   PageSpec,
   PluginState,
   Rendered,
   Tweak,
   arguments::Input,
   discord::{
      self,
      RequestAction,
   },
   gateway::SendAction,
   wasm::commands,
};
use serde::{
   Deserialize,
   Serialize,
   de::DeserializeOwned,
};

use crate::{
   discord::{
      Device,
      Discord,
      username,
   },
   recorder::{
      ACCOUNT,
      Host,
      RECORDER,
   },
   session::{
      Paths,
      Session,
      home,
   },
};

const PICKER: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(10);
const ANSWER: Duration = Duration::from_millis(100);

const AS: &str = "VELACORD_TEST_HOST";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
   Get,
   Post,
   Put,
   Patch,
   Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Api {
   DeleteMessage {
      channel: u64,
      message: u64,
   },
   SendMessage {
      channel: u64,
      content: String,
   },
   React {
      channel: u64,
      message: u64,
      emoji:   String,
      burst:   bool,
   },
   GuildSettings {
      server:            u64,
      muted:             bool,
      suppress_everyone: bool,
   },
   FavoriteGifs,
   ServerCounts,
   SuppressEmbeds {
      channel:    u64,
      message:    u64,
      suppressed: bool,
   },
   StreamPreview {
      user:    u64,
      server:  Option<u64>,
      channel: u64,
   },
   Sessions,
   Profile {
      user: u64,
   },
   Other {
      method: Method,
      path:   String,
   },
}

impl Api {
   pub(crate) fn parse(method: &str, path: &str, body: &[u8]) -> Option<Self> {
      #[derive(Deserialize)]
      struct Flags {
         flags: u64,
      }
      #[derive(Deserialize)]
      struct Notifications {
         muted:             bool,
         suppress_everyone: bool,
      }
      #[derive(Deserialize)]
      struct Sent {
         content: String,
      }

      let method = match method {
         "GET" => Method::Get,
         "POST" => Method::Post,
         "PUT" => Method::Put,
         "PATCH" => Method::Patch,
         "DELETE" => Method::Delete,
         _ => return None,
      };
      let parts = path.trim_matches('/').split('/').collect::<Vec<&str>>();
      if let (Method::Delete, ["channels", channel, "messages", message]) = (method, &parts[..])
         && let (Ok(channel), Ok(message)) = (channel.parse(), message.parse())
      {
         return Some(Self::DeleteMessage { channel, message });
      }
      if let (Method::Patch, ["channels", channel, "messages", message]) = (method, &parts[..])
         && let (Ok(channel), Ok(message)) = (channel.parse(), message.parse())
         && let Ok(edit) = serde_json::from_slice::<Flags>(body)
      {
         return Some(Self::SuppressEmbeds {
            channel,
            message,
            suppressed: edit.flags & SUPPRESS_EMBEDS != 0,
         });
      }
      if method == Method::Put
         && let [
            "channels",
            channel,
            "messages",
            message,
            "reactions",
            emoji,
            mine,
         ] = &parts[..]
         && let (Ok(channel), Ok(message)) = (channel.parse(), message.parse())
         && let Some(emoji) = unescaped(emoji)
      {
         return Some(Self::React {
            channel,
            message,
            emoji,
            burst: mine.ends_with("?type=1"),
         });
      }
      if let (Method::Post, ["channels", channel, "messages"]) = (method, &parts[..])
         && let Ok(channel) = channel.parse()
         && let Ok(sent) = serde_json::from_slice::<Sent>(body)
      {
         return Some(Self::SendMessage {
            channel,
            content: sent.content,
         });
      }
      if let (Method::Patch, ["users", "@me", "guilds", server, "settings"]) = (method, &parts[..])
         && let Ok(server) = server.parse()
         && let Ok(set) = serde_json::from_slice::<Notifications>(body)
      {
         return Some(Self::GuildSettings {
            server,
            muted: set.muted,
            suppress_everyone: set.suppress_everyone,
         });
      }
      if method == Method::Get && path.starts_with("/users/@me/guilds?with_counts=true") {
         return Some(Self::ServerCounts);
      }
      if (method, &parts[..]) == (Method::Get, &["auth", "sessions"]) {
         return Some(Self::Sessions);
      }
      if (method, &parts[..]) == (Method::Get, &["users", "@me", "settings-proto", "2"]) {
         return Some(Self::FavoriteGifs);
      }
      if let (Method::Get, ["users", user, rest]) = (method, &parts[..])
         && rest.split('?').next() == Some("profile")
         && let Ok(user) = user.parse()
      {
         return Some(Self::Profile { user });
      }
      if let (Method::Get, ["streams", stream, "preview"]) = (method, &parts[..]) {
         return Self::stream(stream);
      }
      Some(Self::Other {
         method,
         path: path.to_owned(),
      })
   }
}

impl Api {
   fn stream(key: &str) -> Option<Self> {
      let ids = key.split(':').collect::<Vec<&str>>();
      let (server, channel, user) = match ids[..] {
         ["guild", server, channel, user] => (Some(server.parse().ok()?), channel, user),
         ["call", channel, user] => (None, channel, user),
         _ => return None,
      };
      Some(Self::StreamPreview {
         user: user.parse().ok()?,
         server,
         channel: channel.parse().ok()?,
      })
   }

   pub(crate) fn answer(&self) -> Vec<u8> {
      #[derive(Serialize)]
      struct Preview {
         url: String,
      }
      #[derive(Serialize)]
      struct Profile {
         user: ProfileUser,
      }
      #[derive(Serialize)]
      struct ProfileUser {
         id:       String,
         username: &'static str,
      }

      let json = match *self {
         Self::StreamPreview { user, .. } => {
            serde_json::to_vec(&Preview {
               url: stream_frame(user),
            })
         },
         Self::Profile { user } => {
            serde_json::to_vec(&Profile {
               user: ProfileUser {
                  id:       user.to_string(),
                  username: "stranger",
               },
            })
         },
         _ => return Vec::new(),
      };
      json.expect("an answer is JSON")
   }
}

fn unescaped(text: &str) -> Option<String> {
   let mut bytes = Vec::with_capacity(text.len());
   let mut rest = text.as_bytes();
   while let [first, tail @ ..] = rest {
      if *first == b'%' {
         let (hex, after) = tail.split_at_checked(2)?;
         bytes.push(u8::from_str_radix(str::from_utf8(hex).ok()?, 16).ok()?);
         rest = after;
      } else {
         bytes.push(*first);
         rest = tail;
      }
   }
   String::from_utf8(bytes).ok()
}

fn timestamp(time: SystemTime) -> String {
   let seconds = time
      .duration_since(UNIX_EPOCH)
      .map_or(0, |since| since.as_secs());
   let days = seconds / 86_400 + 719_468;
   let (era, day_of_era) = (days / 146_097, days % 146_097);
   let year_of_era =
      (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
   let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
   let shifted = (5 * day_of_year + 2) / 153;
   let day = day_of_year - (153 * shifted + 2) / 5 + 1;
   let month = if shifted < 10 {
      shifted + 3
   } else {
      shifted - 9
   };
   let year = year_of_era + era * 400 + u64::from(month <= 2);
   let clock = seconds % 86_400;
   format!(
      "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000000+00:00",
      clock / 3600,
      clock % 3600 / 60,
      clock % 60
   )
}

const SESSION: &str = "session";

#[derive(Clone, Copy, Debug)]
pub enum Change {
   SignedIn,
   Voice {
      user:    u64,
      channel: Option<u64>,
   },
   VoiceMuted {
      user:    u64,
      channel: u64,
   },
   Streaming {
      user:    u64,
      server:  Option<u64>,
      channel: u64,
   },
   Joined {
      server: u64,
      ago:    Duration,
   },
   AgeRestricted {
      channel: u64,
   },
   Typing {
      user:    u64,
      channel: u64,
   },
   Blocked {
      user: u64,
   },
   Ignored {
      user: u64,
   },
   Forgiven {
      user: u64,
   },
}

#[derive(Serialize)]
struct VoiceState {
   #[serde(rename = "user_id")]
   user:    String,
   #[serde(rename = "channel_id")]
   channel: Option<String>,
   #[serde(rename = "session_id")]
   session: &'static str,
   #[serde(rename = "self_mute")]
   muted:   bool,
   #[serde(rename = "guild_id", skip_serializing_if = "Option::is_none")]
   server:  Option<String>,
   #[serde(rename = "self_stream")]
   streams: bool,
}

#[derive(Serialize)]
struct JoinedGuild {
   id:        String,
   joined_at: String,
   owner_id:  String,
}

#[derive(Serialize)]
struct NewChannel {
   id:   String,
   nsfw: bool,
}

#[derive(Serialize)]
struct TypingStart {
   #[serde(rename = "user_id")]
   user:    String,
   #[serde(rename = "channel_id")]
   channel: String,
}

#[derive(Serialize)]
struct Ready {
   user:       ReadyUser,
   session_id: &'static str,
}

#[derive(Serialize)]
struct ReadyUser {
   id: String,
}

#[derive(Serialize)]
struct RelationshipChange {
   id:           String,
   r#type:       u8,
   user_ignored: bool,
}

impl Change {
   fn frame(self) -> String {
      let relationship = |user: u64, kind, user_ignored| {
         serde_json::to_string(&RelationshipChange {
            id: user.to_string(),
            r#type: kind,
            user_ignored,
         })
      };
      let voice = |user: u64, channel: Option<u64>, muted| {
         serde_json::to_string(&VoiceState {
            user: user.to_string(),
            channel: channel.map(|channel| channel.to_string()),
            session: SESSION,
            muted,
            server: None,
            streams: false,
         })
      };
      let (event, data) = match self {
         Self::SignedIn => {
            let ready = Ready {
               user:       ReadyUser {
                  id: ACCOUNT.to_string(),
               },
               session_id: SESSION,
            };
            ("READY", serde_json::to_string(&ready))
         },
         Self::Voice { user, channel } => ("VOICE_STATE_UPDATE", voice(user, channel, false)),
         Self::VoiceMuted { user, channel } => {
            ("VOICE_STATE_UPDATE", voice(user, Some(channel), true))
         },
         Self::Streaming {
            user,
            server,
            channel,
         } => {
            let state = VoiceState {
               user:    user.to_string(),
               channel: Some(channel.to_string()),
               session: SESSION,
               muted:   false,
               server:  server.map(|server| server.to_string()),
               streams: true,
            };
            ("VOICE_STATE_UPDATE", serde_json::to_string(&state))
         },
         Self::Joined { server, ago } => {
            let guild = JoinedGuild {
               id:        server.to_string(),
               joined_at: timestamp(SystemTime::now() - ago),
               owner_id:  (ACCOUNT + 1).to_string(),
            };
            ("GUILD_CREATE", serde_json::to_string(&guild))
         },
         Self::AgeRestricted { channel } => {
            let channel = NewChannel {
               id:   channel.to_string(),
               nsfw: true,
            };
            ("CHANNEL_CREATE", serde_json::to_string(&channel))
         },
         Self::Typing { user, channel } => {
            let typing = TypingStart {
               user:    user.to_string(),
               channel: channel.to_string(),
            };
            ("TYPING_START", serde_json::to_string(&typing))
         },
         Self::Blocked { user } => ("RELATIONSHIP_ADD", relationship(user, 2, false)),
         Self::Ignored { user } => ("RELATIONSHIP_ADD", relationship(user, 0, true)),
         Self::Forgiven { user } => ("RELATIONSHIP_REMOVE", relationship(user, 0, false)),
      };
      let data = data.expect("a change's fields are strings, numbers and bools");
      format!(r#"{{"t":"{event}","d":{data}}}"#)
   }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Panel {
   pub title:    String,
   pub subtitle: String,
}

#[derive(Clone, Copy, Debug)]
pub enum Event {
   MessageCreate,
   MessageUpdate,
   MessageDelete,
}

impl Event {
   const fn name(self) -> &'static str {
      match self {
         Self::MessageCreate => "MESSAGE_CREATE",
         Self::MessageUpdate => "MESSAGE_UPDATE",
         Self::MessageDelete => "MESSAGE_DELETE",
      }
   }
}

const SUPPRESS_EMBEDS: u64 = 1 << 2;
const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;

#[derive(Serialize, Deserialize)]
struct Reference {
   message_id: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Mentions {
   replied_user: bool,
}

#[derive(Serialize, Deserialize)]
struct Upload {
   filename: String,
}

#[derive(Clone, Copy, Debug)]
pub enum Read {
   Quests,
   Profile { user: u64 },
   Badges { user: u64 },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Banner {
   pub title: String,
   pub body:  String,
}

#[derive(Clone, Copy, Debug)]
pub enum Routine {
   Typing,
   Analytics,
   Metrics,
}

#[derive(Serialize)]
pub struct Draft {
   content:           String,
   flags:             u64,
   #[serde(skip_serializing_if = "Option::is_none")]
   message_reference: Option<Reference>,
   #[serde(skip_serializing_if = "Option::is_none")]
   allowed_mentions:  Option<Mentions>,
   attachments:       Vec<Upload>,
}

impl Draft {
   #[must_use]
   pub fn new(content: &str) -> Self {
      Self {
         content:           content.to_owned(),
         flags:             0,
         message_reference: None,
         allowed_mentions:  None,
         attachments:       Vec::new(),
      }
   }

   #[must_use]
   pub fn replying_to(mut self, message: u64) -> Self {
      self.message_reference = Some(Reference {
         message_id: message.to_string(),
      });
      self.allowed_mentions = Some(Mentions { replied_user: true });
      self
   }

   #[must_use]
   pub fn attachment(mut self, filename: &str) -> Self {
      self.attachments.push(Upload {
         filename: filename.to_owned(),
      });
      self
   }
}

#[derive(Deserialize)]
pub struct Received {
   #[serde(default)]
   content:     String,
   #[serde(default)]
   mentions:    Vec<Mentioned>,
   #[serde(default)]
   author:      ReceivedAuthor,
   #[serde(default)]
   embeds:      Vec<ReceivedEmbed>,
   #[serde(default)]
   attachments: Vec<ReceivedFile>,
}

#[derive(Deserialize)]
struct Mentioned {
   id: String,
}

#[derive(Deserialize)]
struct ReceivedEmbed {
   title: Option<String>,
}

#[derive(Default, Deserialize)]
struct ReceivedAuthor {
   avatar_decoration_data: Option<AvatarDecoration>,
}

#[derive(Deserialize)]
struct ReceivedFile {
   filename: String,
   #[serde(default)]
   flags:    u64,
}

const IS_SPOILER: u64 = 1 << 3;

impl Received {
   #[must_use]
   pub fn mentions(&self) -> Vec<u64> {
      self
         .mentions
         .iter()
         .filter_map(|user| user.id.parse().ok())
         .collect()
   }

   #[must_use]
   pub fn titles(&self) -> Vec<&str> {
      self
         .embeds
         .iter()
         .map(|embed| embed.title.as_deref().unwrap_or_default())
         .collect()
   }

   #[must_use]
   pub const fn decorated(&self) -> bool {
      self.author.avatar_decoration_data.is_some()
   }

   #[must_use]
   pub fn spoilered(&self) -> Vec<&str> {
      self
         .attachments
         .iter()
         .filter(|file| file.flags & IS_SPOILER != 0)
         .map(|file| file.filename.as_str())
         .collect()
   }

   #[must_use]
   pub fn content(&self) -> &str {
      &self.content
   }
}

#[derive(Deserialize)]
pub struct Posted {
   content:          String,
   #[serde(default)]
   flags:            u64,
   #[serde(default)]
   allowed_mentions: Mentions,
   #[serde(default)]
   attachments:      Vec<Upload>,
}

impl Posted {
   #[must_use]
   pub fn content(&self) -> &str {
      &self.content
   }

   #[must_use]
   pub const fn silent(&self) -> bool {
      self.flags & SUPPRESS_NOTIFICATIONS != 0
   }

   #[must_use]
   pub const fn pings_reply(&self) -> bool {
      self.allowed_mentions.replied_user
   }

   #[must_use]
   pub fn attachments(&self) -> Vec<&str> {
      self
         .attachments
         .iter()
         .map(|upload| upload.filename.as_str())
         .collect()
   }
}

#[derive(Serialize)]
struct Embed {
   url:   String,
   #[serde(skip_serializing_if = "Option::is_none")]
   title: Option<String>,
}

#[derive(Serialize)]
struct File {
   id:           String,
   filename:     String,
   url:          String,
   content_type: &'static str,
}

#[derive(Serialize, Deserialize)]
struct AvatarDecoration {
   asset: String,
}

#[derive(Serialize)]
struct Author {
   id:       String,
   username: String,
   bot:      bool,
   #[serde(
      rename = "avatar_decoration_data",
      skip_serializing_if = "Option::is_none"
   )]
   frame:    Option<AvatarDecoration>,
}

#[derive(Serialize)]
pub struct Message {
   id:         String,
   channel_id: String,
   author:     Author,
   content:    String,
   #[serde(skip_serializing_if = "Option::is_none")]
   guild_id:   Option<String>,
   #[serde(skip_serializing_if = "Option::is_none")]
   nonce:      Option<String>,
   flags:      u64,
   embeds:     Vec<Embed>,
   #[serde(rename = "attachments")]
   files:      Vec<File>,
}

impl Message {
   #[must_use]
   pub fn new(id: u64) -> Self {
      Self {
         id:         id.to_string(),
         channel_id: "1".to_owned(),
         author:     Author {
            id:       (ACCOUNT + 1).to_string(),
            username: "someone".to_owned(),
            bot:      false,
            frame:    None,
         },
         content:    String::new(),
         guild_id:   None,
         nonce:      None,
         flags:      0,
         embeds:     Vec::new(),
         files:      Vec::new(),
      }
   }

   #[must_use]
   pub fn by(mut self, user: u64) -> Self {
      self.author.id = user.to_string();
      self
   }

   #[must_use]
   pub fn in_server(mut self, server: Server) -> Self {
      self.guild_id = Some(server.0.to_string());
      self
   }

   #[must_use]
   pub fn in_channel(mut self, channel: u64) -> Self {
      self.channel_id = channel.to_string();
      self
   }

   #[must_use]
   pub fn saying(mut self, content: &str) -> Self {
      content.clone_into(&mut self.content);
      self
   }

   #[must_use]
   pub fn decorated(mut self) -> Self {
      self.author.frame = Some(AvatarDecoration {
         asset: "a_sparkles".to_owned(),
      });
      self
   }

   #[must_use]
   pub fn file(mut self, filename: &str) -> Self {
      let id = self.files.len() + 1;
      let url = format!(
         "https://cdn.discordapp.com/attachments/{}/{id}/{filename}",
         self.id
      );
      let content_type = match filename.rsplit('.').next() {
         Some("png") => "image/png",
         Some("jpg" | "jpeg") => "image/jpeg",
         Some("gif") => "image/gif",
         Some("mp4") => "video/mp4",
         _ => "application/octet-stream",
      };
      self.files.push(File {
         id: id.to_string(),
         filename: filename.to_owned(),
         url,
         content_type,
      });
      self
   }

   #[must_use]
   pub fn embed(mut self) -> Self {
      self.embeds.push(Embed {
         url:   "https://example.com/".to_owned(),
         title: None,
      });
      self
   }

   #[must_use]
   pub fn video(mut self, url: &str, title: &str) -> Self {
      self.embeds.push(Embed {
         url:   url.to_owned(),
         title: Some(title.to_owned()),
      });
      self
   }

   #[must_use]
   pub fn suppressed(mut self) -> Self {
      self.flags |= SUPPRESS_EMBEDS;
      self.embeds.clear();
      self
   }

   #[must_use]
   pub fn nonce(mut self, nonce: u64) -> Self {
      self.nonce = Some(nonce.to_string());
      self
   }

   fn json(&self) -> String {
      serde_json::to_string(self).expect("a message's fields are strings and a bool")
   }
}

pub struct App {
   session: Session,
   host:    Host,
}

impl App {
   #[must_use]
   pub const fn host(&self) -> Host {
      self.host
   }

   #[must_use]
   pub const fn me(&self) -> u64 {
      ACCOUNT
   }

   pub fn reply(&self, request: Api, status: u16) {
      RECORDER.reply(request, status);
   }

   #[must_use]
   pub fn has_action(&self) -> bool {
      RECORDER.action(MenuTarget::Message).is_some()
   }

   pub fn action(&self) -> Action<'_> {
      let (id, label) = RECORDER.action(MenuTarget::Message).unwrap_or_else(|| {
         panic!(
            "no message menu row as {}, the plugin called:\n{}",
            self.host,
            self.session.trace().join("\n")
         )
      });
      Action {
         app: self,
         id,
         label,
      }
   }

   pub fn restart(&self) {
      self.session.turn(false).expect("the plugin stops");
      self.session.turn(true).expect("the plugin starts");
   }

   #[must_use]
   pub fn user_action(&self) -> UserAction<'_> {
      let (id, label) = RECORDER.action(MenuTarget::User).unwrap_or_else(|| {
         panic!(
            "no user menu row as {}, the plugin called:\n{}",
            self.host,
            self.session.trace().join("\n")
         )
      });
      UserAction {
         app: self,
         id,
         label,
      }
   }

   #[must_use]
   pub fn button(&self, slot: MountSlot) -> Button<'_> {
      let (id, label) = RECORDER.button(slot).unwrap_or_else(|| {
         panic!(
            "no button in {slot:?} as {}, the plugin called:\n{}",
            self.host,
            self.session.trace().join("\n")
         )
      });
      Button {
         app: self,
         id,
         label,
      }
   }

   #[must_use]
   pub fn server(&self) -> Server {
      Server(RECORDER.discord(Discord::add_server))
   }

   #[must_use]
   pub fn user(&self) -> User {
      User(RECORDER.discord(Discord::add_user))
   }

   pub fn sign_in(&self, device: Device) {
      RECORDER.discord(|discord| discord.sign_in(device));
   }

   pub fn language(&self, language: &str) {
      RECORDER.discord(|discord| discord.set_language(language));
   }

   #[must_use]
   pub fn presence(&self, activities: &serde_json::Value) -> serde_json::Value {
      let frame = serde_json::json!({
         "op": 3,
         "d": { "status": "online", "since": 0, "afk": false, "activities": activities },
      });
      let sent = match phoenix_runtime::gateway::observe_send(&frame.to_string()) {
         SendAction::Pass => frame,
         SendAction::Replace(frame) => serde_json::from_str(&frame).expect("the frame is JSON"),
         SendAction::Drop => serde_json::Value::Null,
      };
      self.settle();
      sent["d"]["activities"].clone()
   }

   #[must_use]
   pub fn dm(&self) -> Channel {
      Channel(RECORDER.discord(|discord| discord.add_channel(None)))
   }

   #[must_use]
   pub fn send(&self, text: &str) -> Option<String> {
      let open = RECORDER.discord(|discord| discord.open().map(|channel| channel.to_string()));
      phoenix_runtime::wasm_on_send(text.to_owned(), open.as_deref())
   }

   #[must_use]
   pub fn post(&self, mut draft: Draft) -> Option<Posted> {
      draft.content = self.send(&draft.content)?;
      let body = serde_json::to_vec(&draft).expect("a draft is JSON");
      let body = self.outgoing("messages", body)?;
      Some(serde_json::from_slice(&body).expect("the plugin leaves a message"))
   }

   fn outgoing(&self, endpoint: &str, body: Vec<u8>) -> Option<Vec<u8>> {
      let channel = RECORDER.discord(|discord| discord.open()).unwrap_or(1);
      let url = format!("https://discord.com/api/v9/channels/{channel}/{endpoint}");
      self.observed(&url, body)
   }

   fn observed(&self, url: &str, body: Vec<u8>) -> Option<Vec<u8>> {
      let action = discord::observe_request("POST", url, &[], &body);
      self.session.wait().expect("the plugin settles");
      match action {
         RequestAction::Pass => Some(body),
         RequestAction::Replace(body) => Some(body),
         RequestAction::Drop | RequestAction::Respond { .. } => None,
      }
   }

   #[must_use]
   pub fn reads<R: DeserializeOwned>(&self, read: Read, answer: &impl Serialize) -> R {
      let url = match read {
         Read::Quests => "https://discord.com/api/v9/quests/@me".to_owned(),
         Read::Profile { user } => format!("https://discord.com/api/v9/users/{user}/profile"),
         Read::Badges { user } => format!("https://discord.com/api/v9/users/{user}/badges"),
      };
      let sent = serde_json::to_vec(answer).expect("the answer is JSON");
      let got = match discord::watch_response("GET", &url) {
         Some(watched) => discord::run_response_hooks(watched, 200, sent).1,
         None => sent,
      };
      self.settle();
      serde_json::from_slice(&got).expect("the plugin leaves an answer of the same shape")
   }

   #[must_use]
   pub fn banners(&self) -> Vec<Banner> {
      RECORDER
         .banners()
         .into_iter()
         .map(|(title, body)| Banner { title, body })
         .collect()
   }

   #[must_use]
   pub fn reports(&self, report: Routine) -> bool {
      let sent = match report {
         Routine::Typing => self.outgoing("typing", Vec::new()),
         Routine::Analytics => self.observed("https://discord.com/api/v9/science", b"{}".to_vec()),
         Routine::Metrics => self.observed("https://discord.com/api/v9/metrics/v2", b"{}".to_vec()),
      };
      sent.is_some()
   }

   #[must_use]
   pub fn upload(&self, files: &[&str]) -> Vec<String> {
      #[derive(Serialize, Deserialize)]
      struct Uploads {
         files: Vec<Upload>,
      }

      let uploads = Uploads {
         files: files
            .iter()
            .map(|filename| {
               Upload {
                  filename: (*filename).to_owned(),
               }
            })
            .collect(),
      };
      let body = serde_json::to_vec(&uploads).expect("an upload is JSON");
      let body = self
         .outgoing("attachments", body)
         .expect("the upload is sent");
      serde_json::from_slice::<Uploads>(&body)
         .expect("the plugin leaves a file list")
         .files
         .into_iter()
         .map(|upload| upload.filename)
         .collect()
   }

   fn settle(&self) {
      let picking = RECORDER.picks_waiting();
      let mut waited = Duration::ZERO;
      while RECORDER.picks_waiting() && waited < PICKER {
         thread::sleep(POLL);
         waited += POLL;
      }
      if picking {
         thread::sleep(ANSWER);
      }
      self.session.wait().expect("the plugin settles");
   }

   pub fn answer(&self, path: &str, status: u16, body: &impl Serialize) {
      let body = serde_json::to_vec(body).expect("the answer is JSON");
      RECORDER.answer(path, status, body);
   }

   pub fn web(&self, url: &str, status: u16, body: &impl Serialize) {
      let body = serde_json::to_vec(body).expect("the answer is JSON");
      RECORDER.web(url, status, body);
   }

   #[must_use]
   pub fn command(&self, name: &str, typed: &str) -> CommandOutcome {
      let open = RECORDER.discord(|discord| discord.open());
      let outcome = commands::run(name, Input::Typed(typed), open)
         .unwrap_or_else(|| panic!("the plugin has no /{name}"));
      self.settle();
      outcome
   }

   #[must_use]
   pub fn tweaks(&self) -> Vec<Tweak> {
      let mut tweaks = RECORDER.tweaks();
      tweaks.sort_by_key(|tweak| format!("{tweak:?}"));
      tweaks
   }

   #[must_use]
   pub fn hidden(&self) -> Vec<String> {
      RECORDER.hidden()
   }

   #[must_use]
   pub fn looks(&self) -> Vec<Look> {
      RECORDER.looks()
   }

   #[must_use]
   pub fn page(&self) -> Page<'_> {
      let (id, spec) = RECORDER.page().unwrap_or_else(|| {
         panic!(
            "no page open as {}, the plugin called:\n{}",
            self.host,
            self.session.trace().join("\n")
         )
      });
      Page {
         app: self,
         id,
         spec,
      }
   }

   pub fn elapse(&self, time: Duration) {
      thread::sleep(time);
      self.session.wait().expect("the plugin settles");
   }

   #[must_use]
   pub fn double_tap(&self, message: &Message) -> Option<Gesture> {
      phoenix_runtime::wasm_double_tap(&message.json(), None)
   }

   pub fn pick(&self, option: u32) {
      RECORDER.pick(option);
   }

   #[must_use]
   pub fn opened(&self) -> Vec<String> {
      RECORDER.opened()
   }

   #[must_use]
   pub fn copied(&self) -> Vec<String> {
      RECORDER.copied()
   }

   #[must_use]
   pub const fn setting(&self, key: &'static str) -> Setting<'_> {
      Setting { app: self, key }
   }

   pub fn favorite_gif(&self, url: &str) {
      RECORDER.discord(|discord| discord.favorite(url));
   }

   pub fn gateway(&self, event: Event, message: &Message) {
      let frame = format!(r#"{{"t":{:?},"d":{}}}"#, event.name(), message.json());
      assert!(
         self.session.receive(&frame).expect("the plugin settles"),
         "the Discord build has no {}",
         event.name()
      );
   }

   pub fn dispatch(&self, event: &str, data: &serde_json::Value) {
      let frame = format!(r#"{{"t":{event:?},"d":{data}}}"#);
      assert!(
         self.session.receive(&frame).expect("the plugin settles"),
         "the Discord build has no {event}"
      );
   }

   pub fn change(&self, change: Change) {
      assert!(
         self
            .session
            .receive(&change.frame())
            .expect("the plugin settles"),
         "the Discord build has no event for {change:?}"
      );
   }

   #[must_use]
   pub fn panel(&self) -> Option<Panel> {
      RECORDER.panel().map(|panel| {
         Panel {
            title:    panel.title,
            subtitle: panel.subtitle,
         }
      })
   }

   #[must_use]
   pub fn receive(&self, event: Event, message: &Message) -> Option<Received> {
      let frame = format!(r#"{{"t":{:?},"d":{}}}"#, event.name(), message.json());
      while self.session.taken().is_some() {}
      self.session.receive(&frame).expect("the plugin settles");
      let taken = self.session.taken()?;
      Some(serde_json::from_str(&taken).expect("the plugin leaves a message"))
   }

   #[must_use]
   pub fn edited(&self) -> Option<Received> {
      while self.session.taken().is_some() {}
      self.change(Change::Typing {
         user:    ACCOUNT + 1,
         channel: 1,
      });
      let first = self.session.taken()?;
      self.session.taken()?;
      Some(serde_json::from_str(&first).expect("the plugin leaves a message"))
   }

   #[must_use]
   pub fn decorations(&self, spot: Decoration, id: u64) -> Vec<Rendered> {
      drop(phoenix_runtime::wasm_decorate(spot, id));
      self.session.wait().expect("the plugin settles");
      phoenix_runtime::wasm_decorate(spot, id)
   }

   #[must_use]
   pub fn requests(&self) -> Vec<Api> {
      RECORDER.requests()
   }

   #[must_use]
   pub fn toasts(&self) -> Vec<String> {
      RECORDER.toasts()
   }
}

#[derive(Clone, Copy)]
pub struct Server(u64);

impl Server {
   #[must_use]
   pub fn channel(self) -> Channel {
      Channel(RECORDER.discord(|discord| discord.add_channel(Some(self.0))))
   }

   pub fn member(self, user: User) -> Member {
      RECORDER.discord(|discord| discord.join(self.0, user.0));
      Member {
         server: self.0,
         user:   user.0,
      }
   }

   #[must_use]
   pub fn muted(self) -> Self {
      RECORDER.discord(|discord| discord.mute_server(self.0));
      self
   }

   #[must_use]
   pub fn population(self, members: u64, online: u64) -> Self {
      RECORDER.discord(|discord| discord.set_counts(self.0, members, online));
      self
   }

   #[must_use]
   pub const fn id(self) -> u64 {
      self.0
   }

   #[must_use]
   pub fn unread(self) -> bool {
      RECORDER.discord(|discord| discord.server_unread(self.0))
   }

   #[must_use]
   pub fn mentions(self) -> u32 {
      RECORDER.discord(|discord| discord.server_mentions(self.0))
   }
}

#[derive(Clone, Copy)]
pub struct User(u64);

impl User {
   #[must_use]
   pub const fn id(self) -> u64 {
      self.0
   }

   #[must_use]
   pub fn username(self) -> String {
      username(self.0)
   }

   pub fn display_name(self, name: &str) {
      RECORDER.discord(|discord| discord.show_as(self.0, name));
   }

   #[must_use]
   pub fn stream_frame(self) -> String {
      stream_frame(self.0)
   }

   pub fn befriend(self) {
      RECORDER.discord(|discord| discord.befriend(self.0));
   }

   pub fn block(self) {
      RECORDER.discord(|discord| discord.block(self.0));
   }
}

fn stream_frame(user: u64) -> String {
   format!("https://media.discordapp.net/stream-previews/{user}.jpg")
}

#[derive(Clone, Copy)]
pub struct Member {
   server: u64,
   user:   u64,
}

impl Member {
   pub fn nickname(self, nick: &str) {
      RECORDER.discord(|discord| discord.nick(self.server, self.user, nick));
   }

   pub fn time_out_until(self, until: &str) {
      RECORDER.discord(|discord| discord.time_out(self.server, self.user, until));
   }
}

#[derive(Clone, Copy)]
pub struct Channel(u64);

impl Channel {
   #[must_use]
   pub fn muted(self) -> Self {
      RECORDER.discord(|discord| discord.mute_channel(self.0));
      self
   }

   #[must_use]
   pub fn open(self) -> Self {
      RECORDER.discord(|discord| discord.open_channel(self.0));
      self
   }

   #[must_use]
   pub const fn id(self) -> u64 {
      self.0
   }

   pub fn message(self) {
      RECORDER.discord(|discord| discord.post(self.0, 0));
   }

   pub fn ping(self) {
      RECORDER.discord(|discord| discord.post(self.0, 1));
   }

   #[must_use]
   pub fn unread(self) -> bool {
      RECORDER.discord(|discord| discord.channel_unread(self.0))
   }
}

pub struct Page<'app> {
   app:  &'app App,
   id:   u64,
   spec: PageSpec,
}

impl Page<'_> {
   #[must_use]
   pub fn title(&self) -> &str {
      &self.spec.title
   }

   fn nodes(&self) -> Vec<&PageNode> {
      let mut found = Vec::new();
      let footer = self
         .spec
         .dialog
         .as_ref()
         .and_then(|dialog| dialog.footer.as_ref());
      let mut rest = footer
         .into_iter()
         .chain([&self.spec.root])
         .collect::<Vec<_>>();
      while let Some(node) = rest.pop() {
         found.push(node);
         rest.extend(node.children.iter().rev());
      }
      found
   }

   #[must_use]
   pub fn texts(&self) -> Vec<&str> {
      self
         .nodes()
         .into_iter()
         .filter_map(|node| {
            match &node.kind {
               PageKind::Text { text, .. } => Some(text.as_str()),
               _ => None,
            }
         })
         .collect()
   }

   #[must_use]
   pub fn images(&self) -> Vec<&str> {
      self
         .nodes()
         .into_iter()
         .filter_map(|node| {
            match &node.kind {
               PageKind::Image { url, .. } => Some(url.as_str()),
               _ => None,
            }
         })
         .collect()
   }

   fn buttons_with_keys(&self) -> Vec<(u32, &str)> {
      self
         .nodes()
         .into_iter()
         .filter_map(|node| {
            match &node.kind {
               PageKind::Button { label, .. } => Some((node.key, label.as_str())),
               _ => None,
            }
         })
         .collect()
   }

   #[must_use]
   pub fn buttons(&self) -> Vec<&str> {
      self
         .buttons_with_keys()
         .into_iter()
         .map(|(_, label)| label)
         .collect()
   }

   pub fn type_text(&self, input: usize, text: &str) {
      let keys = self
         .nodes()
         .into_iter()
         .filter(|node| matches!(node.kind, PageKind::Input { .. }))
         .map(|node| node.key)
         .collect::<Vec<u32>>();
      phoenix_runtime::wasm_page_event(self.id, PageEvent::Typed(keys[input], text.to_owned()));
      self.app.settle();
   }

   pub fn check(&self, label: &str, on: bool) {
      let key = self
         .nodes()
         .into_iter()
         .find(
            |node| matches!(&node.kind, PageKind::Checkbox { label: shown, .. } if shown == label),
         )
         .map(|node| node.key)
         .expect("a checkbox with that label");
      phoenix_runtime::wasm_page_event(self.id, PageEvent::Toggled(key, on));
      self.app.settle();
   }

   pub fn press(&self, button: usize) {
      let (key, _) = self.buttons_with_keys()[button];
      phoenix_runtime::wasm_page_event(self.id, PageEvent::Pressed(key));
      self.app.settle();
   }
}

pub struct Setting<'app> {
   app: &'app App,
   key: &'static str,
}

impl Setting<'_> {
   fn choose(&self, value: Chosen) {
      phoenix_runtime::set_setting(self.app.session.name(), self.key, value);
      self.app.settle();
   }

   pub fn text(&self, value: &str) {
      self.choose(Chosen::Text(value.to_owned()));
   }

   pub fn pick(&self, value: &str) {
      self.choose(Chosen::Text(value.to_owned()));
   }

   pub fn number(&self, value: f64) {
      self.choose(Chosen::Number(value));
   }

   pub fn switch(&self, on: bool) {
      self.choose(Chosen::Switch(on));
   }
}

pub struct Button<'app> {
   app:   &'app App,
   id:    u64,
   label: String,
}

impl Button<'_> {
   #[must_use]
   pub fn label(&self) -> &str {
      &self.label
   }

   pub fn press(&self) {
      phoenix_runtime::wasm_button_pressed(self.id);
      self.app.session.wait().expect("the plugin settles");
   }
}

pub struct Action<'app> {
   app:   &'app App,
   id:    u64,
   label: String,
}

impl Action<'_> {
   #[must_use]
   pub fn label(&self) -> &str {
      &self.label
   }

   #[must_use]
   pub fn shown_on(&self, message: &Message) -> bool {
      phoenix_runtime::wasm_action_asked(self.id, &message.json())
         .expect("the plugin answers whether its row shows")
   }

   pub fn press(&self, message: &Message) {
      phoenix_runtime::wasm_action_press(self.id, None, &message.json());
      self.app.settle();
   }

   pub fn press_row(&self, row: u32, message: &Message) {
      phoenix_runtime::wasm_action_press(self.id, Some(row), &message.json());
      self.app.settle();
   }
}

pub struct UserAction<'app> {
   app:   &'app App,
   id:    u64,
   label: String,
}

impl UserAction<'_> {
   #[must_use]
   pub fn label(&self) -> &str {
      &self.label
   }

   #[must_use]
   pub fn shown_on(&self, user: User) -> bool {
      phoenix_runtime::wasm_menu_asked(self.id, MenuTarget::User, user.0)
         .expect("the plugin answers whether its row shows")
   }

   pub fn press(&self, user: User) {
      phoenix_runtime::wasm_menu_press(self.id, None, MenuTarget::User, user.0);
      self.app.settle();
   }
}

pub fn run(test: &str, body: impl FnOnce(&App)) {
   let test = test.split_once("::").map_or(test, |(_, rest)| rest);
   let plugin = test
      .rsplit("::")
      .nth(1)
      .unwrap_or_default()
      .replace('_', "-");

   if let Some(host) = env::var(AS).ok().and_then(|host| host.parse::<Host>().ok()) {
      let paths = Paths::from_env(host).unwrap_or_else(|err| panic!("{err}"));
      let left_over = home();
      if left_over.exists() {
         fs::remove_dir_all(&left_over).expect("an older test leaves its folder");
      }
      let session = Session::start(&paths, host, &plugin).unwrap_or_else(|err| panic!("{err}"));
      match session.state().unwrap_or_else(|err| panic!("{err}")) {
         PluginState::Unsupported { .. } => {},
         PluginState::On => body(&App { session, host }),
         state => panic!("{plugin} did not start as {host}: {state:?}"),
      }
      return;
   }

   let this = env::current_exe().expect("the test binary has a path");
   let hosts = Paths::hosts().unwrap_or_else(|err| panic!("{err}"));
   assert!(!hosts.is_empty(), "VELACORD_EVENTS has no <host>.events");
   let failures = thread::scope(|scope| {
      hosts
         .into_iter()
         .map(|host| {
            let mut child = Command::new(&this);
            child
               .args([test, "--exact", "--nocapture", "--test-threads=1"])
               .env(AS, host.to_string());
            (host, scope.spawn(move || child.output()))
         })
         .collect::<Vec<_>>()
         .into_iter()
         .filter_map(|(host, child)| {
            let ran = child.join().ok()?.expect("the test binary starts");
            (!ran.status.success()).then(|| {
               format!(
                  "as {host}:\n{}",
                  String::from_utf8_lossy(&ran.stderr).trim_end()
               )
            })
         })
         .collect::<Vec<String>>()
   });
   assert!(failures.is_empty(), "{}", failures.join("\n"));
}
