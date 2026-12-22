mod catalog;
mod codes;
mod files;
mod kit;
mod menus;
mod page;
mod profile;
mod video;

use std::{
   borrow::Cow,
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
   ops::Range,
};

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   messages_handler,
   rewrite_handler,
   ui_handler::Event as UiEvent,
};
use velacord::plugin::{
   commands::{
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      Suggestion,
      declare_command,
   },
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern as PathPattern,
      Request,
      Response,
      Route,
      get,
   },
   discord_write::{
      Write,
      WriteMethod,
      intercept_requests,
      intercept_responses,
      send,
   },
   entities::{
      Body,
      Message,
      StickerFormat,
      StickerItem,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
      running_on,
      sleep,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   messages::{
      PickHook,
      SendHook,
      hook_emoji_picks,
      hook_send,
      hook_sticker_picks,
   },
   regex::{
      Found,
      Pattern,
      PatternFlags,
   },
   rewrite::{
      enqueue,
      intercept,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::{
      Icon,
      Place,
      Platform,
   },
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      PickedEmoji,
      add_menu_action,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event,
};

#[derive(Clone, Copy, velacord_sdk::Choice)]
enum EmojiSize {
   #[choice(value = "48", label = "48")]
   Px48,
   #[choice(value = "32", label = "32")]
   Px32,
   #[choice(value = "64", label = "64")]
   Px64,
   #[choice(value = "96", label = "96")]
   Px96,
   #[choice(value = "128", label = "128")]
   Px128,
   #[choice(value = "160", label = "160")]
   Px160,
}

#[derive(Clone, Copy, velacord_sdk::Choice)]
enum StickerSize {
   #[choice(value = "160", label = "160")]
   Px160,
   #[choice(value = "80", label = "80")]
   Px80,
   #[choice(value = "320", label = "320")]
   Px320,
   #[choice(value = "512", label = "512")]
   Px512,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum SendAs {
   #[choice(value = "link", label = "Link")]
   Link,
   #[choice(value = "file", label = "Image file")]
   File,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Sharpen {
   #[choice(value = "off", label = "Off")]
   Off,
   #[choice(value = "any", label = "On, any graphics card")]
   AnyCard,
   #[choice(value = "nvidia", label = "On, NVIDIA RTX")]
   Nvidia,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "enableStreamQualityBypass",
      title = "Unlock Nitro stream quality",
      description = "Allow streaming in 1080p, 1440p, Source, and 60 FPS without Nitro",
      default = true,
      tweak = UnlockStreamQuality
   )]
   #[expect(
      dead_code,
      reason = "the host holds the stream unlock while the switch is on"
   )]
   stream_quality:       bool,
   #[setting(
      key = "streamHeight",
      title = "Your stream's height",
      description = "In pixels, for example 900 or 1440. 0 keeps what you pick in Discord. New \
                     numbers count from your next stream on at the latest",
      default = 0.0
   )]
   stream_height:        f64,
   #[setting(
      key = "streamRate",
      title = "Your stream's FPS",
      description = "From 5 to 144. 0 keeps what you pick in Discord",
      default = 0.0
   )]
   stream_rate:          f64,
   #[setting(
      key = "streamMegabits",
      title = "Your stream's highest bitrate",
      description = "In Mbit/s, from 0.5 to 50. 0 keeps Discord's limit of 3.5 or 9. Your upload \
                     has to be faster than this",
      default = 0.0
   )]
   stream_megabits:      f64,
   #[setting(
      key = "sharpenStreams",
      title = "Sharpen other people's streams",
      description = "Makes a stream sharper when you watch it bigger than it was sent. Only you \
                     see it. NVIDIA RTX needs RTX Video Enhancement turned on in the NVIDIA app",
      default = Sharpen::Off
   )]
   sharpen:              Sharpen,
   #[setting(
      key = "chooseCameraBackground",
      title = "Choose your camera background",
      description = "Choose a picture here. Then open Discord's Voice & Video settings and pick \
                     any video background without a play symbol, your picture shows up instead. \
                     It stays on this PC, people in the call see it in your video"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   choose_camera:        (),
   #[setting(
      key = "removeCameraBackground",
      title = "Remove your camera background",
      description = "Deletes the picture, Discord's own backgrounds look normal again"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   remove_camera:        (),
   #[setting(
      key = "enableAppearanceBypass",
      title = "Unlock Nitro themes and app icons",
      description = "Allow Nitro color themes and app icons in Settings, Appearance, on this \
                     device",
      default = true
   )]
   appearance:           bool,
   #[setting(
      key = "sendAs",
      title = "Send emojis and stickers as",
      description = "An image file also works where links show no picture, but sending takes a \
                     moment longer",
      default = SendAs::Link
   )]
   send_as:              SendAs,
   #[setting(key = "emojiSize", title = "Emoji size", default = EmojiSize::Px48)]
   emoji_size:           EmojiSize,
   #[setting(
      key = "useHyperLinks",
      title = "Hide links behind the name",
      description = "Send [name](link) instead of the bare link",
      default = true
   )]
   use_hyper_links:      bool,
   #[setting(
      key = "hyperLinkText",
      title = "Link text",
      description = "{{NAME}} is replaced with the emoji or sticker name",
      default = "{{NAME}}"
   )]
   hyper_link_text:      String,
   #[setting(key = "stickerSize", title = "Sticker size", default = StickerSize::Px160)]
   sticker_size:         StickerSize,
   #[setting(
      key = "renderFakeEmojis",
      title = "Render fake emojis",
      description = "Display fake Nitro emoji links as real custom emojis",
      default = true
   )]
   render_fake_emojis:   bool,
   #[setting(
      key = "renderFakeStickers",
      title = "Render fake stickers",
      description = "Display fake Nitro sticker links as real stickers",
      default = true
   )]
   render_fake_stickers: bool,
   #[setting(
      key = "renderFakeGifs",
      title = "Render fake GIFs",
      description = "Display hyperlinked GIFs as clean native GIF embeds",
      default = true
   )]
   render_fake_gifs:     bool,
   #[setting(
      key = "renderOwnMessages",
      title = "Include your own messages",
      description = "Also render fake emojis, stickers, and GIFs in your own messages",
      default = true
   )]
   render_own_messages:  bool,
   #[setting(
      key = "renderFakeProfiles",
      title = "Show profile extras",
      description = "Show the colors, effects, frames, avatar decorations, nameplates and name \
                     styles that people hid in their bio or pronouns",
      default = true
   )]
   profile_extras:       bool,
   #[setting(
      key = "showPictures",
      title = "Show custom avatars and banners",
      description = "Also show the avatars and banners people hid in their bio. They load from \
                     Imgur, which sees your IP address",
      default = false
   )]
   pictures:             bool,
   #[setting(
      key = "openProfileExtras",
      title = "Choose your profile extras",
      description = "Pick colors, a name style, a decoration, a nameplate, an effect, a frame, an \
                     avatar and a banner, and save them in your bio"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   open_extras:          (),
   #[setting(
      key = "forceFake",
      title = "Always spoof emojis",
      description = "Send external and animated emojis as links even when you have Nitro (useful \
                     when external emojis are blocked)",
      default = false
   )]
   force_fake:           bool,
}

impl Options {
   const fn rendering(&self) -> bool {
      self.render_fake_emojis || self.render_fake_stickers || self.render_fake_gifs
   }

   fn linked(&self, name: &str, url: String) -> String {
      if !self.use_hyper_links {
         return url;
      }
      let mut out = String::from("[");
      out.push_str(&self.hyper_link_text.replace("{{NAME}}", name));
      out.push_str("](");
      out.push_str(&url);
      out.push(')');
      out
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hook {
   Message,
   GuildCreate,
   ChannelCreate,
   EmojisUpdate,
   StickersUpdate,
   Ready,
   UserUpdate,
   ReadySupplemental,
   Reload,
   Tier,
   Sticker,
   Perks,
   SettingsProto,
   SettingsPush,
   Profile,
   Members,
   Outbox,
   Sound,
   HideExtras,
   ShowExtras,
   OwnAccount,
   OwnHeight,
   OwnRate,
   OwnBitrate,
   SharpenRow,
   PickCamera,
   ForgetCamera,
   OpenExtras,
   SendAsRow,
   Page(u32),
}

const PLAIN_HOOKS: [Hook; 29] = [
   Hook::Message,
   Hook::GuildCreate,
   Hook::ChannelCreate,
   Hook::EmojisUpdate,
   Hook::StickersUpdate,
   Hook::Ready,
   Hook::UserUpdate,
   Hook::ReadySupplemental,
   Hook::Reload,
   Hook::Tier,
   Hook::Sticker,
   Hook::Perks,
   Hook::SettingsProto,
   Hook::SettingsPush,
   Hook::Profile,
   Hook::Members,
   Hook::Outbox,
   Hook::Sound,
   Hook::HideExtras,
   Hook::ShowExtras,
   Hook::OwnAccount,
   Hook::OwnHeight,
   Hook::OwnRate,
   Hook::OwnBitrate,
   Hook::SharpenRow,
   Hook::PickCamera,
   Hook::ForgetCamera,
   Hook::OpenExtras,
   Hook::SendAsRow,
];
const PAGE_TAGS: u32 = 1000;

impl From<Hook> for u32 {
   fn from(hook: Hook) -> Self {
      if let Hook::Page(number) = hook {
         return PAGE_TAGS + number;
      }
      (0..)
         .zip(PLAIN_HOOKS)
         .find(|&(_, known)| known == hook)
         .map_or(Self::MAX, |(tag, _)| tag)
   }
}

impl TryFrom<u32> for Hook {
   type Error = u32;

   fn try_from(tag: u32) -> Result<Self, u32> {
      if tag >= PAGE_TAGS {
         return Ok(Self::Page(tag - PAGE_TAGS));
      }
      usize::try_from(tag)
         .ok()
         .and_then(|at| PLAIN_HOOKS.get(at).copied())
         .ok_or(tag)
   }
}

const EXTRAS_KEY: &str = "openProfileExtras";
const CAMERA_KEY: &str = "chooseCameraBackground";
const NO_CAMERA_KEY: &str = "removeCameraBackground";
const SETTLE_MS: u64 = 300_000;
const RELOAD_GAP_MS: u64 = 15_000;
const PARSE_CHUNK: usize = 10;
const TRANSFORMED_LIMIT: usize = 2048;

#[derive(velacord_sdk::FromJson)]
struct RawEmoji {
   id:        Option<u64>,
   name:      Option<String>,
   animated:  Option<bool>,
   available: Option<bool>,
}

#[derive(velacord_sdk::FromJson)]
struct RawSticker {
   id:          Option<u64>,
   name:        Option<String>,
   format_type: Option<u8>,
   available:   Option<bool>,
}

#[derive(velacord_sdk::FromJson)]
struct Ided {
   id: Option<u64>,
}

#[derive(velacord_sdk::FromJson)]
struct Guild {
   id:       Option<u64>,
   guild_id: Option<u64>,
   #[json(default)]
   emojis:   Vec<RawEmoji>,
   #[json(default)]
   stickers: Vec<RawSticker>,
   #[json(default)]
   channels: Vec<Ided>,
}

#[derive(velacord_sdk::FromJson)]
struct Account {
   id:           Option<u64>,
   premium_type: Option<u64>,
}

#[derive(velacord_sdk::FromJson)]
struct Ready {
   user: Option<Account>,
}

#[derive(velacord_sdk::ToJson)]
struct Outgoing {
   content: String,
}

struct Emoji {
   id:        u64,
   name:      String,
   animated:  bool,
   available: bool,
   guild:     u64,
}

struct Sticker {
   name:      String,
   format:    StickerFormat,
   available: bool,
   guild:     u64,
}

#[derive(Default)]
struct State {
   emojis:           HashMap<u64, Emoji>,
   by_name:          HashMap<String, Vec<u64>>,
   stickers:         HashMap<u64, Sticker>,
   channel_guild:    HashMap<u64, u64>,
   picked:           HashMap<String, u64>,
   transformed:      HashMap<u64, Vec<u64>>,
   transformed_by:   VecDeque<u64>,
   premium:          Option<u64>,
   real_premium:     Option<(u64, u64)>,
   user:             Option<u64>,
   settle_by:        u64,
   loaded_guilds:    Option<usize>,
   loaded_at:        u64,
   growing:          bool,
   fetching_me:      bool,
   base_user:        Option<(u64, String)>,
   pending_stickers: HashMap<u64, u64>,
}

impl State {
   fn add_emojis(&mut self, guild: u64, list: &[RawEmoji]) {
      for raw in list {
         let (Some(id), Some(name)) = (raw.id, raw.name.as_deref()) else {
            continue;
         };
         if name.is_empty() {
            continue;
         }

         let previous = self.emojis.get(&id).map(|known| known.name.as_str());
         if previous != Some(name) {
            if let Some(stale) = previous
               && let Some(ids) = self.by_name.get_mut(stale)
            {
               ids.retain(|&known| known != id);
               if ids.is_empty() {
                  self.by_name.remove(stale);
               }
            }
            self.by_name.entry(name.to_owned()).or_default().push(id);
         }

         self.emojis.insert(id, Emoji {
            id,
            name: name.to_owned(),
            animated: raw.animated.unwrap_or(false),
            available: raw.available != Some(false),
            guild,
         });
      }
   }

   fn add_stickers(&mut self, guild: u64, list: &[RawSticker]) {
      for raw in list {
         let (Some(id), Some(name), Some(format)) = (
            raw.id,
            raw.name.as_deref(),
            raw.format_type.and_then(sticker_format),
         ) else {
            continue;
         };
         if name.is_empty() {
            continue;
         }
         self.stickers.insert(id, Sticker {
            name: name.to_owned(),
            format,
            available: raw.available != Some(false),
            guild,
         });
      }
   }

   fn add_guild(&mut self, guild: u64, blob: &Guild) {
      self.add_emojis(guild, &blob.emojis);
      self.add_stickers(guild, &blob.stickers);
   }

   fn guild_of(&self, place: &Place) -> Option<u64> {
      place
         .channel
         .and_then(|channel| self.channel_guild.get(&channel).copied())
         .or(place.guild)
   }

   fn usable(&self, emoji: &Emoji, guild: Option<u64>, options: &Options) -> bool {
      emoji.available
         && ((!options.force_fake && self.premium.unwrap_or(1) > 0)
            || (!emoji.animated && Some(emoji.guild) == guild))
   }

   fn usable_sticker(&self, sticker: &Sticker, guild: Option<u64>) -> bool {
      sticker.available && (self.premium.unwrap_or(1) > 0 || Some(sticker.guild) == guild)
   }

   fn remember(&mut self, message: u64, ids: Vec<u64>) {
      if self.transformed.insert(message, ids).is_none() {
         self.transformed_by.push_back(message);
      }
      if self.transformed.len() > TRANSFORMED_LIMIT
         && let Some(oldest) = self.transformed_by.pop_front()
      {
         self.transformed.remove(&oldest);
      }
   }
}

struct Patterns {
   mention:      Pattern,
   code:         Pattern,
   emoji_link:   Pattern,
   sticker_link: Pattern,
   asset:        Pattern,
   gif_link:     Pattern,
   gif_url:      Pattern,
}

impl Patterns {
   fn parse() -> Result<Self, String> {
      let global = PatternFlags::GLOBAL;
      let links = PatternFlags::GLOBAL | PatternFlags::IGNORE_CASE;
      Ok(Self {
         mention:      Pattern::parse(r"(?<!\\)<a?:(\w+):(\d+)>|(?<![\\<]):(\w+):(?!\d)", global)?,
         code:         Pattern::parse(r"```[\s\S]*?```|`[^`\n]+`", global)?,
         emoji_link:   Pattern::parse(&cdn_links("emojis", "png|jpe?g|webp|gif"), links)?,
         sticker_link: Pattern::parse(&cdn_links("stickers", "png|webp|gif|apng|json"), links)?,
         asset:        Pattern::parse(
            r"/(?:emojis|stickers)/(\d{15,22})\.(\w+)",
            PatternFlags::IGNORE_CASE,
         )?,
         gif_link:     Pattern::parse(r"\[([^\]\n]*)\]\((https?://[^\s)<>]+)\)", global)?,
         gif_url:      Pattern::parse(
            r"^https?://(?:(?:www\.)?(?:tenor\.com/view/|giphy\.com/gifs/|klipy\.com/gifs/)|(?:media\d*|c|i)\.tenor\.com/|(?:media\d*|i)\.giphy\.com/|static\.klipy\.com/|[^\s?#]+\.gif(?:[?#]|$))",
            PatternFlags::IGNORE_CASE,
         )?,
      })
   }

   fn asset(&self, url: &str) -> Option<(u64, String)> {
      let hit = self.asset.find(url).into_iter().next()?;
      let id = group(url, &hit, 1)?.parse().ok()?;
      Some((id, group(url, &hit, 2)?.to_ascii_lowercase()))
   }

   fn gif(&self, url: &str) -> bool {
      !self.gif_url.find(url).is_empty()
   }
}

fn cdn_links(path: &str, extensions: &str) -> String {
   let mut url = String::from(r"https?://(?:cdn\.discordapp\.com|media\.discordapp\.net)/");
   url.push_str(path);
   url.push_str(r"/\d{15,22}\.(?:");
   url.push_str(extensions);
   url.push_str(r")(?:[?#][^\s)<>]*)?");
   let mut source = String::from(r"\[([^\]\n]*)\]\((");
   source.push_str(&url);
   source.push_str(r")\)|(?<![<(\[])(");
   source.push_str(&url);
   source.push(')');
   source
}

struct Live {
   patterns:      Patterns,
   _hooks:        Vec<Subscription>,
   _interceptors: Vec<Interceptor>,
   _sound:        Option<Command>,
   _person:       [Option<Action>; 2],
   _send:         SendHook,
   _picks:        [PickHook; 2],
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
   static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

const fn sticker_format(number: u8) -> Option<StickerFormat> {
   match number {
      1 => Some(StickerFormat::Png),
      2 => Some(StickerFormat::Apng),
      3 => Some(StickerFormat::Lottie),
      4 => Some(StickerFormat::Gif),
      _ => None,
   }
}

fn group<'a>(text: &'a str, hit: &Found, index: usize) -> Option<&'a str> {
   let span = (*hit.groups.get(index - 1)?)?;
   text.get(span.start as usize..span.end as usize)
}

fn replace_found(
   pattern: &Pattern,
   text: &str,
   mut each: impl FnMut(&str, &Found) -> Option<String>,
) -> String {
   let mut out = String::with_capacity(text.len());
   let mut last = 0;
   for hit in pattern.find(text) {
      let (start, end) = (hit.whole.start as usize, hit.whole.end as usize);
      let (Some(before), Some(replacement)) = (text.get(last..start), each(text, &hit)) else {
         continue;
      };
      out.push_str(before);
      out.push_str(&replacement);
      last = end;
   }
   out.push_str(text.get(last..).unwrap_or_default());
   out
}

fn outside_code(code: &Pattern, text: &str, mut each: impl FnMut(&str) -> String) -> String {
   let mut out = String::with_capacity(text.len());
   let mut last = 0;
   for hit in code.find(text) {
      let (start, end) = (hit.whole.start as usize, hit.whole.end as usize);
      let (Some(before), Some(block)) = (text.get(last..start), text.get(start..end)) else {
         continue;
      };
      out.push_str(&each(before));
      out.push_str(block);
      last = end;
   }
   out.push_str(&each(text.get(last..).unwrap_or_default()));
   out
}

fn tidy(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   let mut run = String::new();
   for character in text.chars() {
      if matches!(character, ' ' | '\t') {
         run.push(character);
         continue;
      }
      out.push_str(if run.chars().count() > 1 { " " } else { &run });
      run.clear();
      out.push(character);
   }
   out.push_str(if run.chars().count() > 1 { " " } else { &run });
   out.trim().to_owned()
}

fn encode_component(text: &str, out: &mut String) {
   const HEX: &[u8; 16] = b"0123456789ABCDEF";
   for byte in text.bytes() {
      if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
         out.push(char::from(byte));
      } else {
         out.push('%');
         out.push(char::from(HEX[usize::from(byte >> 4)]));
         out.push(char::from(HEX[usize::from(byte & 15)]));
      }
   }
}

fn decode_component(text: &str) -> String {
   let bytes = text.as_bytes();
   let mut out = Vec::with_capacity(bytes.len());
   let mut at = 0;
   while at < bytes.len() {
      match bytes[at] {
         b'%' => {
            let Some(byte) = text
               .get(at + 1..at + 3)
               .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            else {
               return text.to_owned();
            };
            out.push(byte);
            at += 3;
         },
         b'+' => {
            out.push(b' ');
            at += 1;
         },
         byte => {
            out.push(byte);
            at += 1;
         },
      }
   }
   String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

fn query_param(url: &str, key: &str) -> Option<String> {
   let (_, query) = url.split_once('?')?;
   let query = query.split('#').next().unwrap_or_default();
   query
      .split('&')
      .filter(|part| !part.is_empty())
      .filter_map(|part| {
         let (name, value) = part.split_once('=').unwrap_or((part, ""));
         decode_component(name)
            .eq_ignore_ascii_case(key)
            .then(|| decode_component(value))
      })
      .next_back()
}

fn emoji_name(raw: &str) -> Option<String> {
   let cleaned = raw
      .trim_matches(':')
      .chars()
      .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
      .take(32)
      .collect::<String>();
   (cleaned.len() >= 2).then_some(cleaned)
}

const fn invisible(character: char) -> bool {
   matches!(
      character,
      '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{2800}' | '\u{FEFF}'
   )
}

fn sticker_name(raw: &str) -> Option<String> {
   let cleaned = raw
      .chars()
      .filter(|character| !invisible(*character))
      .collect::<String>();
   let name = cleaned.trim().chars().take(32).collect::<String>();
   (!name.is_empty()).then_some(name)
}

fn blank_label(label: &str) -> bool {
   label.chars().all(|character| {
      character.is_whitespace() || invisible(character) || matches!(character, '.' | '_' | '-')
   })
}

fn whitespace_at(character: Option<char>) -> bool {
   character.is_some_and(char::is_whitespace)
}

fn emoji_link(emoji: &Emoji, options: &Options) -> String {
   let mut url = String::from("https://cdn.discordapp.com/emojis/");
   url.push_str(&emoji.id.to_string());
   url.push_str(if emoji.animated {
      ".gif?size="
   } else {
      ".webp?size="
   });
   url.push_str(options.emoji_size.as_str());
   url.push_str("&name=");
   encode_component(&emoji.name, &mut url);
   url.push_str("&lossless=true");
   options.linked(&emoji.name, url)
}

fn sticker_link(id: u64, sticker: &Sticker, options: &Options) -> String {
   let mut url = String::from("https://media.discordapp.net/stickers/");
   url.push_str(&id.to_string());
   url.push_str(if matches!(sticker.format, StickerFormat::Gif) {
      ".gif?size="
   } else {
      ".png?size="
   });
   url.push_str(options.sticker_size.as_str());
   url.push_str("&name=");
   encode_component(&sticker.name, &mut url);
   options.linked(&sticker.name, url)
}

fn emoji_picture(emoji: &Emoji, options: &Options) -> files::Picture {
   let ending = if emoji.animated { "gif" } else { "png" };
   files::Picture {
      url:  format!(
         "https://cdn.discordapp.com/emojis/{}.{ending}?size={}",
         emoji.id,
         options.emoji_size.as_str()
      ),
      name: format!("{}.{ending}", files::safe_name(&emoji.name)),
   }
}

fn sticker_picture(id: u64, sticker: &Sticker, options: &Options) -> files::Picture {
   let ending = if matches!(sticker.format, StickerFormat::Gif) {
      "gif"
   } else {
      "png"
   };
   files::Picture {
      url:  format!(
         "https://media.discordapp.net/stickers/{id}.{ending}?size={}",
         options.sticker_size.as_str()
      ),
      name: format!("{}.{ending}", files::safe_name(&sticker.name)),
   }
}

fn link_emojis(text: &str, guild: Option<u64>, resolved: bool) -> Option<String> {
   swap_emojis(text, guild, resolved, |emoji, options, gap| {
      let mut out = String::from(if gap.0 { " " } else { "" });
      out.push_str(&emoji_link(emoji, options));
      out.push_str(if gap.1 { " " } else { "" });
      out
   })
}

fn cut_emojis(text: &str, guild: Option<u64>) -> Option<(String, Vec<files::Picture>)> {
   let mut pictures = Vec::new();
   let cut = swap_emojis(text, guild, true, |emoji, options, _| {
      let picture = emoji_picture(emoji, options);
      if !pictures.contains(&picture) {
         pictures.push(picture);
      }
      files::GAP.to_string()
   })?;
   Some((files::close_gaps(&cut), pictures))
}

fn send_as_files(
   channel: u64,
   guild: Option<u64>,
   content: &str,
   body: &Body,
   attached: usize,
) -> bool {
   let Some((text, pictures)) = cut_emojis(content, guild) else {
      return false;
   };
   if pictures.is_empty() || pictures.len() + attached > files::MOST_FILES {
      return false;
   }
   let (Some(json), Some(linked)) = (body.text(), link_emojis(content, guild, true)) else {
      return false;
   };
   let Some(job) = files::queue(files::Job {
      channel,
      json,
      text,
      linked,
      pictures,
   }) else {
      return false;
   };
   defer(Hook::Outbox.into(), job);
   true
}

fn swap_emojis(
   text: &str,
   guild: Option<u64>,
   resolved: bool,
   mut swap: impl FnMut(&Emoji, &Options, (bool, bool)) -> String,
) -> Option<String> {
   let options = Options::load();
   let rewritten = LIVE.with_borrow(|live| {
      let patterns = &live.as_ref()?.patterns;
      STATE.with_borrow(|state| {
         let mut linked = None;
         let out = replace_found(&patterns.mention, text, |whole, hit| {
            let emoji = if let Some(id) = group(whole, hit, 2) {
               let emoji = state.emojis.get(&id.parse().ok()?)?;
               if state.usable(emoji, guild, &options) {
                  return None;
               }
               emoji
            } else {
               let name = group(whole, hit, 3)?;
               let candidates = match state.picked.get(name) {
                  Some(id) => vec![*id],
                  None if resolved => state.by_name.get(name).cloned().unwrap_or_default(),
                  None => return None,
               };
               let emojis = candidates
                  .iter()
                  .filter_map(|id| state.emojis.get(id))
                  .collect::<Vec<_>>();
               if emojis
                  .iter()
                  .any(|emoji| state.usable(emoji, guild, &options))
               {
                  return None;
               }
               emojis.into_iter().find(|emoji| emoji.available)?
            };
            let (start, end) = (hit.whole.start as usize, hit.whole.end as usize);
            let before = start > 0
               && linked != Some(start)
               && !whitespace_at(whole.get(..start)?.chars().next_back());
            let after = end < whole.len() && !whitespace_at(whole.get(end..)?.chars().next());
            linked = Some(end);
            Some(swap(emoji, &options, (before, after)))
         });
         Some(out)
      })
   })?;
   (rewritten != text).then_some(rewritten)
}

struct Render<'a> {
   options:  &'a Options,
   patterns: &'a Patterns,
   state:    &'a mut State,
   me:       Option<u64>,
}

impl Render<'_> {
   fn message(&mut self, message: &Message) {
      self.single(message);
      if let Some(referenced) = message.referenced() {
         self.message(&referenced);
      }
      for snapshot in message.snapshots() {
         self.message(&snapshot);
      }
   }

   fn single(&mut self, message: &Message) {
      if !self.options.render_own_messages
         && self.me.is_some()
         && message.author().and_then(|author| author.id()) == self.me
      {
         return;
      }
      let Some(content) = message.content() else {
         if let Some(id) = message.id()
            && let Some(ids) = self.state.transformed.get(&id)
         {
            self.strip_embeds(message, ids);
         }
         return;
      };
      if !content.contains("http") {
         return;
      }

      let (mut ids, mut found) = (Vec::new(), Vec::new());
      let rendered = self.content(&content, &mut ids, &mut found);
      if rendered != content {
         let _ = message.set_content(&rendered);
      }

      if !found.is_empty() {
         let mut items = message.sticker_items();
         let existing = items.len();
         for item in found {
            if !items.iter().any(|kept| kept.id == item.id) {
               items.push(item);
            }
         }
         if items.len() > existing {
            let _ = message.set_sticker_items(&items);
         }
      }
      if !ids.is_empty() {
         self.strip_embeds(message, &ids);
         if let Some(id) = message.id() {
            self.state.remember(id, ids);
         }
      }
   }

   fn strip_embeds(&self, message: &Message, ids: &[u64]) {
      let fake = |url: Option<String>| {
         url.and_then(|url| self.patterns.asset(&url))
            .is_some_and(|(id, _)| ids.contains(&id))
      };
      let indices = (0u32..)
         .zip(message.embeds())
         .filter(|(_, embed)| {
            fake(embed.url())
               || fake(embed.image().and_then(|media| media.url()))
               || fake(embed.thumbnail().and_then(|media| media.url()))
         })
         .map(|(index, _)| index)
         .collect::<Vec<_>>();
      if !indices.is_empty() {
         let _ = message.remove_embeds(&indices);
      }
   }

   fn content(&self, content: &str, ids: &mut Vec<u64>, found: &mut Vec<StickerItem>) -> String {
      let (options, patterns) = (self.options, self.patterns);
      let mut text = outside_code(&patterns.code, content, |part| {
         if !part.contains("http") {
            return part.to_owned();
         }
         let mut out = Cow::Borrowed(part);
         if options.render_fake_emojis {
            out = Cow::Owned(replace_found(&patterns.emoji_link, &out, |whole, hit| {
               self.emoji_token(whole, hit, ids)
            }));
         }
         if options.render_fake_stickers {
            out = Cow::Owned(replace_found(&patterns.sticker_link, &out, |whole, hit| {
               self.sticker_item(whole, hit, ids, found)
            }));
         }
         out.into_owned()
      });
      if !found.is_empty() {
         text = tidy(&text);
      }

      if options.render_fake_gifs && text.contains("](") {
         let trimmed = text.trim();
         if let Some(hit) = patterns.gif_link.find(trimmed).first()
            && hit.whole.start == 0
            && hit.whole.end as usize == trimmed.len()
            && let Some(url) = group(trimmed, hit, 2)
            && patterns.gif(url)
         {
            return url.to_owned();
         }
         let unwrapped = outside_code(&patterns.code, &text, |part| {
            replace_found(&patterns.gif_link, part, |whole, hit| {
               let (label, url) = (group(whole, hit, 1)?, group(whole, hit, 2)?);
               (patterns.gif(url) && blank_label(label)).then(String::new)
            })
         });
         if unwrapped != text {
            text = tidy(&unwrapped);
         }
      }
      text
   }

   fn emoji_token(&self, whole: &str, hit: &Found, ids: &mut Vec<u64>) -> Option<String> {
      let label = group(whole, hit, 1);
      let url = group(whole, hit, 2).or_else(|| group(whole, hit, 3))?;
      let (id, extension) = self.patterns.asset(url)?;
      let known = self.state.emojis.get(&id);
      let flag = query_param(url, "animated").map(|flag| flag.to_ascii_lowercase());
      let animated = extension == "gif"
         || matches!(flag.as_deref(), Some("true" | "1"))
         || (flag.as_deref() != Some("false") && known.is_some_and(|emoji| emoji.animated));
      if !ids.contains(&id) {
         ids.push(id);
      }
      let name = query_param(url, "name")
         .and_then(|name| emoji_name(&name))
         .or_else(|| known.map(|emoji| emoji.name.clone()))
         .or_else(|| label.and_then(emoji_name))
         .unwrap_or_else(|| "emoji".to_owned());
      let mut token = String::from(if animated { "<a:" } else { "<:" });
      token.push_str(&name);
      token.push(':');
      token.push_str(&id.to_string());
      token.push('>');
      Some(token)
   }

   fn sticker_item(
      &self,
      whole: &str,
      hit: &Found,
      ids: &mut Vec<u64>,
      found: &mut Vec<StickerItem>,
   ) -> Option<String> {
      let label = group(whole, hit, 1);
      let url = group(whole, hit, 2).or_else(|| group(whole, hit, 3))?;
      let (id, extension) = self.patterns.asset(url)?;
      if !ids.contains(&id) {
         ids.push(id);
      }
      if found.iter().any(|item| item.id == id) {
         return Some(String::new());
      }
      let known = self.state.stickers.get(&id);
      let name = known
         .map(|sticker| sticker.name.clone())
         .or_else(|| query_param(url, "name").and_then(|name| sticker_name(&name)))
         .or_else(|| label.and_then(sticker_name))
         .unwrap_or_else(|| "Sticker".to_owned());
      let format = known.map_or_else(
         || {
            match extension.as_str() {
               "gif" => StickerFormat::Gif,
               "json" => StickerFormat::Lottie,
               "apng" => StickerFormat::Apng,
               _ if query_param(url, "animated")
                  .is_some_and(|flag| flag.eq_ignore_ascii_case("true")) =>
               {
                  StickerFormat::Apng
               },
               _ => StickerFormat::Png,
            }
         },
         |sticker| sticker.format,
      );
      found.push(StickerItem { id, name, format });
      Some(String::new())
   }
}

fn render(message: &Message) {
   let options = Options::load();
   if !options.rendering() {
      return;
   }
   let me = current_user();
   LIVE.with_borrow(|live| {
      let Some(live) = live else {
         return;
      };
      STATE.with_borrow_mut(|state| {
         Render {
            options: &options,
            patterns: &live.patterns,
            state,
            me,
         }
         .message(message);
      });
   });
}

fn refresh() {
   let at = now();
   let due = STATE.with_borrow_mut(|state| {
      let due = (state.growing || at < state.settle_by)
         && at.saturating_sub(state.loaded_at) > RELOAD_GAP_MS;
      if due {
         state.loaded_at = at;
      }
      due
   });
   if due {
      defer(Hook::Reload.into(), 0);
   }
}

fn cell_text(cell: &Cell) -> Option<&str> {
   match cell {
      Cell::Text(text) => Some(text),
      Cell::Blob(bytes) => std::str::from_utf8(bytes).ok(),
      _ => None,
   }
}

fn unpad(cell: &Cell) -> Option<u64> {
   cell_text(cell)?.parse().ok()
}

async fn load_cached_assets<T: FromJson>(query: &str, add: fn(&mut State, u64, &[T])) {
   let Ok(rows) = sql(query.to_owned(), Vec::new()).await else {
      return;
   };
   for chunk in rows.rows.chunks(PARSE_CHUNK) {
      STATE.with_borrow_mut(|state| {
         for row in chunk {
            if let [key, value] = row.as_slice()
               && let Some(guild) = unpad(key)
               && let Some(list) = cell_text(value).and_then(Vec::<T>::parse)
            {
               add(state, guild, &list);
            }
         }
      });
      sleep(0).await;
   }
}

async fn load() {
   let query = "SELECT k AS g, json_extract(CAST(v AS TEXT), '$.emojis') AS e, \
                json_extract(CAST(v AS TEXT), '$.stickers') AS s FROM guilds";
   let guilds = match sql(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         for chunk in rows.rows.chunks(PARSE_CHUNK) {
            STATE.with_borrow_mut(|state| {
               for row in chunk {
                  let [key, emojis, stickers] = row.as_slice() else {
                     continue;
                  };
                  let Some(guild) = unpad(key) else {
                     continue;
                  };
                  if let Some(text) = cell_text(emojis)
                     && let Some(list) = Vec::<RawEmoji>::parse(text)
                  {
                     state.add_emojis(guild, &list);
                  }
                  if let Some(text) = cell_text(stickers)
                     && let Some(list) = Vec::<RawSticker>::parse(text)
                  {
                     state.add_stickers(guild, &list);
                  }
               }
            });
            sleep(0).await;
         }
         rows.rows.len()
      },
      Err(_) => {
         let query = "SELECT k AS g, CAST(v AS TEXT) AS v FROM guilds";
         let rows = sql(query.to_owned(), Vec::new())
            .await
            .map(|rows| rows.rows)
            .unwrap_or_default();
         for chunk in rows.chunks(PARSE_CHUNK) {
            STATE.with_borrow_mut(|state| {
               for row in chunk {
                  if let [key, value] = row.as_slice()
                     && let Some(guild) = unpad(key)
                     && let Some(text) = cell_text(value)
                     && let Some(blob) = Guild::parse(text)
                  {
                     state.add_guild(guild, &blob);
                  }
               }
            });
            sleep(0).await;
         }
         rows.len()
      },
   };
   load_cached_assets("SELECT k, CAST(v AS TEXT) FROM guild_emojis", State::add_emojis).await;
   load_cached_assets("SELECT k, CAST(v AS TEXT) FROM guild_stickers", State::add_stickers).await;

   let growing = STATE.with_borrow_mut(|state| {
      state.growing = state.loaded_guilds.is_none_or(|loaded| guilds > loaded);
      state.loaded_guilds = Some(guilds);
      state.growing
   });

   for table in ["channel_stubs", "channels"] {
      let mut query =
         String::from("SELECT substr(k, 1, 20) AS g, group_concat(substr(k, 22)) AS c FROM ");
      query.push_str(table);
      query.push_str(" WHERE k NOT LIKE '00000000000000000000:%' GROUP BY 1");
      let Ok(rows) = sql(query, Vec::new()).await else {
         continue;
      };
      STATE.with_borrow_mut(|state| {
         for row in &rows.rows {
            let [key, channels] = row.as_slice() else {
               continue;
            };
            let (Some(guild), Some(channels)) = (unpad(key), cell_text(channels)) else {
               continue;
            };
            for channel in channels.split(',').filter_map(|id| id.parse().ok()) {
               state.channel_guild.insert(channel, guild);
            }
         }
      });
   }

   if growing {
      let line = STATE.with_borrow(|state| {
         format!(
            "{} emojis, {} stickers in {guilds} servers, {} channels",
            state.emojis.len(),
            state.stickers.len(),
            state.channel_guild.len(),
         )
      });
      write(Level::Info, &line);
   }
}

fn is_mobile() -> bool {
   matches!(running_on(), Platform::Android | Platform::Ios)
}

fn apply_user(account: &Account) {
   let Some(user) = account.id else {
      return;
   };
   if current_user().is_some_and(|front| front != user) {
      return;
   }
   let switched = STATE.with_borrow_mut(|state| {
      let switched = state.user.is_some_and(|previous| previous != user);
      let real_premium = state
         .real_premium
         .filter(|&(id, _)| id == user)
         .map(|(_, tier)| tier);
      state.premium = match real_premium.or(account.premium_type) {
         Some(tier) => Some(tier),
         None if switched => Some(0),
         None => state.premium.or(Some(0)),
      };
      state.user = Some(user);
      if switched {
         let base_user = state.base_user.take().filter(|&(id, _)| id == user);
         *state = State {
            premium: state.premium,
            real_premium: real_premium.map(|tier| (user, tier)),
            user: state.user,
            settle_by: now() + SETTLE_MS,
            loaded_at: now(),
            growing: true,
            base_user,
            ..State::default()
         };
      }
      switched
   });
   if switched {
      defer(Hook::Reload.into(), 0);
   }
}

async fn fetch_me(force: bool) {
   let skip = STATE.with_borrow_mut(|state| {
      let skip = state.fetching_me || (!force && state.premium.is_some());
      state.fetching_me = true;
      skip
   });
   if skip {
      return;
   }
   let account = get("/users/@me".to_owned())
      .await
      .ok()
      .filter(|response| (200..300).contains(&response.status))
      .and_then(|response| Account::parse(&response.body));
   match account {
      Some(account) => {
         STATE.with_borrow_mut(|state| {
            if let Some(id) = account.id {
               state.real_premium = Some((id, account.premium_type.unwrap_or(0)));
            }
            state.fetching_me = false;
         });
         apply_user(&account);
      },
      None => STATE.with_borrow_mut(|state| state.fetching_me = false),
   }
}

async fn read_tier() {
   let query = "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me'";
   match sql(query.to_owned(), Vec::new()).await {
      Ok(rows) => {
         let account = rows
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(cell_text)
            .inspect(|&text| remember_cached_user(text))
            .and_then(Account::parse);
         match account {
            Some(account) => {
               let mobile = is_mobile();
               let known_real = account.id.is_some_and(|id| {
                  STATE.with_borrow(|state| {
                     state.real_premium.is_some_and(|(known, _)| known == id)
                  })
               });
               if mobile && account.premium_type == Some(2) && !known_real {
                  if let Some(id) = account.id {
                     STATE.with_borrow_mut(|state| {
                        if state.user.is_none() {
                           state.user = Some(id);
                        }
                     });
                  }
                  fetch_me(true).await;
                  return;
               }
               if mobile
                  && !known_real
                  && let Some(id) = account.id
               {
                  let real = account.premium_type.unwrap_or(0);
                  STATE.with_borrow_mut(|state| state.real_premium = Some((id, real)));
               }
               apply_user(&account);
            },
            None => fetch_me(false).await,
         }
      },
      Err(err) => {
         write(Level::Warn, &format!("reading the account: {err}"));
         fetch_me(false).await;
      },
   }
}

async fn send_sticker(id: u64) {
   let options = Options::load();
   let Some((channel, name, link, picture)) = STATE.with_borrow_mut(|state| {
      let channel = state.pending_stickers.remove(&id)?;
      let sticker = state.stickers.get(&id)?;
      Some((
         channel,
         sticker.name.clone(),
         sticker_link(id, sticker, &options),
         sticker_picture(id, sticker, &options),
      ))
   }) else {
      return;
   };
   if options.send_as == SendAs::File {
      match files::send_one(channel, picture).await {
         Ok(()) => return,
         Err(why) => write(Level::Info, &format!("sending {name} as a link: {why}")),
      }
   }
   let body = Outgoing { content: link }.to_json();
   let request = Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{channel}/messages"),
      body:   Some(body),
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => {},
      Ok(response) => {
         toast(&format!(
            "Couldn't send {name}: Discord answered {}",
            response.status
         ));
      },
      Err(err) => {
         write(
            Level::Warn,
            &format!("sending sticker {id}: {}", err.name()),
         )
      },
   }
}

const APPEARANCE_PERKS: [u32; 2] = [17, 27];
const APPEARANCE_FIELD: u64 = 13;
const CLIENT_THEME_FIELD: u64 = 3;
const SETTINGS_PROTO: &str = "/users/@me/settings-proto/1";
const MAX_SAFE: u64 = (1 << 53) - 1;

fn theme_key(user: Option<u64>) -> String {
   let mut key = String::from("clientThemeSettings:");
   if let Some(user) = user {
      key.push_str(&user.to_string());
   }
   key
}

fn grant_perks(user: &Value) -> bool {
   let Some(perks) = user.get("perks") else {
      return false;
   };
   let Some(words) = perks
      .get("active_perks_bitmask")
      .filter(|words| words.kind() == Kind::Array)
   else {
      return false;
   };
   let items = words.items();
   let mut first = items.first().map_or(Some(0), Value::unsigned);
   let config = perks.get("config_by_perk");
   let mut changed = false;
   let mut grew = false;
   for perk in APPEARANCE_PERKS {
      let bit = 1 << perk;
      if let Some(word) = first
         && word & bit == 0
         && word + bit <= MAX_SAFE
      {
         first = Some(word + bit);
         grew = true;
      }
      if config
         .as_ref()
         .is_some_and(|config| config.remove(&perk.to_string()))
      {
         changed = true;
      }
   }
   if grew && let Some(word) = first {
      let rest = items.iter().skip(1).map(Value::to_text);
      let list = std::iter::once(word.to_string())
         .chain(rest)
         .collect::<Vec<_>>();
      changed |= perks.set("active_perks_bitmask", &format!("[{}]", list.join(",")));
   }
   changed
}

fn revoke_perks(user: &Value) {
   let Some(perks) = user.get("perks") else {
      return;
   };
   let Some(words) = perks.get("active_perks_bitmask") else {
      return;
   };
   let items = words.items();
   let Some(first) = items.first().and_then(Value::unsigned) else {
      return;
   };
   let mask = APPEARANCE_PERKS.iter().fold(0, |mask, perk| mask | 1 << perk);
   let rest = items.iter().skip(1).map(Value::to_text);
   let list = std::iter::once((first & !mask).to_string())
      .chain(rest)
      .collect::<Vec<_>>();
   perks.set("active_perks_bitmask", &format!("[{}]", list.join(",")));
}

fn patch_user(user: &Value, options: &Options) {
   let id = user.get("id").and_then(|id| id.unsigned());
   let mobile = is_mobile();
   if mobile && let Some(id) = id {
      let real = user
         .get("premium_type")
         .and_then(|premium| premium.unsigned())
         .unwrap_or(0);
      STATE.with_borrow_mut(|state| state.real_premium = Some((id, real)));
   }
   if let Some(id) = id
      && user.get("perks").is_some()
   {
      let text = user.to_text();
      STATE.with_borrow_mut(|state| state.base_user = Some((id, text)));
   }
   if options.profile_extras && !profile::dress_own(user) {
      defer(Hook::Perks.into(), 0);
   }
   if options.appearance {
      if mobile {
         set_tier(user, NITRO);
      }
      grant_perks(user);
   }
}

const NITRO: u64 = 2;

fn set_tier(user: &Value, tier: u64) {
   user.set("premium_type", &tier.to_string());
   if tier == 0 {
      user.remove("premium_tier");
   } else {
      user.set("premium_tier", &tier.to_string());
   }
}

fn remember_cached_user(text: &str) {
   let Some(user) = Value::parse(text) else {
      return;
   };
   let Some(id) = user.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if user.get("perks").is_none() {
      return;
   }
   STATE.with_borrow_mut(|state| {
      if state.base_user.is_none() {
         state.base_user = Some((id, text.to_owned()));
      }
   });
}

async fn sync_own(appearance: bool, extras: bool) {
   if STATE.with_borrow(|state| state.base_user.is_none()) {
      if !appearance && !extras {
         return;
      }
      read_tier().await;
   }
   let (base, real) = STATE.with_borrow(|state| {
      let base = state.base_user.clone();
      let real = base
         .as_ref()
         .and_then(|&(id, _)| state.real_premium.filter(|&(known, _)| known == id))
         .map(|(_, tier)| tier);
      (base, real)
   });
   let Some((_, text)) = base else {
      return;
   };
   let Some(user) = Value::parse(&text) else {
      return;
   };
   let mobile = is_mobile();
   if appearance {
      if mobile {
         set_tier(&user, NITRO);
      }
      grant_perks(&user);
   } else {
      if mobile && let Some(real) = real {
         set_tier(&user, real);
      }
      let tier = if mobile { real } else { STATE.with_borrow(|state| state.premium) };
      if tier == Some(0) {
         revoke_perks(&user);
      }
   }
   if extras {
      profile::dress_own_fully(&user).await;
   }
   if let Err(err) = enqueue(Event::UserUpdate.name(), &user.to_text()) {
      write(Level::Warn, &format!("syncing your account: {}", err.name()));
   }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn to_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let word = chunk.iter().enumerate().fold(0u32, |word, (at, &byte)| {
         word | u32::from(byte) << (16 - 8 * at)
      });
      for at in 0..4 {
         if at <= chunk.len() {
            out.push(char::from(BASE64[(word >> (18 - 6 * at)) as usize & 63]));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn from_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() / 4 * 3);
   let mut word = 0u32;
   let mut bits = 0;
   for &byte in text.as_bytes().iter().take_while(|&&byte| byte != b'=') {
      let value = BASE64.iter().position(|&known| known == byte)?;
      word = word << 6 | u32::try_from(value).ok()?;
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from(word >> bits & 0xFF).ok()?);
      }
   }
   Some(out)
}

struct Field {
   number: u64,
   start:  usize,
   end:    usize,
   data:   Option<Range<usize>>,
}

fn varint(bytes: &[u8], at: &mut usize) -> Result<u64, &'static str> {
   let mut value = 0u64;
   for shift in (0..64).step_by(7) {
      let byte = *bytes.get(*at).ok_or("truncated varint")?;
      *at += 1;
      value |= u64::from(byte & 0x7F) << shift;
      if byte < 0x80 {
         return Ok(value);
      }
   }
   Err("overlong varint")
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
   while value > 0x7F {
      out.push(u8::try_from(value & 0x7F).unwrap_or_default() | 0x80);
      value >>= 7;
   }
   out.push(u8::try_from(value).unwrap_or_default());
}

fn parse_proto(bytes: &[u8]) -> Result<Vec<Field>, &'static str> {
   let mut fields = Vec::new();
   let mut at = 0;
   while at < bytes.len() {
      let start = at;
      let tag = varint(bytes, &mut at)?;
      let mut data = None;
      match tag % 8 {
         0 => {
            varint(bytes, &mut at)?;
         },
         1 => at += 8,
         5 => at += 4,
         2 => {
            let len = usize::try_from(varint(bytes, &mut at)?).map_err(|_| "field too long")?;
            data = Some(at..at.saturating_add(len));
            at = at.saturating_add(len);
         },
         _ => return Err("unsupported wire type"),
      }
      if at > bytes.len() {
         return Err("truncated field");
      }
      fields.push(Field {
         number: tag / 8,
         start,
         end: at,
         data,
      });
   }
   Ok(fields)
}

fn length_delimited(out: &mut Vec<u8>, field: u64, data: &[u8]) {
   put_varint(out, field * 8 + 2);
   put_varint(out, data.len() as u64);
   out.extend_from_slice(data);
}

fn appearance_of(proto: &[u8]) -> Result<Option<Field>, &'static str> {
   Ok(parse_proto(proto)?
      .into_iter()
      .find(|field| field.number == APPEARANCE_FIELD && field.data.is_some()))
}

fn remember_theme(settings: &str, key: &str) -> Result<(), &'static str> {
   let proto = from_base64(settings).ok_or("settings are not base64")?;
   let Some(range) = appearance_of(&proto)?.and_then(|field| field.data) else {
      return Ok(());
   };
   let appearance = &proto[range];
   let inner = parse_proto(appearance)?;
   let theme = inner
      .iter()
      .find(|field| field.number == CLIENT_THEME_FIELD && field.data.is_some());
   match theme
      .and_then(|field| field.data.clone())
      .filter(|data| !data.is_empty())
   {
      Some(data) => {
         let saved = format!("\"{}\"", to_base64(&appearance[data]));
         storage::set(key, &saved).map_err(|_| "storage refused the theme")?;
      },
      None if theme.is_some() || inner.iter().any(|field| field.number == 1) => {
         storage::delete(key);
      },
      None => {},
   }
   Ok(())
}

fn restore_theme(settings: &str, key: &str) -> Result<Option<String>, &'static str> {
   let Some(saved) = storage::get(key)
      .and_then(|json| Value::parse(&json)?.text())
      .and_then(|text| from_base64(&text))
   else {
      return Ok(None);
   };
   let proto = from_base64(settings).ok_or("settings are not base64")?;
   let appearance = appearance_of(&proto)?;
   let data = appearance
      .as_ref()
      .and_then(|field| field.data.clone())
      .map_or(&[][..], |range| &proto[range]);
   let old = parse_proto(data)?
      .into_iter()
      .find(|field| field.number == CLIENT_THEME_FIELD);
   if old
      .as_ref()
      .and_then(|field| field.data.as_ref())
      .is_some_and(|range| !range.is_empty())
   {
      return Ok(None);
   }
   let mut inner = match &old {
      Some(field) => [&data[..field.start], &data[field.end..]].concat(),
      None => data.to_vec(),
   };
   length_delimited(&mut inner, CLIENT_THEME_FIELD, &saved);
   let mut out = Vec::with_capacity(proto.len() + saved.len() + 8);
   match &appearance {
      Some(field) => {
         out.extend_from_slice(&proto[..field.start]);
         length_delimited(&mut out, APPEARANCE_FIELD, &inner);
         out.extend_from_slice(&proto[field.end..]);
      },
      None => {
         out.extend_from_slice(&proto);
         length_delimited(&mut out, APPEARANCE_FIELD, &inner);
      },
   }
   Ok(Some(to_base64(&out)))
}

fn without_theme(settings: &str) -> Result<Option<String>, &'static str> {
   let proto = from_base64(settings).ok_or("settings are not base64")?;
   let mut out = Vec::with_capacity(proto.len());
   let mut stripped = false;
   for field in parse_proto(&proto)? {
      let appearance = field
         .data
         .clone()
         .filter(|_| field.number == APPEARANCE_FIELD)
         .map(|range| &proto[range]);
      let Some(appearance) = appearance else {
         out.extend_from_slice(&proto[field.start..field.end]);
         continue;
      };
      let mut inner = Vec::with_capacity(appearance.len());
      for part in parse_proto(appearance)? {
         if part.number == CLIENT_THEME_FIELD {
            stripped = true;
         } else {
            inner.extend_from_slice(&appearance[part.start..part.end]);
         }
      }
      length_delimited(&mut out, APPEARANCE_FIELD, &inner);
   }
   Ok(stripped.then(|| to_base64(&out)))
}

fn keep_theme_here(body: &Body) -> RequestVerdict {
   let Some(json) = body.json() else {
      return RequestVerdict::Keep;
   };
   let Some(settings) = json.get("settings").and_then(|settings| settings.text()) else {
      return RequestVerdict::Keep;
   };
   let (user, premium) = STATE.with_borrow(|state| (state.user, state.premium));
   if Options::load().appearance
      && let Err(err) = remember_theme(&settings, &theme_key(user))
   {
      write(Level::Warn, &format!("reading the sent theme: {err}"));
   }
   if premium == Some(NITRO) {
      return RequestVerdict::Keep;
   }
   match without_theme(&settings) {
      Ok(Some(stripped)) => {
         json.set("settings", &format!("\"{stripped}\""));
      },
      Ok(None) => {},
      Err(err) => write(Level::Warn, &format!("keeping the theme on this device: {err}")),
   }
   RequestVerdict::Keep
}

fn restore_pushed_theme(update: &Value) {
   if !Options::load().appearance {
      return;
   }
   let Some(settings) = update
      .get("settings")
      .filter(|settings| settings.get("type").and_then(|kind| kind.unsigned()) == Some(1))
   else {
      return;
   };
   let Some(proto) = settings.get("proto").and_then(|proto| proto.text()) else {
      return;
   };
   let key = theme_key(STATE.with_borrow(|state| state.user));
   match restore_theme(&proto, &key) {
      Ok(Some(restored)) => {
         settings.set("proto", &format!("\"{restored}\""));
      },
      Ok(None) => {},
      Err(err) => write(Level::Warn, &format!("restoring the pushed theme: {err}")),
   }
}

fn restore_received_theme(body: &Body) {
   if !Options::load().appearance {
      return;
   }
   let Some(json) = body.json() else {
      return;
   };
   let Some(settings) = json.get("settings").and_then(|settings| settings.text()) else {
      return;
   };
   let key = theme_key(STATE.with_borrow(|state| state.user));
   match restore_theme(&settings, &key) {
      Ok(Some(restored)) => {
         json.set("settings", &format!("\"{restored}\""));
      },
      Ok(None) => {},
      Err(err) => write(Level::Warn, &format!("restoring the theme: {err}")),
   }
}

fn patch_ready(ready: &Value) {
   let options = Options::load();
   let user = ready.get("user");
   if let Some(user) = &user {
      patch_user(user, &options);
   }
   if options.profile_extras {
      profile::dress_start(ready);
   }
   if !options.appearance {
      return;
   }
   let Some(proto) = ready
      .get("user_settings_proto")
      .and_then(|proto| proto.text())
   else {
      return;
   };
   let id = user.and_then(|user| user.get("id")?.unsigned());
   match restore_theme(&proto, &theme_key(id)) {
      Ok(Some(restored)) => {
         ready.set("user_settings_proto", &format!("\"{restored}\""));
      },
      Ok(None) => {},
      Err(err) => write(Level::Warn, &format!("restoring the theme at READY: {err}")),
   }
}

const SOUND_OPTION: &str = "sound";
const SERVER_OPTION: &str = "server";

fn given(invocation: &Invocation, option: &str) -> Option<String> {
   invocation
      .arguments
      .iter()
      .find(|argument| argument.name == option)
      .and_then(|argument| {
         match &argument.value {
            OptionValue::Text(text) => Some(text.clone()),
            _ => None,
         }
      })
      .filter(|text| !text.trim().is_empty())
}

fn sound_command() -> Option<Command> {
   let option = |name: &str, description: &str, required| {
      CommandOption {
         name: name.to_owned(),
         description: description.to_owned(),
         kind: OptionKind::Text,
         required,
         autocomplete: true,
         ..Default::default()
      }
   };
   let shape = CommandShape::Options(vec![
      option(SOUND_OPTION, "The soundboard sound to send", true),
      option(SERVER_OPTION, "Take the sound from another server", false),
   ]);
   declare_command(
      Hook::Sound.into(),
      "sound",
      "Send a soundboard sound as a file",
      None,
      &shape,
   )
   .inspect_err(|err| write(Level::Info, &format!("no /sound: {err:?}")))
   .ok()
}

fn person_row(hook: Hook, label: &str) -> Option<Action> {
   let row = MenuAction {
      row:         Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana("Eye".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   };
   add_menu_action(hook.into(), MenuTarget::User, &row)
      .inspect_err(|err| write(Level::Warn, &format!("no row in the user menu: {}", err.name())))
      .ok()
}

struct Fakenitro;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [rewrite, discord_write, messages, http],
   description: "Unlocks Nitro stream quality, themes and app icons, lets you set your own \
                 stream size and camera background, sends custom emojis, stickers and \
                 soundboard sounds without Nitro, and shows the profile extras people hid in \
                 their bio",
   warning: "Nitro features are only unlocked in the app, so Discord can still limit them on its side. Emojis and stickers go out as links or image files and sounds as files, sent as messages from your account. Profile extras you save are added to your real bio as invisible characters. Custom avatars and banners load from Imgur, which sees your IP address, so they stay off until you turn them on. Your theme, your camera background and the extras you have seen are saved on this PC",
   version: "0.9.0",
   min_velacord: "2026.12.22.0400",
   author: "Velacord", enabled: false
)]
impl Plugin for Fakenitro {
   async fn account_switched(user: u64) {
      STATE.with_borrow_mut(|state| {
         if state.user != Some(user) {
            state.premium = None;
         }
      });
      fetch_me(true).await;
   }

   async fn init() -> Result<(), String> {
      let all = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let message = Hook::Message.into();
      let mut hooks = vec![
         intercept(message, Event::MessageCreate.name(), all())?,
         intercept(message, Event::MessageUpdate.name(), all())?,
      ];
      hooks.extend(
         [
            (Hook::Ready, Event::Ready.name()),
            (Hook::UserUpdate, Event::UserUpdate.name()),
            (Hook::SettingsPush, Event::UserSettingsProtoUpdate.name()),
            (Hook::Members, "GUILD_MEMBER_ADD"),
            (Hook::Members, "GUILD_MEMBER_UPDATE"),
            (Hook::Members, "GUILD_MEMBERS_CHUNK"),
            (Hook::Members, "GUILD_MEMBER_LIST_UPDATE"),
            (Hook::Members, "PRESENCE_UPDATE"),
         ]
         .into_iter()
         .filter_map(|(tag, event)| intercept(tag.into(), event, all()).ok()),
      );
      let typed = [
         (Hook::GuildCreate, Event::GuildCreate.name()),
         (Hook::EmojisUpdate, Event::GuildEmojisUpdate.name()),
         (Hook::Ready, Event::Ready.name()),
         (Hook::UserUpdate, Event::UserUpdate.name()),
      ];
      hooks.extend(
         typed
            .into_iter()
            .filter_map(|(tag, event)| subscribe(tag.into(), event, all()).ok()),
      );
      let raw = [
         (Hook::ChannelCreate, Event::ChannelCreate.name()),
         (Hook::StickersUpdate, Event::GuildStickersUpdate.name()),
         (Hook::ReadySupplemental, Event::ReadySupplemental.name()),
      ];
      hooks.extend(
         raw.into_iter()
            .filter_map(|(tag, name)| subscribe(tag.into(), name, all()).ok()),
      );

      let route = |method, endpoint| {
         Route {
            method: Some(method),
            endpoint,
         }
      };
      let mut interceptors = vec![
         intercept_requests(message, &route(Method::Post, Api::Messages.into())),
         intercept_requests(message, &route(Method::Patch, Api::Message.into())),
         intercept_responses(message, &route(Method::Get, Api::Messages.into())),
         intercept_responses(message, &route(Method::Post, Api::Messages.into())),
         intercept_responses(message, &route(Method::Patch, Api::Message.into())),
         intercept_responses(message, &route(Method::Get, Api::Pins.into())),
         intercept_responses(message, &Route {
            method:   None,
            endpoint: Api::Search.into(),
         }),
         intercept_responses(Hook::Profile.into(), &route(Method::Get, Api::Profile.into())),
      ];
      let settings_proto = |method| {
         route(
            method,
            Endpoint::Path(PathPattern {
               prefix: SETTINGS_PROTO.to_owned(),
               suffix: None,
            }),
         )
      };
      let proto = Hook::SettingsProto.into();
      interceptors.extend([
         intercept_requests(proto, &settings_proto(Method::Patch)),
         intercept_responses(proto, &settings_proto(Method::Patch)),
         intercept_responses(proto, &settings_proto(Method::Get)),
      ]);
      let own_account = |prefix: &str| {
         route(
            Method::Patch,
            Endpoint::Path(PathPattern {
               prefix: prefix.to_owned(),
               suffix: None,
            }),
         )
      };
      interceptors.push(intercept_requests(Hook::OwnAccount.into(), &own_account("/users/@me")));
      let options = Options::load();
      video::apply(&options);
      video::restore_camera();
      menus::show(&options);
      profile::show_pictures(options.pictures);
      if options.profile_extras {
         profile::load();
      }

      LIVE.set(Some(Live {
         patterns:      Patterns::parse()?,
         _hooks:        hooks,
         _interceptors: interceptors,
         _send:         hook_send(message),
         _sound:        sound_command(),
         _person:       [
            person_row(Hook::HideExtras, "Hide profile extras"),
            person_row(Hook::ShowExtras, "Show profile extras"),
         ],
         _picks:        [hook_emoji_picks(message), hook_sticker_picks(message)],
      }));
      let at = now();
      STATE.with_borrow_mut(|state| {
         state.settle_by = at + SETTLE_MS;
         state.loaded_at = at;
         state.growing = true;
      });
      defer(Hook::Reload.into(), 0);
      defer(Hook::Tier.into(), 0);
      defer(Hook::Perks.into(), 0);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      match tag {
         Hook::Reload => load().await,
         Hook::Tier => read_tier().await,
         Hook::Sticker => send_sticker(id).await,
         Hook::Outbox => files::send_queued(id).await,
         Hook::Perks => {
            let options = Options::load();
            sync_own(options.appearance, options.profile_extras).await;
         },
         _ => {},
      }
   }

   async fn stopping() {
      sync_own(false, false).await;
   }

   async fn option_suggestions(
      _tag: Hook,
      invocation: Invocation,
      option: String,
      typed: String,
      place: Place,
   ) -> Vec<Suggestion> {
      if option == SERVER_OPTION {
         return files::servers(&typed).await;
      }
      let guild = given(&invocation, SERVER_OPTION)
         .and_then(|id| id.parse().ok())
         .or(place.guild);
      files::suggest(&files::sounds(guild).await, &typed)
   }

   async fn invoked(_tag: Hook, invocation: Invocation, place: Place) -> Outcome {
      let (Some(channel), Some(wanted)) = (place.channel, given(&invocation, SOUND_OPTION)) else {
         return Outcome::None;
      };
      let guild = given(&invocation, SERVER_OPTION)
         .and_then(|id| id.parse().ok())
         .or(place.guild);
      let sounds = files::sounds(guild).await;
      let Some(sound) = files::pick(&sounds, &wanted) else {
         toast("No sound with that name. Pick one from the list.");
         return Outcome::None;
      };
      if let Err(why) = files::send_sound(channel, sound).await {
         toast(&format!("Couldn't send the sound: {why}"));
      }
      Outcome::None
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         EXTRAS_KEY => page::open().await,
         CAMERA_KEY => video::choose_camera().await,
         NO_CAMERA_KEY => video::forget_camera(),
         _ => {},
      }
   }

   fn menu_action_visible(tag: Hook, target: MenuTarget, id: u64) -> bool {
      if let Some(visible) = menus::visible(tag, id) {
         return visible;
      }
      let fits = match tag {
         Hook::HideExtras => profile::can_hide(id),
         Hook::ShowExtras => profile::is_hidden(id),
         _ => false,
      };
      fits && target == MenuTarget::User && Options::load().profile_extras && current_user() != Some(id)
   }

   fn menu_children(tag: Hook, _target: MenuTarget, _id: u64) -> Vec<Choice> {
      menus::children(tag)
   }

   async fn emoji_action(_tag: Hook, _emoji: PickedEmoji) {
      toast(menus::swap_send_as());
   }

   async fn sticker_action(_tag: Hook, _sticker: StickerItem) {
      toast(menus::swap_send_as());
   }

   async fn menu_action(tag: Hook, child: Option<u32>, _target: MenuTarget, id: u64) {
      if menus::pressed(tag, child).await {
         return;
      }
      let hide = match tag {
         Hook::HideExtras => true,
         Hook::ShowExtras => false,
         _ => return,
      };
      toast(match (profile::set_hidden(id, hide), hide) {
         (true, true) => "Extras hidden. Chats follow in a moment, the profile after about a minute.",
         (true, false) => "Extras shown again. Chats follow in a moment, the profile after about a minute.",
         (false, _) => "Couldn't save that. Try again.",
      });
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      if let Hook::Page(number) = tag {
         page::event(number, event).await;
      }
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      if matches!(
         key,
         OptionsKey::StreamHeight
            | OptionsKey::StreamRate
            | OptionsKey::StreamMegabits
            | OptionsKey::Sharpen
            | OptionsKey::SendAs
      ) {
         menus::show(&options);
      }
      match key {
         OptionsKey::StreamHeight
         | OptionsKey::StreamRate
         | OptionsKey::StreamMegabits
         | OptionsKey::Sharpen => video::apply(&options),
         OptionsKey::Appearance | OptionsKey::ProfileExtras | OptionsKey::Pictures => {
            profile::show_pictures(options.pictures);
            if key == OptionsKey::ProfileExtras {
               if options.profile_extras {
                  profile::load();
               } else {
                  profile::forget();
               }
            }
            sync_own(options.appearance, options.profile_extras).await;
         },
         _ => {},
      }
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::GuildCreate | Hook::EmojisUpdate | Hook::StickersUpdate => {
            let Some(guild) = Guild::from_json(payload.json()) else {
               return;
            };
            let Some(id) = (if matches!(tag, Hook::GuildCreate) {
               guild.id
            } else {
               guild.guild_id
            }) else {
               return;
            };
            STATE.with_borrow_mut(|state| {
               state.add_guild(id, &guild);
               for channel in guild.channels.iter().filter_map(|channel| channel.id) {
                  state.channel_guild.insert(channel, id);
               }
            });
         },
         Hook::ChannelCreate => {
            if let Some(channel) = Guild::from_json(payload.json())
               && let (Some(id), Some(guild)) = (channel.id, channel.guild_id)
            {
               STATE.with_borrow_mut(|state| state.channel_guild.insert(id, guild));
            }
         },
         Hook::Ready => {
            if let Some(Ready {
               user: Some(account),
            }) = Ready::from_json(payload.json())
            {
               apply_user(&account);
            }
         },
         Hook::UserUpdate => {
            if let Some(account) = Account::from_json(payload.json()) {
               apply_user(&account);
            }
         },
         Hook::ReadySupplemental => {
            let at = now();
            STATE.with_borrow_mut(|state| {
               state.settle_by = at + SETTLE_MS;
               state.loaded_at = at;
            });
            read_tier().await;
            load().await;
         },
         Hook::Message
         | Hook::Reload
         | Hook::Tier
         | Hook::Sticker
         | Hook::Perks
         | Hook::SettingsProto
         | Hook::SettingsPush
         | Hook::Profile
         | Hook::Members
         | Hook::Outbox
         | Hook::Sound
         | Hook::HideExtras
         | Hook::ShowExtras
         | Hook::OwnAccount
         | Hook::OwnHeight
         | Hook::OwnRate
         | Hook::OwnBitrate
         | Hook::SharpenRow
         | Hook::PickCamera
         | Hook::ForgetCamera
         | Hook::OpenExtras
         | Hook::SendAsRow
         | Hook::Page(_) => {},
      }
   }

   fn rewrite(tag: Hook, payload: &Payload) -> rewrite_handler::Verdict {
      match tag {
         Hook::Ready => patch_ready(&payload.json()),
         Hook::UserUpdate => patch_user(&payload.json(), &Options::load()),
         Hook::SettingsPush => restore_pushed_theme(&payload.json()),
         Hook::Members => {
            if Options::load().profile_extras {
               profile::dress_members(&payload.json());
            }
         },
         _ => {
            refresh();
            if let Some(message) = payload.message() {
               render(&message);
            }
            if Options::load().profile_extras {
               profile::dress_message(&payload.json());
            }
         },
      }
      rewrite_handler::Verdict::Keep
   }

   fn discord_request(tag: Hook, request: Request, body: &Body) -> RequestVerdict {
      if matches!(tag, Hook::SettingsProto) {
         return keep_theme_here(body);
      }
      if matches!(tag, Hook::OwnAccount) {
         if let Some(change) = body.json() {
            profile::keep_pictures_here(&change);
         }
         return RequestVerdict::Keep;
      }
      let Some(message) = body.messages().into_iter().next() else {
         return RequestVerdict::Keep;
      };
      let Some(content) = message.content().filter(|content| content.contains(':')) else {
         return RequestVerdict::Keep;
      };
      let guild = request
         .channel
         .and_then(|channel| STATE.with_borrow(|state| state.channel_guild.get(&channel).copied()));
      let as_files = matches!(request.method, Method::Post)
         && Options::load().send_as == SendAs::File
         && request.channel.is_some_and(|channel| {
            send_as_files(channel, guild, &content, body, message.attachments().len())
         });
      if !as_files && let Some(linked) = link_emojis(&content, guild, true) {
         let _ = message.set_content(&linked);
      }
      STATE.with_borrow_mut(|state| state.picked.clear());
      if as_files {
         return RequestVerdict::Drop;
      }
      RequestVerdict::Keep
   }

   async fn discord_rewrite_response(
      tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if matches!(tag, Hook::SettingsProto) {
         if (200..300).contains(&status) {
            restore_received_theme(body);
         }
         return None;
      }
      if !(200..300).contains(&status) {
         return None;
      }
      let options = Options::load();
      if matches!(tag, Hook::Profile) {
         if options.profile_extras {
            profile::dress(&body.json()?).await;
         }
         return None;
      }
      if options.profile_extras {
         for message in body.messages() {
            profile::dress_message(&message.json());
         }
      }
      if !options.rendering() {
         return None;
      }
      let worth = body.text().is_some_and(|text| {
         text.contains("/emojis/") || text.contains("/stickers/") || text.contains("](")
      });
      if worth {
         for message in body.messages() {
            render(&message);
         }
      }
      None
   }

   fn send(_tag: Hook, text: String, place: Place) -> messages_handler::Verdict {
      defer(Hook::Tier.into(), 0);
      refresh();
      if !text.contains(':') || Options::load().send_as == SendAs::File {
         return messages_handler::Verdict::Keep;
      }
      let guild = STATE.with_borrow(|state| state.guild_of(&place));
      let linked = link_emojis(&text, guild, false);
      STATE.with_borrow_mut(|state| state.picked.clear());
      linked.map_or(
         messages_handler::Verdict::Keep,
         messages_handler::Verdict::Replace,
      )
   }

   fn emoji_picked(_tag: Hook, emoji: u64, place: Place) -> Option<String> {
      let options = Options::load();
      STATE.with_borrow_mut(|state| {
         let found = state.emojis.get(&emoji)?;
         if state.usable(found, state.guild_of(&place), &options) {
            return None;
         }
         let name = found.name.clone();
         let mut text = String::from(":");
         text.push_str(&name);
         text.push_str(": ");
         state.picked.insert(name, emoji);
         Some(text)
      })
   }

   fn sticker_picked(_tag: Hook, sticker: u64, place: Place) -> bool {
      let Some(channel) = place.channel else {
         return false;
      };
      let taken = STATE.with_borrow_mut(|state| {
         let Some(found) = state.stickers.get(&sticker) else {
            return false;
         };
         if matches!(found.format, StickerFormat::Lottie)
            || state.usable_sticker(found, state.guild_of(&place))
         {
            return false;
         }
         state.pending_stickers.insert(sticker, channel);
         true
      });
      if taken {
         defer(Hook::Sticker.into(), sticker);
      }
      taken
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Hook,
      PLAIN_HOOKS,
      from_base64,
      to_base64,
      without_theme,
   };

   const VERSIONS: [u8; 4] = [10, 2, 24, 12];
   const LOCALE: [u8; 4] = [130, 1, 1, 7];

   fn settings(appearance: &[u8]) -> String {
      let mut proto = VERSIONS.to_vec();
      proto.extend([106, u8::try_from(appearance.len()).unwrap()]);
      proto.extend_from_slice(appearance);
      proto.extend(LOCALE);
      to_base64(&proto)
   }

   #[test]
   fn a_nitro_theme_is_cut_out_and_the_rest_stays() {
      let sent = settings(&[8, 1, 26, 4, 10, 2, 8, 5, 32, 1]);
      let stripped = without_theme(&sent).unwrap().unwrap();
      assert_eq!(stripped, settings(&[8, 1, 32, 1]));
   }

   #[test]
   fn an_empty_theme_is_cut_out_too() {
      let stripped = without_theme(&settings(&[8, 2, 26, 0])).unwrap().unwrap();
      assert_eq!(stripped, settings(&[8, 2]));
   }

   #[test]
   fn settings_without_a_theme_go_out_as_they_are() {
      assert_eq!(without_theme(&settings(&[8, 1])), Ok(None));
      assert_eq!(without_theme(&to_base64(&VERSIONS)), Ok(None));
   }

   #[test]
   fn every_hook_keeps_its_number() {
      for hook in PLAIN_HOOKS.into_iter().chain([Hook::Page(0), Hook::Page(107)]) {
         assert!(Hook::try_from(u32::from(hook)) == Ok(hook));
      }
      assert!(Hook::try_from(29).is_err());
   }

   #[test]
   fn broken_settings_are_reported() {
      assert!(without_theme("***").is_err());
      assert!(without_theme(&to_base64(&[106, 9, 8])).is_err());
   }

   #[test]
   fn base64_survives_a_round_trip() {
      for length in 0..9u8 {
         let bytes = (0..length).map(|byte| byte.wrapping_mul(37)).collect::<Vec<_>>();
         assert_eq!(from_base64(&to_base64(&bytes)), Some(bytes));
      }
   }
}
