mod account;
mod catalog;
mod codes;
mod files;
mod library;
mod links;
mod menus;
mod page;
mod profile;
mod sending;
mod show;
mod swap;
mod theme;
mod video;

use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Verdict,
   app,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Hint,
      Takes,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   menus::{
      Choice,
      Emoji,
      Entry,
      On,
      Row,
      Sticker,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   screen,
   typing::{
      self,
      Moment,
   },
   view,
};

#[derive(Clone, Copy, velacord_sdk::Offers)]
enum EmojiSize {
   #[offer(value = "48", label = "48")]
   Px48,
   #[offer(value = "32", label = "32")]
   Px32,
   #[offer(value = "64", label = "64")]
   Px64,
   #[offer(value = "96", label = "96")]
   Px96,
   #[offer(value = "128", label = "128")]
   Px128,
   #[offer(value = "160", label = "160")]
   Px160,
}

#[derive(Clone, Copy, velacord_sdk::Offers)]
enum StickerSize {
   #[offer(value = "160", label = "160")]
   Px160,
   #[offer(value = "80", label = "80")]
   Px80,
   #[offer(value = "320", label = "320")]
   Px320,
   #[offer(value = "512", label = "512")]
   Px512,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum SendAs {
   #[offer(value = "link", label = "Link")]
   Link,
   #[offer(value = "file", label = "Image file")]
   File,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Sharpen {
   #[offer(value = "off", label = "Off")]
   Off,
   #[offer(value = "any", label = "On, any graphics card")]
   AnyCard,
   #[offer(value = "nvidia", label = "On, NVIDIA RTX")]
   Nvidia,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "enableStreamQualityBypass",
      title = "Unlock Nitro stream quality",
      about = "Stream in 1080p, 1440p or Source and with 60 FPS",
      usual = true,
      tweak = UnlockStreamQuality
   )]
   #[expect(dead_code, reason = "the tweak reads it, not the plugin")]
   stream_quality:       bool,
   #[option(
      key = "streamHeight",
      title = "Your stream's height",
      about = "In pixels, for example 900 or 1440. 0 keeps what you pick in Discord. New numbers count from your next stream on at the latest",
      usual = 0.0
   )]
   stream_height:        f64,
   #[option(
      key = "streamRate",
      title = "Your stream's FPS",
      about = "From 5 to 144. 0 keeps what you pick in Discord",
      usual = 0.0
   )]
   stream_rate:          f64,
   #[option(
      key = "streamMegabits",
      title = "Your stream's highest bitrate",
      about = "In Mbit/s, from 0.5 to 50. 0 keeps Discord's limit of 3.5 or 9. Your upload has to be faster than this",
      usual = 0.0
   )]
   stream_megabits:      f64,
   #[option(
      key = "sharpenStreams",
      title = "Sharpen other people's streams",
      about = "Makes a stream sharper when you watch it bigger than it was sent. Only you see it. NVIDIA RTX needs RTX Video Enhancement turned on in the NVIDIA app",
      usual = Sharpen::Off
   )]
   sharpen:              Sharpen,
   #[option(
      key = "chooseCameraBackground",
      title = "Choose your camera background",
      about = "Choose a picture here. Then open Discord's Voice & Video settings and pick any video background without a play symbol, your picture shows up instead. It stays on this PC, people in the call see it in your video"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   choose_camera:        (),
   #[option(
      key = "removeCameraBackground",
      title = "Remove your camera background",
      about = "Deletes the picture, Discord's own backgrounds look normal again"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   remove_camera:        (),
   #[option(
      key = "enableAppearanceBypass",
      title = "Unlock Nitro themes and app icons",
      about = "Use Discord's color themes and app icons. You find both in Settings under Appearance, and only this device shows them",
      usual = true
   )]
   appearance:           bool,
   #[option(
      key = "sendAs",
      title = "Send emojis and stickers as",
      about = "An image file also works where links show no picture, but sending takes a moment longer",
      usual = SendAs::Link
   )]
   send_as:              SendAs,
   #[option(key = "emojiSize", title = "Emoji size", usual = EmojiSize::Px48)]
   emoji_size:           EmojiSize,
   #[option(
      key = "useHyperLinks",
      title = "Hide links behind the name",
      about = "People see a short name to click instead of the whole link",
      usual = true
   )]
   use_hyper_links:      bool,
   #[option(
      key = "hyperLinkText",
      title = "Link text",
      about = "The text people click. {{NAME}} stands for the name of the emoji or sticker",
      usual = "{{NAME}}"
   )]
   hyper_link_text:      String,
   #[option(
      key = "onlyPicture",
      title = "Show only the picture",
      about = "People without Fake Nitro see just the picture, without the name next to it. Only for links hidden behind the name",
      usual = false
   )]
   only_picture:         bool,
   #[option(key = "stickerSize", title = "Sticker size", usual = StickerSize::Px160)]
   sticker_size:         StickerSize,
   #[option(
      key = "renderFakeEmojis",
      title = "Render fake emojis",
      about = "When someone sends an emoji as a link, you see the emoji",
      usual = true
   )]
   render_fake_emojis:   bool,
   #[option(
      key = "renderFakeStickers",
      title = "Render fake stickers",
      about = "When someone sends a sticker as a link, you see the sticker",
      usual = true
   )]
   render_fake_stickers: bool,
   #[option(
      key = "renderFakeGifs",
      title = "Render fake GIFs",
      about = "GIFs hidden behind a short link look like normal GIFs, without the text around them",
      usual = true
   )]
   render_fake_gifs:     bool,
   #[option(
      key = "renderOwnMessages",
      title = "Include your own messages",
      about = "Your own links look like emojis, stickers and GIFs to you too, not only the ones from others",
      usual = true
   )]
   render_own_messages:  bool,
   #[option(
      key = "renderFakeProfiles",
      title = "Show profile extras",
      about = "Show the colors, effects, frames, avatar decorations, nameplates and name styles that people hid in their bio or pronouns",
      usual = true
   )]
   profile_extras:       bool,
   #[option(
      key = "showPictures",
      title = "Show custom avatars and banners",
      about = "Also show the avatars and banners people hid in their bio. They load from Imgur, which sees your IP address",
      usual = false
   )]
   pictures:             bool,
   #[option(
      key = "openProfileExtras",
      title = "Choose your profile extras",
      about = "Pick colors, a name style, a decoration, a nameplate, an effect, a frame, an avatar and a banner, and save them in your bio"
   )]
   #[expect(dead_code, reason = "a button holds no value")]
   open_extras:          (),
   #[option(
      key = "forceFake",
      title = "Always spoof emojis",
      about = "If you have Nitro, still send emojis from other servers and animated ones as links, for places that block them",
      usual = false
   )]
   force_fake:           bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hook {
   Ready,
   ReadySupplemental,
   UserUpdate,
   SettingsPush,
   SettingsProto,
   GuildCreate,
   EmojisUpdate,
   StickersUpdate,
   ChannelCreate,
   Message,
   Reload,
   Tier,
   Sticker,
   Perks,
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
   NameRow,
   Page(u32),
}

const PLAIN_HOOKS: [Hook; 30] = [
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
   Hook::NameRow,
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

struct Live {
   _events:       Vec<Listener>,
   _interceptors: Vec<rest::Watch>,
   _sound:        Option<Command>,
   _person:       [Option<Entry>; 2],
   _send:         typing::Watch,
   _picks:        [typing::Watch; 2],
}

thread_local! {
   static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

fn patch_user(user: &Tree, options: &Options) {
   account::before_change(user);
   if options.profile_extras && !profile::dress_own(user) {
      account::sync_soon();
   }
   if options.appearance {
      account::unlock(user);
   }
}

fn keep_theme_here(body: &Tree) -> Verdict {
   let Some(json) = body.at("") else {
      return Verdict::Keep;
   };
   let Some(settings) = json.text("settings") else {
      return Verdict::Keep;
   };
   if Options::load().appearance
      && let Err(err) = theme::remember_theme(&settings, &theme::theme_key(account::user()))
   {
      app::warn(&format!("reading the sent theme: {err}"));
   }
   if account::has_full_nitro() {
      return Verdict::Keep;
   }
   match theme::without_theme(&settings) {
      Ok(Some(stripped)) => {
         if !json.change("settings", &format!("\"{stripped}\"")) {
            app::warn("keeping the theme on this device: the settings could not be changed");
         }
      },
      Ok(None) => {},
      Err(err) => app::warn(&format!("keeping the theme on this device: {err}")),
   }
   Verdict::Keep
}

fn patch_ready(ready: &Tree) {
   let options = Options::load();
   let user = ready.at("user");
   if let Some(user) = &user {
      patch_user(user, &options);
   }
   if options.profile_extras {
      profile::dress_start(ready);
   }
   if options.appearance {
      let id = user.and_then(|user| user.id("id"));
      theme::restore_at_start(ready, id);
   }
}

const SOUND_OPTION: &str = "sound";
const SERVER_OPTION: &str = "server";

fn given(invocation: &Call, option: &str) -> Option<String> {
   invocation
      .given
      .iter()
      .find(|argument| argument.0 == option)
      .and_then(|argument| {
         match &argument.1 {
            Given::Text(text) => Some(text.clone()),
            _ => None,
         }
      })
      .filter(|text| !text.trim().is_empty())
}

fn sound_command() -> Option<Command> {
   let option = |name: &str, description: &str, required| {
      Field {
         name: name.to_owned(),
         about: description.to_owned(),
         takes: Takes::Text,
         needed: required,
         hints: true,
         ..Default::default()
      }
   };
   let shape = Form::Fields(vec![
      option(SOUND_OPTION, "The soundboard sound to send", true),
      option(SERVER_OPTION, "Take the sound from another server", false),
   ]);
   commands::add(
      Hook::Sound,
      "sound",
      "Send a soundboard sound as a file",
      None,
      &shape,
   )
   .inspect_err(|err| app::note(&format!("no /sound: {err:?}")))
   .ok()
}

fn person_row(hook: Hook, label: &str) -> Option<Entry> {
   let row = Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named("Eye".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   };
   velacord_sdk::menus::add(hook, On::Person, &row)
      .inspect_err(|err| app::warn(&format!("no row in the user menu: {}", err.name())))
      .ok()
}

struct Fakenitro;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Unlocks Nitro stream quality, themes and app icons, lets you set your own stream size and camera background, sends custom emojis, stickers and soundboard sounds without Nitro, and shows the profile extras people hid in their bio",
   warning: "Nitro features are only unlocked in the app, so Discord can still limit them on its side. Emojis and stickers go out as links or image files and sounds as files, sent as messages from your account. For a file, the plugin downloads it from Discord and uploads it to the chat again. Profile extras you save are added to your real bio as invisible characters. Custom avatars and banners load from Imgur, which sees your IP address, so they stay off until you turn them on. Your theme, your camera background, the extras you have seen with the IDs of those people, and the IDs of people whose extras you hid are saved on this PC",
   version: "0.9.1",
   author: "Velacord", enabled: false
)]
impl Plugin for Fakenitro {
   async fn account(user: u64) {
      account::switched(user).await;
   }

   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut events = vec![
         events::listen_first(Hook::Message, Event::MessageCreate, all)?,
         events::listen_first(Hook::Message, Event::MessageUpdate, all)?,
      ];
      let changed = [
         (Hook::Ready, Event::Ready.name()),
         (Hook::UserUpdate, Event::UserUpdate.name()),
         (Hook::SettingsPush, Event::UserSettingsProtoUpdate.name()),
         (Hook::Members, "GUILD_MEMBER_ADD"),
         (Hook::Members, "GUILD_MEMBER_UPDATE"),
         (Hook::Members, "GUILD_MEMBERS_CHUNK"),
         (Hook::Members, "GUILD_MEMBER_LIST_UPDATE"),
         (Hook::Members, "PRESENCE_UPDATE"),
      ];
      for (hook, event) in changed {
         match events::listen_first(hook, event, all) {
            Ok(kept) => events.push(kept),
            Err(err) => app::note(&format!("{event} can't be changed: {}", err.name())),
         }
      }
      let watched = [
         (Hook::GuildCreate, Event::GuildCreate),
         (Hook::EmojisUpdate, Event::GuildEmojisUpdate),
         (Hook::StickersUpdate, Event::GuildStickersUpdate),
         (Hook::ChannelCreate, Event::ChannelCreate),
         (Hook::Ready, Event::Ready),
         (Hook::UserUpdate, Event::UserUpdate),
         (Hook::ReadySupplemental, Event::ReadySupplemental),
      ];
      for (hook, event) in watched {
         match events::listen(hook, event, all) {
            Ok(kept) => events.push(kept),
            Err(err) => {
               app::note(&format!(
                  "{} can't be watched: {}",
                  event.name(),
                  err.name()
               ))
            },
         }
      }

      let message = Hook::Message;
      let proto = Hook::SettingsProto;
      let route = |method: Method, endpoint: Target| Route::to(endpoint).only(method);
      let path = |prefix: &str| Target::Path(prefix.to_owned());
      let settings = "/users/@me/settings-proto/1";
      let interceptors = vec![
         rest::hold_requests(message, &route(Method::Post, Endpoint::Messages.into())),
         rest::hold_requests(message, &route(Method::Patch, Endpoint::Message.into())),
         rest::hold_requests(proto, &route(Method::Patch, path(settings))),
         rest::hold_requests(Hook::OwnAccount, &route(Method::Patch, path("/users/@me"))),
         rest::hold_answers(message, &route(Method::Get, Endpoint::Messages.into())),
         rest::hold_answers(message, &route(Method::Post, Endpoint::Messages.into())),
         rest::hold_answers(message, &route(Method::Patch, Endpoint::Message.into())),
         rest::hold_answers(message, &route(Method::Get, Endpoint::Pins.into())),
         rest::hold_answers(message, &Route::to(Endpoint::Search)),
         rest::hold_answers(Hook::Profile, &route(Method::Get, Endpoint::Profile.into())),
         rest::hold_answers(proto, &route(Method::Patch, path(settings))),
         rest::hold_answers(proto, &route(Method::Get, path(settings))),
      ];

      let options = Options::load();
      video::apply(&options);
      video::restore_camera();
      menus::show(&options);
      profile::show_pictures(options.pictures);
      if options.profile_extras {
         profile::load();
      }

      LIVE.set(Some(Live {
         _events:       events,
         _interceptors: interceptors,
         _sound:        sound_command(),
         _person:       [
            person_row(Hook::HideExtras, "Hide profile extras"),
            person_row(Hook::ShowExtras, "Show profile extras"),
         ],
         _send:         typing::follow(message, Moment::Send)?,
         _picks:        [
            typing::follow(message, Moment::Emoji)?,
            typing::follow(message, Moment::Sticker)?,
         ],
      }));
      library::read_now();
      app::later(Hook::Tier, 0);
      account::sync_soon();
      Ok(())
   }

   async fn later(tag: Hook, id: u64) {
      match tag {
         Hook::Reload => library::load().await,
         Hook::Tier => account::read_tier().await,
         Hook::Sticker => sending::send_sticker().await,
         Hook::Outbox => files::send_queued(id).await,
         Hook::Perks => {
            let options = Options::load();
            account::sync_own(options.appearance, options.profile_extras).await;
         },
         _ => {},
      }
   }

   async fn stop() {
      account::sync_own(false, false).await;
   }

   async fn hints(_tag: Hook, invocation: Call, option: String, typed: String) -> Vec<Hint> {
      if option == SERVER_OPTION {
         return files::servers(&typed).await;
      }
      let guild = given(&invocation, SERVER_OPTION)
         .and_then(|id| id.parse().ok())
         .or(invocation.spot.guild);
      files::suggest(&files::sounds(guild).await, &typed)
   }

   async fn run(_tag: Hook, invocation: Call) -> commands::Answer {
      let place = invocation.spot;
      let (Some(channel), Some(wanted)) = (place.channel, given(&invocation, SOUND_OPTION)) else {
         return commands::Answer::Nothing;
      };
      let guild = given(&invocation, SERVER_OPTION)
         .and_then(|id| id.parse().ok())
         .or(place.guild);
      let sounds = files::sounds(guild).await;
      let Some(sound) = files::pick(&sounds, &wanted) else {
         screen::toast("No sound with that name. Pick one from the list.");
         return commands::Answer::Nothing;
      };
      if let Err(why) = files::send_sound(channel, sound).await {
         screen::toast(&format!("Couldn't send the sound: {why}"));
      }
      commands::Answer::Nothing
   }

   async fn pressed(key: String) {
      match key.as_str() {
         EXTRAS_KEY => page::open().await,
         CAMERA_KEY => video::choose_camera().await,
         NO_CAMERA_KEY => video::forget_camera(),
         _ => {},
      }
   }

   fn row_fits(tag: Hook, target: On, id: u64) -> bool {
      if let Some(visible) = menus::visible(tag, id) {
         return visible;
      }
      let fits = match tag {
         Hook::HideExtras => profile::can_hide(id),
         Hook::ShowExtras => profile::is_hidden(id),
         _ => false,
      };
      fits && target == On::Person && Options::load().profile_extras && app::me() != Some(id)
   }

   fn row_children(tag: Hook, _target: On, _id: u64) -> Vec<Choice> {
      menus::children(tag)
   }

   async fn emoji_chosen(tag: Hook, _emoji: Emoji) {
      screen::toast(menus::picker_row_pressed(tag));
   }

   async fn sticker_chosen(tag: Hook, _sticker: Sticker) {
      screen::toast(menus::picker_row_pressed(tag));
   }

   async fn row_chosen(tag: Hook, child: Option<u32>, _target: On, id: u64) {
      if menus::pressed(tag, child).await {
         return;
      }
      let hide = match tag {
         Hook::HideExtras => true,
         Hook::ShowExtras => false,
         _ => return,
      };
      screen::toast(match (profile::set_hidden(id, hide), hide) {
         (true, true) => {
            "Extras hidden. Chats follow in a moment, the profile after about a minute."
         },
         (true, false) => {
            "Extras shown again. Chats follow in a moment, the profile after about a minute."
         },
         (false, _) => "Couldn't save that. Try again.",
      });
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      if let Hook::Page(number) = tag {
         page::event(number, event).await;
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
      if matches!(
         key,
         OptionsKey::StreamHeight
            | OptionsKey::StreamRate
            | OptionsKey::StreamMegabits
            | OptionsKey::Sharpen
            | OptionsKey::SendAs
            | OptionsKey::UseHyperLinks
            | OptionsKey::OnlyPicture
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
            account::sync_own(options.appearance, options.profile_extras).await;
         },
         _ => {},
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let event = payload;
      match tag {
         Hook::GuildCreate => library::joined_server(&event),
         Hook::EmojisUpdate => library::changed_emojis(&event),
         Hook::StickersUpdate => library::changed_stickers(&event),
         Hook::ChannelCreate => library::new_channel(&event),
         Hook::UserUpdate => account::seen(&event),
         Hook::Ready => {
            if let Some(user) = event.at("user") {
               account::seen(&user);
            }
         },
         Hook::ReadySupplemental => {
            library::read_now();
            app::later(Hook::Tier, 0);
         },
         _ => {},
      }
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      let options = Options::load();
      match tag {
         Hook::Ready => patch_ready(payload),
         Hook::UserUpdate => patch_user(payload, &options),
         Hook::SettingsPush => {
            if options.appearance {
               theme::restore_pushed(payload, account::user());
            }
         },
         Hook::Members => {
            if options.profile_extras {
               profile::dress_members(payload);
            }
         },
         _ => {
            library::refresh();
            if let Some(message) = payload.message() {
               show::show(&message, &options);
            }
            if options.profile_extras {
               profile::dress_message(payload);
            }
         },
      }
      true
   }

   fn before_send(_tag: Hook, text: String, _place: Spot) -> Verdict {
      app::later(Hook::Tier, 0);
      library::refresh();
      sending::before_sending(&text).map_or(Verdict::Keep, Verdict::Swap)
   }

   fn before_emoji(_tag: Hook, emoji: u64, place: Spot) -> Verdict {
      sending::emoji_picked(emoji, place).map_or(Verdict::Keep, Verdict::Swap)
   }

   fn before_sticker(_tag: Hook, sticker: u64, place: Spot) -> Verdict {
      if sending::sticker_picked(sticker, place) {
         Verdict::Drop
      } else {
         Verdict::Keep
      }
   }

   fn asked(tag: Hook, request: Request, body: &Tree) -> Verdict {
      match tag {
         Hook::SettingsProto => keep_theme_here(body),
         Hook::OwnAccount => {
            if let Some(change) = body.at("") {
               profile::keep_pictures_here(&change);
            }
            Verdict::Keep
         },
         _ => {
            let is_new = matches!(request.method, Method::Post);
            if sending::change_message(request.channel, request.guild, is_new, body) {
               Verdict::Drop
            } else {
               Verdict::Keep
            }
         },
      }
   }

   async fn held(tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if !(200..300).contains(&status) {
         return None;
      }
      let options = Options::load();
      match tag {
         Hook::SettingsProto => {
            if options.appearance {
               theme::restore_received(body, account::user());
            }
         },
         Hook::Profile => {
            if options.profile_extras {
               profile::dress(&body.at("")?).await;
            }
         },
         _ => {
            if options.profile_extras {
               for message in body.messages() {
                  profile::dress_message(&message);
               }
            }
            show::show_answer(body, &options);
         },
      }
      None
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Hook,
      PLAIN_HOOKS,
      theme::{
         from_base64,
         to_base64,
         without_theme,
      },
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
      for hook in PLAIN_HOOKS
         .into_iter()
         .chain([Hook::Page(0), Hook::Page(107)])
      {
         assert!(Hook::try_from(u32::from(hook)) == Ok(hook));
      }
      assert!(Hook::try_from(30).is_err());
   }

   #[test]
   fn broken_settings_are_reported() {
      assert!(without_theme("***").is_err());
      assert!(without_theme(&to_base64(&[106, 9, 8])).is_err());
   }

   #[test]
   fn base64_survives_a_round_trip() {
      for length in 0..9u8 {
         let bytes = (0..length)
            .map(|byte| byte.wrapping_mul(37))
            .collect::<Vec<_>>();
         assert_eq!(from_base64(&to_base64(&bytes)), Some(bytes));
      }
   }
}
