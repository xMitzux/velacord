use std::{
   env::consts,
   ffi::c_void,
   path::{
      Path,
      PathBuf,
   },
   sync::Arc,
};

use phoenix_hook::image::Image;
use serde_json::Value as Json;

use crate::{
   account::FrontAccount,
   discord::{
      Authorization,
      DiscordError,
   },
   fetch::{
      FetchError,
      Request,
      Response,
   },
   lists::{
      Abilities,
      DmLayout,
      RuleError,
      SideList,
   },
   remote,
   store::{
      Rows,
      StoreError,
   },
   update::{
      LoaderUpdates,
      Slot,
      Update,
   },
};

mod controls;
mod decorations;
mod entries;
mod looks;
mod pages;
mod refusals;
mod tweaks;

pub use self::{
   controls::*,
   decorations::*,
   entries::*,
   looks::*,
   pages::*,
   refusals::*,
   tweaks::*,
};

#[derive(Clone, Debug)]
pub enum SoundSource {
   File(PathBuf),
   Bytes(Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryUse {
   pub total_mb:  u32,
   pub window_mb: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Here {
   pub guild:   Option<String>,
   pub channel: Option<String>,
}

pub enum Notice<'a> {
   PluginsUpdated(&'a [String]),
   UpdateAvailable(&'a Update),
}

#[derive(Clone, Copy, Debug)]
pub struct BannerPicture<'a> {
   pub round: bool,
   pub url:   &'a str,
}

type Headers = Vec<(String, String)>;

macro_rules! refused_unless_built {
   ($(fn $name:ident($($arg:ident: $kind:ty),*) -> Result<$good:ty, $why:ty>;)*) => {$(
      fn $name(&self, $(_: $kind),*) -> Result<$good, $why> {
         Err(<$why>::NotOnThisPlatform)
      }
   )*};
}

macro_rules! nothing_unless_built {
   ($(fn $name:ident($($arg:ident: $kind:ty),*) $(-> $good:ty)?;)*) => {$(
      fn $name(&self, $(_: $kind),*) $(-> $good)? {
         Default::default()
      }
   )*};
}

pub trait Platform: Sync {
   fn send(&self, request: &Request) -> Result<Response, FetchError>;
   fn query(&self, file: &Path, sql: &str, values: &[String]) -> Result<Rows, StoreError>;
   fn discord(
      &self,
      method: &str,
      path: &str,
      headers: Headers,
      body: Vec<u8>,
   ) -> Result<Response, DiscordError>;
   fn authorize(&self, request: &Authorization) -> Result<String, DiscordError>;

   fn command(&self, _: &str, _: &str) -> Result<String, DiscordError> {
      Err(DiscordError::NoCommands)
   }

   fn staff(&self, image: &'static Image<'static>);
   fn gateway(&self, store: *mut c_void);
   fn started(&self, first_run: bool, plugins: &[String]);

   fn refresh(&self);
   fn toast(&self, message: &str);
   fn notify(&self, notice: Notice<'_>);

   fn host(&self) -> (&'static str, &'static str) {
      (consts::OS, consts::ARCH)
   }

   fn front_account(&self) -> FrontAccount {
      FrontAccount::Untracked
   }

   fn loader_updates(&self) -> LoaderUpdates {
      LoaderUpdates::ByHand
   }

   fn loader_update_hint(&self) -> &'static str {
      "restart Velacord to update"
   }

   fn stream_text(&self, _: u64, _: String) -> Result<(), StreamRefusal> {
      Err(StreamRefusal::Unavailable)
   }

   fn set_dm_layout(&self, _: DmLayout) -> Result<(), RuleError> {
      Ok(())
   }

   nothing_unless_built! {
      fn session_account() -> Option<u64>;
      fn store_owner(store: *mut c_void, accounts: &[u64]) -> Option<u64>;
      fn resend_voice_state() -> bool;
      fn resend_presence() -> bool;
      fn rewritten(original: String, shown: String);
      fn drawn_message(message: u64) -> Option<Arc<str>>;
      fn here() -> Here;

      fn before_plugins(home: &Path);
      fn plugins_changed();
      fn plugin_stopped(plugin: &str);
      fn update_loader(slot: Slot, version: &str, update: &Update);
      fn discord_build() -> Option<String>;
      fn about() -> Vec<(&'static str, String)>;
      fn logged(target: &str);
      fn route(request: &remote::Request) -> Option<remote::Reply>;
      fn routes() -> &'static str;
      fn native_query(what: &str) -> Option<String>;

      fn banner(plugin: &str, title: &str, body: Option<&str>, sticky: bool, picture: Option<BannerPicture<'_>>);
      fn update_button(id: u64, button: &ButtonSpec);
      fn unmount(id: u64);
      fn remove_shortcut(id: u64);
      fn show_user_panel(id: u64, panel: Option<&PanelSpec>);
      fn remove_user_panel(id: u64);
      fn update_page(id: u64, page: &PageSpec);
      fn close_page(id: u64);

      fn command_removed(id: u64);
      fn completions_removed(id: u64);
      fn pickers(picker: Picker, on: bool);
      fn action_removed(action: &WasmAction);
      fn emoji_action_removed(action: &WasmEmojiAction);
      fn gif_action_removed(action: &WasmGifAction);
      fn sticker_action_removed(action: &WasmStickerAction);
      fn tab_removed(tab: &WasmTab);
      fn decorator_added(decorator: &WasmDecorator);
      fn decorator_removed(decorator: &WasmDecorator);
      fn redecorate(decorator: &WasmDecorator, only: Option<u64>);

      fn list_abilities(list: SideList) -> Abilities;
      fn list_changed(list: SideList);
      fn dm_layouts() -> bool;
      fn watch_dm_menus(on: bool);
      fn dm_menu_channel() -> Option<u64>;

      fn let_go(holding: Holding);
      fn drop_look(id: u64);
      fn set_blurred(message: u64, blurred: bool);
      fn messages_changed();
      fn set_picker(active: bool) -> bool;
      fn show_picked_areas(shown: bool);
      fn clear_picked_areas();
      fn set_image_zoom(lens: Option<ZoomLens>) -> bool;
      fn image_zoom_lens() -> Option<ZoomLens>;
      fn request_frames();
      fn animate_frames(on: bool) -> bool;
      fn present_again(pace_with_display: bool);
      fn backdrop_changed();

      fn window_focused() -> Option<bool>;
      fn window_minimized() -> Option<bool>;
      fn bring_to_front();
      fn idle_ms() -> Option<u32>;
      fn memory_use() -> Option<MemoryUse>;
      fn running_programs(names: &[String]) -> Vec<String>;
      fn remove_global_shortcut(id: u64);
      fn close_cover(id: u64);
      fn set_stream_key(id: u64, key: String);
      fn end_text_stream(id: u64);

      fn stop_audio(plugin: &str);
      fn set_volume_boost(factor: f32) -> bool;
      fn record_microphone(plugin: &str, on: bool);
      fn stop_recording(plugin: &str);
      fn recordings_folder() -> String;
      fn screens() -> Vec<(String, String)>;
      fn front_window() -> Option<String>;
      fn clear_activity(plugin: &str);
      fn keep_activity_first(plugin: &str, on: bool);
   }

   refused_unless_built! {
      fn mount_button(plugin: &str, slot: MountSlot, id: u64, button: &ButtonSpec) -> Result<(), UiRefusal>;
      fn set_folder_icon(id: u64, folder: u64, url: &str) -> Result<(), UiRefusal>;
      fn add_shortcut(id: u64, shortcut: ShortcutSpec) -> Result<(), UiRefusal>;
      fn user_panels() -> Result<(), UiRefusal>;
      fn open_page(id: u64, page: &PageSpec) -> Result<(), UiRefusal>;
      fn page_control(control: PageControl) -> Result<(), UiRefusal>;
      fn choose(title: Option<&str>, message: Option<&str>, options: &[ChoiceSpec]) -> Result<Option<u32>, UiRefusal>;
      fn profile_cards() -> Result<(), UiRefusal>;
      fn copy(text: &str) -> Result<(), UiRefusal>;
      fn open_url(url: &str) -> Result<(), UiRefusal>;

      fn insert_composer(text: &str) -> Result<(), UiRefusal>;
      fn composer_keys(on: bool) -> Result<(), UiRefusal>;
      fn composer_pastes(on: bool) -> Result<(), UiRefusal>;
      fn command_added(command: &WasmCommand) -> Result<(), CommandRefusal>;
      fn completions_added(completions: WasmCompletions) -> Result<(), UiRefusal>;
      fn action_added(action: &WasmAction) -> Result<(), UiRefusal>;
      fn emoji_action_added(action: &WasmEmojiAction) -> Result<(), UiRefusal>;
      fn gif_action_added(action: &WasmGifAction) -> Result<(), UiRefusal>;
      fn sticker_action_added(action: &WasmStickerAction) -> Result<(), UiRefusal>;
      fn double_taps(on: bool) -> Result<(), UiRefusal>;
      fn tab_added(tab: &WasmTab) -> Result<(), UiRefusal>;
      fn show_tab(tab: &WasmTab, user: u64, id: u64, page: &PageSpec) -> Result<(), UiRefusal>;

      fn take(plugin: &str, tweak: Tweak) -> Result<Holding, UiRefusal>;
      fn hide(plugin: &str, id: &str) -> Result<Holding, UiRefusal>;
      fn hide_from_capture(on: bool) -> Result<(), UiRefusal>;
      fn trim_memory() -> Result<(), UiRefusal>;
      fn restart_in_background() -> Result<(), UiRefusal>;
      fn add_global_shortcut(id: u64, shortcut: ShortcutSpec) -> Result<(), UiRefusal>;
      fn show_cover(id: u64, look: CoverLook) -> Result<(), UiRefusal>;

      fn restart() -> Result<(), LookError>;
      fn set_look(id: u64, look: &Look) -> Result<(), LookError>;
      fn themes() -> Result<Vec<ThemeInfo>, LookError>;
      fn open_themes_folder() -> Result<(), LookError>;
      fn set_face(plugin: &str, face: Face) -> Result<(), LookError>;
      fn font_families() -> Result<Vec<String>, LookError>;
      fn add_font(into: &Path, link: &str) -> Result<String, LookError>;
      fn import_font(plugin: &str) -> Result<bool, LookError>;
      fn get_emoji_style(into: &Path) -> Result<u32, LookError>;
      fn pick_picture(into: &Path) -> Result<Option<String>, LookError>;
      fn edit_layout(pieces: &[ScreenPiece]) -> Result<Option<Vec<ScreenPiece>>, LookError>;
      fn import_design(into: &Path) -> Result<Option<ImportedDesign>, LookError>;
      fn export_design(from: &Path, name: &str, design: &str, pictures: &[String]) -> Result<bool, LookError>;

      fn play_sound(plugin: &str, sound: SoundSource, volume: u8) -> Result<(), AudioRefusal>;
      fn speak(plugin: &str, text: &str, volume: u8, rate: i8) -> Result<(), AudioRefusal>;
      fn voice_joins(on: bool) -> Result<(), UiRefusal>;
      fn join_voice(channel: u64) -> Result<(), VoiceRefusal>;
      fn share_screen(source: &str) -> Result<(), ShareRefusal>;
      fn stop_sharing(key: &str) -> Result<(), ShareRefusal>;
      fn start_recording(plugin: &str, seconds: u32, microphone: bool) -> Result<(), RecordingRefusal>;
      fn save_recording(plugin: &str) -> Result<String, RecordingRefusal>;
      fn pick_recordings_folder() -> Result<String, RecordingRefusal>;
      fn open_in_client(link: &str) -> Result<(), NavigationRefusal>;
      fn show_activity(plugin: &str, application: u64, activity: &Json) -> Result<(), PresenceRefusal>;
   }
}
