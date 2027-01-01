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
   account::AccountInFront,
   discord::{
      ApiFault,
      AppConsent,
   },
   fetch::{
      FetchTrouble,
      Headers,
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
      StoreTrouble,
   },
   update::{
      CoreUpdates,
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
pub enum WhereSoundIs {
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
pub struct BannerImage<'a> {
   pub round: bool,
   pub url:   &'a str,
}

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
   fn send(&self, request: &Request) -> Result<Response, FetchTrouble>;
   fn query(&self, file: &Path, sql: &str, values: &[String]) -> Result<Rows, StoreTrouble>;
   fn discord(
      &self,
      method: &str,
      path: &str,
      headers: Headers,
      body: Vec<u8>,
   ) -> Result<Response, ApiFault>;
   fn authorize(&self, request: &AppConsent) -> Result<String, ApiFault>;

   fn command(&self, _: &str, _: &str) -> Result<String, ApiFault> {
      Err(ApiFault::NoCommands)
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

   fn account_in_front(&self) -> AccountInFront {
      AccountInFront::Untracked
   }

   fn core_updates(&self) -> CoreUpdates {
      CoreUpdates::ByHand
   }

   fn hint_on_core_update(&self) -> &'static str {
      "start Velacord again to get the update"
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
      fn message_on_screen(message: u64) -> Option<Arc<str>>;
      fn here() -> Here;

      fn ahead_of_plugins(home: &Path);
      fn plugin_list_changed();
      fn plugin_stopped(plugin: &str);
      fn renew_core(slot: Slot, version: &str, update: &Update);
      fn build_of_discord() -> Option<String>;
      fn about() -> Vec<(&'static str, String)>;
      fn logged(target: &str);
      fn route(request: &remote::Request) -> Option<remote::Reply>;
      fn routes() -> &'static str;

      fn banner(plugin: &str, title: &str, body: Option<&str>, sticky: bool, picture: Option<BannerImage<'_>>);
      fn refresh_button(id: u64, button: &ButtonParts);
      fn unmount(id: u64);
      fn free_shortcut(id: u64);
      fn put_panel_up(id: u64, panel: Option<&PanelPlan>);
      fn take_panel_down(id: u64);
      fn refresh_page(id: u64, page: &PagePlan);
      fn take_page_down(id: u64);

      fn plugin_command_left(id: u64);
      fn hints_removed(id: u64);
      fn pickers(picker: Picker, on: bool);
      fn plugin_action_left(action: &PluginAction);
      fn emoji_action_removed(action: &WasmEmojiAction);
      fn gif_row_removed(action: &GifRow);
      fn sticker_action_removed(action: &WasmStickerAction);
      fn plugin_tab_left(tab: &PluginTab);
      fn mark_added(decorator: &WasmMark);
      fn mark_removed(decorator: &WasmMark);
      fn redecorate(decorator: &WasmMark, only: Option<u64>);

      fn list_abilities(list: SideList) -> Abilities;
      fn list_is_new(list: SideList);
      fn dm_layouts() -> bool;
      fn watch_dm_menus(on: bool);
      fn dm_menu_channel() -> Option<u64>;

      fn release_hold(holding: Holding);
      fn look_dropped(id: u64);
      fn shows_desktop() -> bool;
      fn bends() -> bool;
      fn set_blurred(message: u64, blurred: bool);
      fn messages_changed();
      fn set_picker(active: bool) -> bool;
      fn show_picked_areas(shown: bool);
      fn clear_picked_areas();
      fn set_image_zoom(lens: Option<ZoomLens>) -> bool;
      fn image_zoom_lens() -> Option<ZoomLens>;

      fn window_focused() -> Option<bool>;
      fn window_minimized() -> Option<bool>;
      fn bring_to_front();
      fn idle_ms() -> Option<u32>;
      fn memory_use() -> Option<MemoryUse>;
      fn running_programs(names: &[String]) -> Vec<String>;
      fn free_global_shortcut(id: u64);
      fn close_cover(id: u64);
      fn answer_lock(id: u64, text: &str, mood: LockMood);
      fn open_lock(id: u64);
      fn set_stream_key(id: u64, key: String);
      fn end_text_stream(id: u64);

      fn stop_audio(plugin: &str);
      fn set_volume_boost(factor: f32) -> bool;
      fn record_microphone(plugin: &str, on: bool);
      fn end_recording(plugin: &str);
      fn recordings_folder() -> String;
      fn screens() -> Vec<(String, String)>;
      fn front_window() -> Option<String>;
      fn clear_activity(plugin: &str);
      fn keep_activity_first(plugin: &str, on: bool);
   }

   refused_unless_built! {
      fn put_button(plugin: &str, slot: ButtonSpot, id: u64, button: &ButtonParts) -> Result<(), Denied>;
      fn dress_folder(id: u64, folder: u64, url: &str) -> Result<(), Denied>;
      fn claim_shortcut(id: u64, shortcut: ShortcutPlan) -> Result<(), Denied>;
      fn panels_by_user() -> Result<(), Denied>;
      fn open_page(id: u64, page: &PagePlan) -> Result<(), Denied>;
      fn page_command(control: PageCommand) -> Result<(), Denied>;
      fn choose(title: Option<&str>, message: Option<&str>, options: &[LookOfRow]) -> Result<Option<u32>, Denied>;
      fn profile_cards() -> Result<(), Denied>;
      fn copy(text: &str) -> Result<(), Denied>;
      fn follow_link(url: &str) -> Result<(), Denied>;

      fn write_in_composer(text: &str) -> Result<(), Denied>;
      fn composer_keys(on: bool) -> Result<(), Denied>;
      fn composer_pastes(on: bool) -> Result<(), Denied>;
      fn plugin_command_came(command: &PluginCommand) -> Result<(), CommandDenied>;
      fn hints_added(completions: WasmHints) -> Result<(), Denied>;
      fn plugin_action_came(action: &PluginAction) -> Result<(), Denied>;
      fn emoji_action_added(action: &WasmEmojiAction) -> Result<(), Denied>;
      fn gif_row_added(action: &GifRow) -> Result<(), Denied>;
      fn sticker_action_added(action: &WasmStickerAction) -> Result<(), Denied>;
      fn watch_double_taps(on: bool) -> Result<(), Denied>;
      fn plugin_tab_came(tab: &PluginTab) -> Result<(), Denied>;
      fn fill_tab(tab: &PluginTab, user: u64, id: u64, page: &PagePlan) -> Result<(), Denied>;

      fn take(plugin: &str, tweak: Tweak) -> Result<Holding, Denied>;
      fn hide(plugin: &str, id: &str) -> Result<Holding, Denied>;
      fn hide_from_capture(on: bool) -> Result<(), Denied>;
      fn trim_memory() -> Result<(), Denied>;
      fn restart_in_background() -> Result<(), Denied>;
      fn claim_global_shortcut(id: u64, shortcut: ShortcutPlan) -> Result<(), Denied>;
      fn show_cover(id: u64, look: CoverLook) -> Result<(), Denied>;
      fn show_lock(id: u64, face: &LockFace) -> Result<(), Denied>;

      fn restart() -> Result<(), LookDenied>;
      fn wear_look(id: u64, by: Wearer<'_>, look: &Look) -> Result<(), LookDenied>;
      fn themes() -> Result<Vec<ThemeFacts>, LookDenied>;
      fn show_theme_folder() -> Result<(), LookDenied>;
      fn set_face(plugin: &str, face: Face) -> Result<(), LookDenied>;
      fn fonts_here() -> Result<Vec<String>, LookDenied>;
      fn add_font(into: &Path, link: &str) -> Result<String, LookDenied>;
      fn import_font(plugin: &str) -> Result<bool, LookDenied>;
      fn get_emoji_style(into: &Path) -> Result<u32, LookDenied>;
      fn pick_picture(into: &Path) -> Result<Option<String>, LookDenied>;
      fn edit_layout(pieces: &[ScreenPiece]) -> Result<Option<Vec<ScreenPiece>>, LookDenied>;
      fn import_design(into: &Path) -> Result<Option<ImportedDesign>, LookDenied>;
      fn export_design(from: &Path, name: &str, design: &str, pictures: &[String]) -> Result<bool, LookDenied>;

      fn play_sound(plugin: &str, sound: WhereSoundIs, volume: u8) -> Result<(), AudioRefusal>;
      fn speak(plugin: &str, text: &str, volume: u8, rate: i8) -> Result<(), AudioRefusal>;
      fn watch_voice_entry(on: bool) -> Result<(), Denied>;
      fn enter_voice(channel: u64) -> Result<(), VoiceRefusal>;
      fn start_sharing(source: &str) -> Result<(), ShareRefusal>;
      fn stop_sharing(key: &str) -> Result<(), ShareRefusal>;
      fn start_recording(plugin: &str, seconds: u32, microphone: bool) -> Result<(), RecordingRefusal>;
      fn save_recording(plugin: &str) -> Result<String, RecordingRefusal>;
      fn pick_recordings_folder() -> Result<String, RecordingRefusal>;
      fn open_in_client(link: &str) -> Result<(), NavigationRefusal>;
      fn show_activity(plugin: &str, application: u64, activity: &Json) -> Result<(), PresenceRefusal>;
   }
}
