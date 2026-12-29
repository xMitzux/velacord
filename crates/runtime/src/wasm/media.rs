use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Arc,
      Mutex,
      PoisonError,
   },
   time::{
      Duration,
      Instant,
   },
};

use serde_json::{
   Map,
   Value as Json,
};
use wasmtime::component::{
   Accessor,
   HasSelf,
};

use crate::{
   SoundSource,
   permissions::Permission,
   wasm::{
      Guest,
      Shared,
      bindings::velacord::api::{
         presence::{
            self,
            Activity,
            Doing,
         },
         sound::{
            self,
            Clip,
            Speaker,
         },
         travel,
      },
      calls::owner,
      session::{
         aside,
         detach,
      },
      trouble::{
         Trouble,
         platform,
      },
   },
};

pub const SOUND_BYTES_MAX: usize = 8 << 20;
pub const SOUND_FILE_MAX: u64 = 32 << 20;
pub const SPOKEN_CHARS_MAX: usize = 1000;
pub const SOUND_FILE_KINDS: [&str; 3] = ["wav", "mp3", "wma"];
const NAVIGATION_GAP: Duration = Duration::from_millis(400);
const ACTIVITY_TEXT_MAX: usize = 128;
const BUTTON_LABEL_MAX: usize = 32;
const BUTTON_URL_MAX: usize = 512;
const BUTTONS_MAX: usize = 2;

static LAST_NAVIGATION: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundKind {
   Wav,
   Mp3,
}

impl SoundKind {
   #[must_use]
   pub const fn extension(self) -> &'static str {
      match self {
         Self::Wav => "wav",
         Self::Mp3 => "mp3",
      }
   }
}

#[must_use]
pub fn sniff(bytes: &[u8]) -> Option<SoundKind> {
   if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
      return Some(SoundKind::Wav);
   }
   if bytes.starts_with(b"ID3") {
      return Some(SoundKind::Mp3);
   }
   match bytes {
      [0xFF, second, ..] if second & 0xE0 == 0xE0 => Some(SoundKind::Mp3),
      _ => None,
   }
}

#[must_use]
pub fn spoken(text: &str) -> String {
   let cleaned = text
      .chars()
      .map(|c| if c.is_control() { ' ' } else { c })
      .collect::<String>();
   let mut words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
   if let Some((cut, _)) = words.char_indices().nth(SPOKEN_CHARS_MAX) {
      words.truncate(cut);
   }
   words
}

fn playable_file(path: &str) -> Result<PathBuf, Trouble> {
   let path = Path::new(path);
   if !path.is_absolute() {
      return Err(Trouble::Invalid);
   }
   let known = path
      .extension()
      .and_then(|kind| kind.to_str())
      .is_some_and(|kind| {
         SOUND_FILE_KINDS
            .iter()
            .any(|known| kind.eq_ignore_ascii_case(known))
      });
   if !known {
      return Err(Trouble::Invalid);
   }
   let meta = std::fs::metadata(path).map_err(|_| Trouble::Invalid)?;
   if !meta.is_file() {
      return Err(Trouble::Invalid);
   }
   if meta.len() > SOUND_FILE_MAX {
      return Err(Trouble::TooBig);
   }
   Ok(path.to_owned())
}

fn checked_bytes(bytes: Vec<u8>) -> Result<Vec<u8>, Trouble> {
   if bytes.len() > SOUND_BYTES_MAX {
      return Err(Trouble::TooBig);
   }
   if sniff(&bytes).is_none() {
      return Err(Trouble::Invalid);
   }
   Ok(bytes)
}

fn download(plugin: &Arc<Shared>, url: String) -> Result<Vec<u8>, Trouble> {
   let permissions = Arc::clone(&plugin.permissions);
   if !permissions.fetch(&url) {
      return Err(Trouble::NotAllowed);
   }
   let request = crate::fetch::Request {
      url,
      method: "GET".to_owned(),
      headers: Vec::new(),
      body: None,
      redirects: false,
   };
   match crate::fetch::send_checked(request, |url| permissions.fetch(url)) {
      Ok(response) if (200..300).contains(&response.status) => Ok(response.body),
      Ok(response) => {
         log::warn!("[{}] sound download: HTTP {}", plugin.name, response.status);
         Err(Trouble::Invalid)
      },
      Err(crate::fetch::FetchError::TooLarge { .. }) => Err(Trouble::TooBig),
      Err(err) => {
         log::warn!("[{}] sound download: {err}", plugin.name);
         Err(Trouble::Failed)
      },
   }
}

pub(super) fn allowed(plugin: &Shared, permission: Permission) -> bool {
   plugin.permissions.allows(permission)
}

impl sound::Host for Guest {
   fn hush(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.stop_audio(&self.plugin.name);
      }
   }
}

impl<T: Send> sound::HostWithStore<T> for HasSelf<Guest> {
   async fn play(accessor: &Accessor<T, Self>, clip: Clip, loud: u8) -> Result<(), Trouble> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Audio) {
         return Err(Trouble::NotAllowed);
      }
      let platform = platform()?;
      let volume = loud.min(100);
      let worker = Arc::clone(&plugin);
      aside(&plugin, move || {
         let source = match clip {
            Clip::Bytes(bytes) => SoundSource::Bytes(checked_bytes(bytes)?),
            Clip::File(path) => SoundSource::File(playable_file(&path)?),
            Clip::Linked(url) => SoundSource::Bytes(checked_bytes(download(&worker, url)?)?),
         };
         Ok(platform.play_sound(&worker.name, source, volume)?)
      })
      .await
      .ok_or(Trouble::Failed)?
   }

   async fn say(
      accessor: &Accessor<T, Self>,
      text: String,
      speaker: Speaker,
   ) -> Result<(), Trouble> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Audio) {
         return Err(Trouble::NotAllowed);
      }
      let platform = platform()?;
      let text = spoken(&text);
      if text.is_empty() {
         return Ok(());
      }
      let volume = speaker.loud.min(100);
      let rate = speaker.pace.clamp(-10, 10);
      let name = plugin.name.clone();
      aside(&plugin, move || {
         Ok(platform.speak(&name, &text, volume, rate)?)
      })
      .await
      .ok_or(Trouble::Failed)?
   }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ChannelLink {
   pub guild:   Option<u64>,
   pub channel: u64,
   pub message: Option<u64>,
}

impl ChannelLink {
   #[must_use]
   pub fn app_link(&self) -> String {
      let guild = self
         .guild
         .map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
      match self.message {
         Some(message) => format!("discord://-/channels/{guild}/{}/{message}", self.channel),
         None => format!("discord://-/channels/{guild}/{}", self.channel),
      }
   }
}

fn id(text: &str) -> Option<u64> {
   if text.is_empty() || text.len() > 20 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
      return None;
   }
   text.parse().ok().filter(|&id| id != 0)
}

#[must_use]
pub fn channel_link(link: &str) -> Option<ChannelLink> {
   let link = link.trim();
   let lower = link.to_ascii_lowercase();
   let rest = if let Some(rest) = lower.strip_prefix("discord://-/channels/") {
      rest
   } else {
      let rest = lower
         .strip_prefix("https://")
         .or_else(|| lower.strip_prefix("http://"))?;
      let (host, path) = rest.split_once('/')?;
      let known = ["discord.com", "discordapp.com"].iter().any(|domain| {
         host == *domain
            || ["ptb.", "canary.", "www."]
               .iter()
               .any(|sub| host.strip_prefix(sub) == Some(*domain))
      });
      if !known {
         return None;
      }
      path.strip_prefix("channels/")?
   };
   let rest = rest.split(['?', '#']).next().unwrap_or_default();
   let parts = rest.trim_end_matches('/').split('/').collect::<Vec<_>>();
   let (guild, channel, message) = match parts.as_slice() {
      [guild, channel] => (*guild, *channel, None),
      [guild, channel, message] => (*guild, *channel, Some(*message)),
      _ => return None,
   };
   let guild = if guild == "@me" {
      None
   } else {
      Some(id(guild)?)
   };
   let message = match message {
      Some(message) => Some(id(message)?),
      None => None,
   };
   Some(ChannelLink {
      guild,
      channel: id(channel)?,
      message,
   })
}

fn paced(now: Instant, last: &mut Option<Instant>) -> bool {
   if last.is_some_and(|before| now.duration_since(before) < NAVIGATION_GAP) {
      return false;
   }
   *last = Some(now);
   true
}

fn go(plugin: &Shared, link: &ChannelLink) -> Result<(), Trouble> {
   go_to(plugin, &link.app_link())
}

const HOME_LINK: &str = "discord://-/channels/@me";

fn home_link(link: &str) -> bool {
   let lower = link.trim().to_ascii_lowercase();
   let path = lower.strip_prefix("discord://-/").or_else(|| {
      let rest = lower
         .strip_prefix("https://")
         .or_else(|| lower.strip_prefix("http://"))?;
      let (host, path) = rest.split_once('/')?;
      [
         "discord.com",
         "discordapp.com",
         "ptb.discord.com",
         "canary.discord.com",
         "www.discord.com",
      ]
      .contains(&host)
      .then_some(path)
   });
   path.is_some_and(|path| {
      path
         .split(['?', '#'])
         .next()
         .unwrap_or_default()
         .trim_end_matches('/')
         == "channels/@me"
   })
}

fn go_to(plugin: &Shared, app_link: &str) -> Result<(), Trouble> {
   if !allowed(plugin, Permission::Navigation) {
      return Err(Trouble::Failed);
   }
   let platform = platform()?;
   {
      let mut last = LAST_NAVIGATION
         .lock()
         .unwrap_or_else(PoisonError::into_inner);
      if !paced(Instant::now(), &mut last) {
         return Err(Trouble::TooSoon);
      }
   }
   Ok(platform.open_in_client(app_link)?)
}

impl travel::Host for Guest {
   fn to_link(&mut self, link: String) -> Result<(), Trouble> {
      if home_link(&link) {
         return go_to(&self.plugin, HOME_LINK);
      }
      let parsed = channel_link(&link).ok_or(Trouble::Invalid)?;
      go(&self.plugin, &parsed)
   }

   fn to_channel(&mut self, guild: Option<u64>, channel: u64) -> Result<(), Trouble> {
      if channel == 0 || guild == Some(0) {
         return Err(Trouble::Invalid);
      }
      go(&self.plugin, &ChannelLink {
         guild,
         channel,
         message: None,
      })
   }

   fn to_message(&mut self, guild: Option<u64>, channel: u64, message: u64) -> Result<(), Trouble> {
      if channel == 0 || message == 0 || guild == Some(0) {
         return Err(Trouble::Invalid);
      }
      go(&self.plugin, &ChannelLink {
         guild,
         channel,
         message: Some(message),
      })
   }
}

fn clipped(text: Option<String>, max: usize) -> Option<String> {
   let text = text?;
   let text = text.trim();
   if text.is_empty() {
      return None;
   }
   let mut text = text.to_owned();
   if let Some((cut, _)) = text.char_indices().nth(max) {
      text.truncate(cut);
   }
   if text.chars().count() < 2 {
      text.push(' ');
   }
   Some(text)
}

#[must_use]
pub fn activity_json(activity: Activity) -> Json {
   let mut out = Map::new();
   out.insert(
      "type".to_owned(),
      Json::from(match activity.doing {
         Doing::Playing => 0,
         Doing::Listening => 2,
         Doing::Watching => 3,
         Doing::Competing => 5,
      }),
   );
   for (key, value) in [("details", activity.details), ("state", activity.state)] {
      if let Some(text) = clipped(value, ACTIVITY_TEXT_MAX) {
         out.insert(key.to_owned(), Json::from(text));
      }
   }
   let mut timestamps = Map::new();
   if let Some(start) = activity.since.filter(|&at| at > 0) {
      timestamps.insert("start".to_owned(), Json::from(start));
   }
   if let Some(end) = activity.until.filter(|&at| at > 0) {
      timestamps.insert("end".to_owned(), Json::from(end));
   }
   if !timestamps.is_empty() {
      out.insert("timestamps".to_owned(), Json::Object(timestamps));
   }
   let (large_image, large_text) = activity.picture.unzip();
   let (small_image, small_text) = activity.badge.unzip();
   let mut assets = Map::new();
   for (key, value) in [
      ("large_image", large_image),
      ("large_text", large_text.flatten()),
      ("small_image", small_image),
      ("small_text", small_text.flatten()),
   ] {
      if let Some(text) = clipped(value, ACTIVITY_TEXT_MAX * 2) {
         assets.insert(key.to_owned(), Json::from(text));
      }
   }
   if !assets.is_empty() {
      out.insert("assets".to_owned(), Json::Object(assets));
   }
   let buttons = activity
      .links
      .into_iter()
      .filter(|link| {
         link.url.len() <= BUTTON_URL_MAX
            && (link.url.starts_with("https://") || link.url.starts_with("http://"))
      })
      .filter_map(|link| {
         let label = clipped(Some(link.label), BUTTON_LABEL_MAX)?;
         Some(serde_json::json!({ "label": label, "url": link.url }))
      })
      .take(BUTTONS_MAX)
      .collect::<Vec<_>>();
   if !buttons.is_empty() {
      out.insert("buttons".to_owned(), Json::Array(buttons));
   }
   out.insert("instance".to_owned(), Json::Bool(false));
   Json::Object(out)
}

impl presence::Host for Guest {
   fn stay_on_top(&mut self, on: bool) {
      if allowed(&self.plugin, Permission::Presence)
         && let Some(platform) = crate::platform()
      {
         platform.keep_activity_first(&self.plugin.name, on);
      }
   }
}

impl<T: Send> presence::HostWithStore<T> for HasSelf<Guest> {
   async fn show(
      accessor: &Accessor<T, Self>,
      app: u64,
      activity: Activity,
   ) -> Result<(), Trouble> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Presence) {
         return Err(Trouble::NotAllowed);
      }
      if app == 0 {
         return Err(Trouble::Invalid);
      }
      let platform = platform()?;
      let activity = activity_json(activity);
      let name = plugin.name.clone();
      aside(&plugin, move || {
         Ok(platform.show_activity(&name, app, &activity)?)
      })
      .await
      .ok_or(Trouble::Failed)?
   }

   async fn clear(accessor: &Accessor<T, Self>) {
      let plugin = owner(accessor);
      let Some(platform) = crate::platform() else {
         return;
      };
      let name = plugin.name.clone();
      aside(&plugin, move || platform.clear_activity(&name)).await;
   }
}

pub(crate) fn plugin_stopped(plugin: &str) {
   let Some(platform) = crate::platform() else {
      return;
   };
   let plugin = plugin.to_owned();
   detach(move || {
      platform.stop_audio(&plugin);
      platform.stop_recording(&plugin);
      platform.clear_activity(&plugin);
      platform.plugin_stopped(&plugin);
   });
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::api::presence::Link;

   #[test]
   fn sniffs_wav_and_mp3_only() {
      assert_eq!(sniff(b"RIFF\0\0\0\0WAVEfmt "), Some(SoundKind::Wav));
      assert_eq!(sniff(b"ID3\x04\0\0"), Some(SoundKind::Mp3));
      assert_eq!(sniff(&[0xFF, 0xFB, 0x90, 0x00]), Some(SoundKind::Mp3));
      assert_eq!(sniff(b"OggS\0\x02"), None);
      assert_eq!(sniff(b"MZ\x90\0"), None);
      assert_eq!(sniff(b""), None);
   }

   #[test]
   fn spoken_text_is_one_clean_line() {
      assert_eq!(spoken("  hi\n\tthere\u{7}  you "), "hi there you");
      assert_eq!(spoken(&"a".repeat(5000)).chars().count(), SPOKEN_CHARS_MAX);
      assert_eq!(spoken("   "), "");
   }

   #[test]
   fn reads_channel_and_message_links() {
      assert_eq!(
         channel_link("https://discord.com/channels/1/2/3"),
         Some(ChannelLink {
            guild:   Some(1),
            channel: 2,
            message: Some(3),
         })
      );
      assert_eq!(
         channel_link("https://canary.discord.com/channels/@me/22/"),
         Some(ChannelLink {
            guild:   None,
            channel: 22,
            message: None,
         })
      );
      assert_eq!(
         channel_link("discord://-/channels/5/6?x=1"),
         Some(ChannelLink {
            guild:   Some(5),
            channel: 6,
            message: None,
         })
      );
      assert_eq!(
         channel_link("https://discord.com.evil.org/channels/1/2"),
         None
      );
      assert_eq!(channel_link("https://discord.com/channels/1"), None);
      assert_eq!(channel_link("https://discord.com/channels/1/2/3/4"), None);
      assert_eq!(channel_link("https://discord.com/channels/a/2"), None);
      assert_eq!(channel_link("https://discord.com/channels/0/2"), None);
      assert_eq!(channel_link("discord://-/users/1"), None);
      assert_eq!(channel_link("file:///C:/x"), None);
   }

   #[test]
   fn app_links_use_me_for_direct_messages() {
      let dm = ChannelLink {
         guild:   None,
         channel: 9,
         message: Some(10),
      };
      assert_eq!(dm.app_link(), "discord://-/channels/@me/9/10");
      let server = ChannelLink {
         guild:   Some(1),
         channel: 2,
         message: None,
      };
      assert_eq!(server.app_link(), "discord://-/channels/1/2");
   }

   #[test]
   fn navigation_waits_between_jumps() {
      let start = Instant::now();
      let mut last = None;
      assert!(paced(start, &mut last));
      assert!(!paced(start + Duration::from_millis(100), &mut last));
      assert!(paced(start + NAVIGATION_GAP, &mut last));
   }

   #[test]
   fn activity_json_drops_what_discord_refuses() {
      let json = activity_json(Activity {
         doing:   Doing::Listening,
         state:   Some("   ".to_owned()),
         details: Some("x".to_owned()),
         since:   Some(1_700_000_000_000),
         until:   Some(0),
         picture: Some(("cover".to_owned(), None)),
         badge:   None,
         links:   vec![
            Link {
               label: "Open".to_owned(),
               url:   "https://example.org".to_owned(),
            },
            Link {
               label: "Bad".to_owned(),
               url:   "javascript:alert(1)".to_owned(),
            },
            Link {
               label: "Two".to_owned(),
               url:   "https://a.b".to_owned(),
            },
            Link {
               label: "Three".to_owned(),
               url:   "https://c.d".to_owned(),
            },
         ],
      });
      assert_eq!(json["type"], 2);
      assert_eq!(json["details"], "x ");
      assert!(json.get("state").is_none());
      assert_eq!(json["timestamps"]["start"], 1_700_000_000_000_u64);
      assert!(json["timestamps"].get("end").is_none());
      assert_eq!(json["assets"]["large_image"], "cover");
      assert_eq!(json["buttons"].as_array().map(Vec::len), Some(2));
      assert_eq!(json["buttons"][1]["label"], "Two");
   }
}
