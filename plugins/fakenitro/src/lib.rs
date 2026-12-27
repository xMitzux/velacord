mod account;
mod catalog;
mod codes;
mod files;
mod kit;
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
   },
   discord_write::{
      intercept_requests,
      intercept_responses,
   },
   entities::{
      Body,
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
   },
   json::Value,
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
   rewrite::intercept,
   types::{
      Icon,
      Place,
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
      description = "Stream in 1080p, 1440p or Source and with 60 FPS",
      default = true,
      tweak = UnlockStreamQuality
   )]
   #[expect(dead_code, reason = "the tweak reads it, not the plugin")]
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
      description = "Use Discord's color themes and app icons. You find both in Settings under \
                     Appearance, and only this device shows them",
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
      description = "People see a short name to click instead of the whole link",
      default = true
   )]
   use_hyper_links:      bool,
   #[setting(
      key = "hyperLinkText",
      title = "Link text",
      description = "The text people click. {{NAME}} stands for the name of the emoji or \
                     sticker",
      default = "{{NAME}}"
   )]
   hyper_link_text:      String,
   #[setting(
      key = "onlyPicture",
      title = "Show only the picture",
      description = "People without Fake Nitro see just the picture, without the name next to \
                     it. Only for links hidden behind the name",
      default = false
   )]
   only_picture:         bool,
   #[setting(key = "stickerSize", title = "Sticker size", default = StickerSize::Px160)]
   sticker_size:         StickerSize,
   #[setting(
      key = "renderFakeEmojis",
      title = "Render fake emojis",
      description = "When someone sends an emoji as a link, you see the emoji",
      default = true
   )]
   render_fake_emojis:   bool,
   #[setting(
      key = "renderFakeStickers",
      title = "Render fake stickers",
      description = "When someone sends a sticker as a link, you see the sticker",
      default = true
   )]
   render_fake_stickers: bool,
   #[setting(
      key = "renderFakeGifs",
      title = "Render fake GIFs",
      description = "GIFs hidden behind a short link look like normal GIFs, without the text \
                     around them",
      default = true
   )]
   render_fake_gifs:     bool,
   #[setting(
      key = "renderOwnMessages",
      title = "Include your own messages",
      description = "Your own links look like emojis, stickers and GIFs to you too, not only the \
                     ones from others",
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
      description = "If you have Nitro, still send emojis from other servers and animated ones as \
                     links, for places that block them",
      default = false
   )]
   force_fake:           bool,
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
   _events:       Vec<Subscription>,
   _interceptors: Vec<Interceptor>,
   _sound:        Option<Command>,
   _person:       [Option<Action>; 2],
   _send:         SendHook,
   _picks:        [PickHook; 2],
}

thread_local! {
   static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

fn patch_user(user: &Value, options: &Options) {
   account::before_change(user);
   if options.profile_extras && !profile::dress_own(user) {
      account::sync_soon();
   }
   if options.appearance {
      account::unlock(user);
   }
}

fn keep_theme_here(body: &Body) -> RequestVerdict {
   let Some(json) = body.json() else {
      return RequestVerdict::Keep;
   };
   let Some(settings) = json.get("settings").and_then(|settings| settings.text()) else {
      return RequestVerdict::Keep;
   };
   if Options::load().appearance
      && let Err(err) = theme::remember_theme(&settings, &theme::theme_key(account::user()))
   {
      write(Level::Warn, &format!("reading the sent theme: {err}"));
   }
   if account::has_full_nitro() {
      return RequestVerdict::Keep;
   }
   match theme::without_theme(&settings) {
      Ok(Some(stripped)) => {
         if !json.set("settings", &format!("\"{stripped}\"")) {
            write(Level::Warn, "keeping the theme on this device: the settings could not be changed");
         }
      },
      Ok(None) => {},
      Err(err) => write(Level::Warn, &format!("keeping the theme on this device: {err}")),
   }
   RequestVerdict::Keep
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
   if options.appearance {
      let id = user.and_then(|user| user.get("id")?.unsigned());
      theme::restore_at_start(ready, id);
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
   version: "0.9.1",
   min_velacord: "2026.12.22.0400",
   author: "Velacord", enabled: false
)]
impl Plugin for Fakenitro {
   async fn account_switched(user: u64) {
      account::switched(user).await;
   }

   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut events = vec![
         intercept(Hook::Message.into(), Event::MessageCreate.name(), all)?,
         intercept(Hook::Message.into(), Event::MessageUpdate.name(), all)?,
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
         match intercept(hook.into(), event, all) {
            Ok(kept) => events.push(kept),
            Err(err) => write(Level::Info, &format!("{event} can't be changed: {}", err.name())),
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
         match subscribe(hook.into(), event.name(), all) {
            Ok(kept) => events.push(kept),
            Err(err) => write(Level::Info, &format!("{} can't be watched: {}", event.name(), err.name())),
         }
      }

      let message = Hook::Message.into();
      let proto = Hook::SettingsProto.into();
      let route = |method: Method, endpoint: Endpoint| {
         Route {
            method: Some(method),
            endpoint,
         }
      };
      let path = |prefix: &str| {
         Endpoint::Path(PathPattern {
            prefix: prefix.to_owned(),
            suffix: None,
         })
      };
      let settings = "/users/@me/settings-proto/1";
      let interceptors = vec![
         intercept_requests(message, &route(Method::Post, Api::Messages.into())),
         intercept_requests(message, &route(Method::Patch, Api::Message.into())),
         intercept_requests(proto, &route(Method::Patch, path(settings))),
         intercept_requests(Hook::OwnAccount.into(), &route(Method::Patch, path("/users/@me"))),
         intercept_responses(message, &route(Method::Get, Api::Messages.into())),
         intercept_responses(message, &route(Method::Post, Api::Messages.into())),
         intercept_responses(message, &route(Method::Patch, Api::Message.into())),
         intercept_responses(message, &route(Method::Get, Api::Pins.into())),
         intercept_responses(message, &Route {
            method:   None,
            endpoint: Api::Search.into(),
         }),
         intercept_responses(Hook::Profile.into(), &route(Method::Get, Api::Profile.into())),
         intercept_responses(proto, &route(Method::Patch, path(settings))),
         intercept_responses(proto, &route(Method::Get, path(settings))),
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
         _send:         hook_send(message),
         _picks:        [hook_emoji_picks(message), hook_sticker_picks(message)],
      }));
      library::read_now();
      defer(Hook::Tier.into(), 0);
      account::sync_soon();
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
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

   async fn stopping() {
      account::sync_own(false, false).await;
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

   async fn emoji_action(tag: Hook, _emoji: PickedEmoji) {
      toast(menus::picker_row_pressed(tag));
   }

   async fn sticker_action(tag: Hook, _sticker: StickerItem) {
      toast(menus::picker_row_pressed(tag));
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

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let event = payload.json();
      match tag {
         Hook::GuildCreate => library::joined_server(&event),
         Hook::EmojisUpdate => library::changed_emojis(&event),
         Hook::StickersUpdate => library::changed_stickers(&event),
         Hook::ChannelCreate => library::new_channel(&event),
         Hook::UserUpdate => account::seen(&event),
         Hook::Ready => {
            if let Some(user) = event.get("user") {
               account::seen(&user);
            }
         },
         Hook::ReadySupplemental => {
            library::read_now();
            defer(Hook::Tier.into(), 0);
         },
         _ => {},
      }
   }

   fn rewrite(tag: Hook, payload: &Payload) -> rewrite_handler::Verdict {
      let options = Options::load();
      match tag {
         Hook::Ready => patch_ready(&payload.json()),
         Hook::UserUpdate => patch_user(&payload.json(), &options),
         Hook::SettingsPush => {
            if options.appearance {
               theme::restore_pushed(&payload.json(), account::user());
            }
         },
         Hook::Members => {
            if options.profile_extras {
               profile::dress_members(&payload.json());
            }
         },
         _ => {
            library::refresh();
            if let Some(message) = payload.message() {
               show::show(&message, &options);
            }
            if options.profile_extras {
               profile::dress_message(&payload.json());
            }
         },
      }
      rewrite_handler::Verdict::Keep
   }

   fn send(_tag: Hook, text: String, _place: Place) -> messages_handler::Verdict {
      defer(Hook::Tier.into(), 0);
      library::refresh();
      sending::before_sending(&text)
         .map_or(messages_handler::Verdict::Keep, messages_handler::Verdict::Replace)
   }

   fn emoji_picked(_tag: Hook, emoji: u64, place: Place) -> Option<String> {
      sending::emoji_picked(emoji, place)
   }

   fn sticker_picked(_tag: Hook, sticker: u64, place: Place) -> bool {
      sending::sticker_picked(sticker, place)
   }

   fn discord_request(tag: Hook, request: Request, body: &Body) -> RequestVerdict {
      match tag {
         Hook::SettingsProto => keep_theme_here(body),
         Hook::OwnAccount => {
            if let Some(change) = body.json() {
               profile::keep_pictures_here(&change);
            }
            RequestVerdict::Keep
         },
         _ => {
            let is_new = matches!(request.method, Method::Post);
            if sending::change_message(request.channel, request.guild, is_new, body) {
               RequestVerdict::Drop
            } else {
               RequestVerdict::Keep
            }
         },
      }
   }

   async fn discord_rewrite_response(
      tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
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
               profile::dress(&body.json()?).await;
            }
         },
         _ => {
            if options.profile_extras {
               for message in body.messages() {
                  profile::dress_message(&message.json());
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
      for hook in PLAIN_HOOKS.into_iter().chain([Hook::Page(0), Hook::Page(107)]) {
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
         let bytes = (0..length).map(|byte| byte.wrapping_mul(37)).collect::<Vec<_>>();
         assert_eq!(from_base64(&to_base64(&bytes)), Some(bytes));
      }
   }
}
