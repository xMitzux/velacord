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
   AudioRefusal,
   NavigationRefusal,
   PresenceRefusal,
   SoundSource,
   permissions::Permission,
   wasm::{
      Guest,
      Shared,
      bindings::velacord::plugin::{
         audio::{
            self,
            AudioError,
            Sound,
            Voice,
         },
         navigation::{
            self,
            NavigationError,
         },
         presence::{
            self,
            Activity,
            ActivityKind,
            PresenceError,
         },
      },
      calls::owner,
      session::{
         detach,
         off_thread,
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

fn playable_file(path: &str) -> Result<PathBuf, AudioError> {
   let path = Path::new(path);
   if !path.is_absolute() {
      return Err(AudioError::Unreadable);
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
      return Err(AudioError::Unreadable);
   }
   let meta = std::fs::metadata(path).map_err(|_| AudioError::Unreadable)?;
   if !meta.is_file() {
      return Err(AudioError::Unreadable);
   }
   if meta.len() > SOUND_FILE_MAX {
      return Err(AudioError::TooLarge);
   }
   Ok(path.to_owned())
}

fn checked_bytes(bytes: Vec<u8>) -> Result<Vec<u8>, AudioError> {
   if bytes.len() > SOUND_BYTES_MAX {
      return Err(AudioError::TooLarge);
   }
   if sniff(&bytes).is_none() {
      return Err(AudioError::Unreadable);
   }
   Ok(bytes)
}

const fn audio_error(refusal: AudioRefusal) -> AudioError {
   match refusal {
      AudioRefusal::NotOnThisPlatform => AudioError::NotOnThisPlatform,
      AudioRefusal::Unreadable => AudioError::Unreadable,
      AudioRefusal::Busy => AudioError::Busy,
      AudioRefusal::Failed => AudioError::Failed,
   }
}

fn download(plugin: &Arc<Shared>, url: String) -> Result<Vec<u8>, AudioError> {
   let permissions = Arc::clone(&plugin.permissions);
   if !permissions.fetch(&url) {
      return Err(AudioError::Refused);
   }
   let request = crate::fetch::Request {
      url,
      method: "GET".to_owned(),
      headers: Vec::new(),
      body: None,
      follow_redirects: false,
   };
   match crate::fetch::send_within(request, |url| permissions.fetch(url)) {
      Ok(response) if (200..300).contains(&response.status) => Ok(response.body),
      Ok(response) => {
         log::warn!("[{}] sound download: HTTP {}", plugin.name, response.status);
         Err(AudioError::Unreadable)
      },
      Err(crate::fetch::FetchError::TooLarge { .. }) => Err(AudioError::TooLarge),
      Err(err) => {
         log::warn!("[{}] sound download: {err}", plugin.name);
         Err(AudioError::Failed)
      },
   }
}

pub(super) fn allowed(plugin: &Shared, permission: Permission) -> bool {
   plugin.permissions.allows(permission)
}

impl audio::Host for Guest {
   fn stop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.stop_audio(&self.plugin.name);
      }
   }
}

impl<T: Send> audio::HostWithStore<T> for HasSelf<Guest> {
   async fn play(accessor: &Accessor<T, Self>, sound: Sound, volume: u8) -> Result<(), AudioError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Audio) {
         return Err(AudioError::Refused);
      }
      let platform = crate::platform().ok_or(AudioError::NotOnThisPlatform)?;
      let volume = volume.min(100);
      let worker = Arc::clone(&plugin);
      off_thread(&plugin, move || {
         let source = match sound {
            Sound::Bytes(bytes) => SoundSource::Bytes(checked_bytes(bytes)?),
            Sound::File(path) => SoundSource::File(playable_file(&path)?),
            Sound::Url(url) => SoundSource::Bytes(checked_bytes(download(&worker, url)?)?),
         };
         platform
            .play_sound(&worker.name, source, volume)
            .map_err(audio_error)
      })
      .await
      .ok_or(AudioError::Failed)?
   }

   async fn speak(
      accessor: &Accessor<T, Self>,
      text: String,
      voice: Voice,
   ) -> Result<(), AudioError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Audio) {
         return Err(AudioError::Refused);
      }
      let platform = crate::platform().ok_or(AudioError::NotOnThisPlatform)?;
      let text = spoken(&text);
      if text.is_empty() {
         return Ok(());
      }
      let volume = voice.volume.min(100);
      let rate = voice.rate.clamp(-10, 10);
      let name = plugin.name.clone();
      off_thread(&plugin, move || {
         platform
            .speak(&name, &text, volume, rate)
            .map_err(audio_error)
      })
      .await
      .ok_or(AudioError::Failed)?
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

fn go(plugin: &Shared, link: &ChannelLink) -> Result<(), NavigationError> {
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

fn go_to(plugin: &Shared, app_link: &str) -> Result<(), NavigationError> {
   if !allowed(plugin, Permission::Navigation) {
      return Err(NavigationError::Failed);
   }
   let platform = crate::platform().ok_or(NavigationError::NotOnThisPlatform)?;
   {
      let mut last = LAST_NAVIGATION
         .lock()
         .unwrap_or_else(PoisonError::into_inner);
      if !paced(Instant::now(), &mut last) {
         return Err(NavigationError::TooFast);
      }
   }
   platform.open_in_client(app_link).map_err(|refusal| {
      match refusal {
         NavigationRefusal::NotOnThisPlatform => NavigationError::NotOnThisPlatform,
         NavigationRefusal::TooFast => NavigationError::TooFast,
         NavigationRefusal::Failed => NavigationError::Failed,
      }
   })
}

impl navigation::Host for Guest {
   fn open_channel(&mut self, guild: Option<u64>, channel: u64) -> Result<(), NavigationError> {
      if channel == 0 || guild == Some(0) {
         return Err(NavigationError::BadLink);
      }
      go(&self.plugin, &ChannelLink {
         guild,
         channel,
         message: None,
      })
   }

   fn open_message(
      &mut self,
      guild: Option<u64>,
      channel: u64,
      message: u64,
   ) -> Result<(), NavigationError> {
      if channel == 0 || message == 0 || guild == Some(0) {
         return Err(NavigationError::BadLink);
      }
      go(&self.plugin, &ChannelLink {
         guild,
         channel,
         message: Some(message),
      })
   }

   fn open_link(&mut self, link: String) -> Result<(), NavigationError> {
      if home_link(&link) {
         return go_to(&self.plugin, HOME_LINK);
      }
      let parsed = channel_link(&link).ok_or(NavigationError::BadLink)?;
      go(&self.plugin, &parsed)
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
      Json::from(match activity.kind {
         ActivityKind::Playing => 0,
         ActivityKind::Listening => 2,
         ActivityKind::Watching => 3,
         ActivityKind::Competing => 5,
      }),
   );
   for (key, value) in [("details", activity.details), ("state", activity.state)] {
      if let Some(text) = clipped(value, ACTIVITY_TEXT_MAX) {
         out.insert(key.to_owned(), Json::from(text));
      }
   }
   let mut timestamps = Map::new();
   if let Some(start) = activity.started_at.filter(|&at| at > 0) {
      timestamps.insert("start".to_owned(), Json::from(start));
   }
   if let Some(end) = activity.ends_at.filter(|&at| at > 0) {
      timestamps.insert("end".to_owned(), Json::from(end));
   }
   if !timestamps.is_empty() {
      out.insert("timestamps".to_owned(), Json::Object(timestamps));
   }
   let mut assets = Map::new();
   for (key, value) in [
      ("large_image", activity.large_image),
      ("large_text", activity.large_text),
      ("small_image", activity.small_image),
      ("small_text", activity.small_text),
   ] {
      if let Some(text) = clipped(value, ACTIVITY_TEXT_MAX * 2) {
         assets.insert(key.to_owned(), Json::from(text));
      }
   }
   if !assets.is_empty() {
      out.insert("assets".to_owned(), Json::Object(assets));
   }
   let buttons = activity
      .buttons
      .into_iter()
      .filter(|button| {
         button.url.len() <= BUTTON_URL_MAX
            && (button.url.starts_with("https://") || button.url.starts_with("http://"))
      })
      .filter_map(|button| {
         let label = clipped(Some(button.label), BUTTON_LABEL_MAX)?;
         Some(serde_json::json!({ "label": label, "url": button.url }))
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
   fn keep_first(&mut self, on: bool) {
      if allowed(&self.plugin, Permission::Presence)
         && let Some(platform) = crate::platform()
      {
         platform.keep_activity_first(&self.plugin.name, on);
      }
   }
}

impl<T: Send> presence::HostWithStore<T> for HasSelf<Guest> {
   async fn show_activity(
      accessor: &Accessor<T, Self>,
      application: u64,
      activity: Activity,
   ) -> Result<(), PresenceError> {
      let plugin = owner(accessor);
      if !allowed(&plugin, Permission::Presence) {
         return Err(PresenceError::Refused);
      }
      if application == 0 {
         return Err(PresenceError::BadApplication);
      }
      let platform = crate::platform().ok_or(PresenceError::NotOnThisPlatform)?;
      let activity = activity_json(activity);
      let name = plugin.name.clone();
      off_thread(&plugin, move || {
         platform
            .show_activity(&name, application, &activity)
            .map_err(|refusal| {
               match refusal {
                  PresenceRefusal::NotOnThisPlatform => PresenceError::NotOnThisPlatform,
                  PresenceRefusal::NoRichPresence => PresenceError::NoRichPresence,
                  PresenceRefusal::BadApplication => PresenceError::BadApplication,
                  PresenceRefusal::Refused => PresenceError::Refused,
                  PresenceRefusal::Failed => PresenceError::Failed,
               }
            })
      })
      .await
      .ok_or(PresenceError::Failed)?
   }

   async fn clear_activity(accessor: &Accessor<T, Self>) {
      let plugin = owner(accessor);
      let Some(platform) = crate::platform() else {
         return;
      };
      let name = plugin.name.clone();
      off_thread(&plugin, move || platform.clear_activity(&name)).await;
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
   use crate::wasm::bindings::velacord::plugin::presence::ActivityButton;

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
         kind:        ActivityKind::Listening,
         details:     Some("x".to_owned()),
         state:       Some("   ".to_owned()),
         started_at:  Some(1_700_000_000_000),
         ends_at:     Some(0),
         large_image: Some("cover".to_owned()),
         large_text:  None,
         small_image: None,
         small_text:  None,
         buttons:     vec![
            ActivityButton {
               label: "Open".to_owned(),
               url:   "https://example.org".to_owned(),
            },
            ActivityButton {
               label: "Bad".to_owned(),
               url:   "javascript:alert(1)".to_owned(),
            },
            ActivityButton {
               label: "Two".to_owned(),
               url:   "https://a.b".to_owned(),
            },
            ActivityButton {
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
