use std::{
   env,
   ffi::c_void,
   fmt::Display,
   path::Path,
   sync::Arc,
};

use phoenix_hook::image::Image;
#[cfg(windows)] use phoenix_runtime::RecordingRefusal;
use phoenix_runtime::{
   AudioRefusal,
   BannerImage,
   ButtonParts,
   ButtonSpot,
   CommandDenied,
   CoverLook,
   Decoration,
   Denied,
   GifRow,
   Here,
   Holding,
   ImportedDesign,
   Look,
   LookDenied,
   LookOfRow,
   MemoryUse,
   NavigationRefusal,
   Notice,
   PageCommand,
   PagePlan,
   PanelPlan,
   Picker,
   Platform,
   PluginAction,
   PluginCommand,
   PluginTab,
   PresenceRefusal,
   ScreenPiece,
   ShortcutPlan,
   StreamRefusal,
   ThemeFacts,
   Tweak,
   WasmEmojiAction,
   WasmHints,
   WasmMark,
   WasmStickerAction,
   Wearer,
   WhereSoundIs,
   account::AccountInFront,
   discord::{
      ApiFault,
      AppConsent,
   },
   fetch::{
      FetchTrouble,
      Request,
      Response,
   },
   lists::{
      Abilities,
      SideList,
   },
   remote,
   store::{
      self,
      Rows,
      StoreTrouble,
   },
   update::{
      CoreUpdates,
      Slot,
      Update,
   },
};
#[cfg(windows)]
use phoenix_runtime::{
   LockFace,
   LockMood,
};
#[cfg(all(windows, x86_desktop))]
use phoenix_runtime::{
   ShareRefusal,
   VoiceRefusal,
};
#[cfg(x86_desktop)]
use phoenix_runtime::{
   ZoomLens,
   lists::{
      DmLayout,
      RuleError,
   },
};
use serde_json::Value as Json;

use crate::members::Place;
#[expect(
   clippy::wildcard_imports,
   reason = "every part of this crate answers plugins here"
)]
use crate::*;

mod about;
mod badge_question;
mod look;
mod mounted;
mod pages;
mod plain;
mod routes;
mod tweaks;
pub mod updates;
mod welcome;
mod whereabouts;

use plain::plain;

pub struct Desktop;

fn found(is_there: bool) -> Result<(), Denied> {
   is_there.then_some(()).ok_or(Denied::NotFoundInThisBuild)
}

fn failed(what: &str, err: &impl Display) -> Denied {
   log::warn!("{what}: {err}");
   Denied::Failed
}

fn redecorate(decoration: Decoration, only: Option<u64>) {
   match decoration {
      Decoration::ProfileSection => {},
      Decoration::ServerTooltip => server_tooltip::redecorate(only),
      #[cfg(x86_desktop)]
      Decoration::MentionName => mention_colors::redecorate(only),
      #[cfg(x86_desktop)]
      Decoration::ReactionFaces => reaction_faces::redecorate(only),
      #[cfg(not(x86_desktop))]
      Decoration::MentionName | Decoration::ReactionFaces => {},
      Decoration::AuthorName
      | Decoration::AuthorRole
      | Decoration::ChannelEnd
      | Decoration::ChannelStart
      | Decoration::NameSpot => {
         if let Some(place) = Place::of(decoration) {
            place.decorations().redecorate(only);
         }
      },
      Decoration::MessageContent
      | Decoration::MessageContentAbove
      | Decoration::MessageContentMarkup
      | Decoration::HeaderOfMessage
      | Decoration::MessageText => {
         if let Some(message) = only {
            context_menu::message_changed(message);
         }
         accessories::redecorate(only);
      },
   }
}

impl Platform for Desktop {
   fn started(&self, _: bool, _: &[String]) {
      welcome::started();
   }

   fn gateway(&self, store: *mut c_void) {
      unsafe { staff::apply(store) };
   }

   fn staff(&self, image: &'static Image<'static>) {
      staff::start(image);
   }

   fn store_owner(&self, store: *mut c_void, accounts: &[u64]) -> Option<u64> {
      unsafe { staff::owner(store, accounts) }
   }

   fn session_account(&self) -> Option<u64> {
      account_in_front::user()
   }

   fn account_in_front(&self) -> AccountInFront {
      whereabouts::account_in_front()
   }

   fn here(&self) -> Here {
      whereabouts::here()
   }

   fn send(&self, request: &Request) -> Result<Response, FetchTrouble> {
      fetch::send(request)
   }

   fn query(&self, file: &Path, sql: &str, values: &[String]) -> Result<Rows, StoreTrouble> {
      store::sqlite(file, sql, values)
   }

   fn discord(
      &self,
      method: &str,
      path: &str,
      headers: Vec<(String, String)>,
      body: Vec<u8>,
   ) -> Result<Response, ApiFault> {
      discord::send(method, path, headers, body)
   }

   fn authorize(&self, request: &AppConsent) -> Result<String, ApiFault> {
      discord::authorize(request)
   }

   fn command(&self, name: &str, request: &str) -> Result<String, ApiFault> {
      use client_commands::Error;

      let name = name.to_owned();
      client_commands::run(request).map_err(|err| {
         match err {
            Error::Pending => ApiFault::CommandPending { name },
            Error::Unavailable => ApiFault::NoCommands,
            Error::Reply => {
               ApiFault::Command {
                  name,
                  message: "the answer holds bytes that aren't text".to_owned(),
               }
            },
         }
      })
   }

   #[cfg(any(windows, target_os = "linux"))]
   fn resend_presence(&self) -> bool {
      resend::presence()
   }

   #[cfg(any(windows, target_os = "linux"))]
   fn resend_voice_state(&self) -> bool {
      resend::state_in_voice()
   }

   fn show_activity(
      &self,
      plugin: &str,
      application: u64,
      activity: &Json,
   ) -> Result<(), PresenceRefusal> {
      rich_presence::show(plugin, application, activity)
   }

   fn clear_activity(&self, plugin: &str) {
      rich_presence::clear(plugin);
   }

   fn keep_activity_first(&self, plugin: &str, on: bool) {
      rich_presence::keep_first(plugin, on);
   }

   fn refresh(&self) {
      settings::refresh();
   }

   fn plugin_list_changed(&self) {
      looks::watch_theme_plugins();
      settings::refresh();
   }

   fn notify(&self, notice: Notice<'_>) {
      updates::announce(&notice);
   }

   fn toast(&self, message: &str) {
      phoenix_ui_desktop::toast(&plain(message));
   }

   fn banner(
      &self,
      plugin: &str,
      title: &str,
      body: Option<&str>,
      sticky: bool,
      picture: Option<BannerImage<'_>>,
   ) {
      let picture = picture.map(|BannerImage { round, url }| {
         notices::Picture {
            round,
            url: url.to_owned(),
         }
      });
      let banner = notices::Notice {
         picture,
         title: plain(title),
         body: body.map(plain),
         stays_for: (!sticky).then_some(notices::DURATION),
         ..notices::Notice::plain(plugin, title, body)
      };
      if notices::show(banner).is_none() {
         phoenix_ui_desktop::notify(title, body);
      }
   }

   fn core_updates(&self) -> CoreUpdates {
      managed::loader().updates()
   }

   fn renew_core(&self, slot: Slot, version: &str, update: &Update) {
      updates::run(slot, version, update);
   }

   fn build_of_discord(&self) -> Option<String> {
      discord_version::installed()
   }

   fn about(&self) -> Vec<(&'static str, String)> {
      about::facts()
   }

   fn route(&self, request: &remote::Request) -> Option<remote::Reply> {
      routes::answer(request)
   }

   fn routes(&self) -> &'static str {
      routes::LIST
   }

   fn put_button(
      &self,
      _: &str,
      slot: ButtonSpot,
      id: u64,
      button: &ButtonParts,
   ) -> Result<(), Denied> {
      mounted::mount(id, slot, button)
   }

   fn refresh_button(&self, id: u64, button: &ButtonParts) {
      mounted::update(id, button);
   }

   fn unmount(&self, id: u64) {
      mounted::unmount(id);
   }

   fn dress_folder(&self, id: u64, folder: u64, url: &str) -> Result<(), Denied> {
      found(folder_icons::set(id, folder, url))
   }

   fn panels_by_user(&self) -> Result<(), Denied> {
      found(user_panel::hooked())
   }

   fn put_panel_up(&self, id: u64, panel: Option<&PanelPlan>) {
      match panel {
         Some(panel) => mounted::present_panel(id, panel),
         None => user_panel::remove(&[id]),
      }
   }

   fn take_panel_down(&self, id: u64) {
      user_panel::remove(&[id]);
   }

   fn open_page(&self, id: u64, page: &PagePlan) -> Result<(), Denied> {
      pages::open(id, page)
   }

   fn refresh_page(&self, id: u64, page: &PagePlan) {
      pages::update(id, page);
   }

   fn take_page_down(&self, id: u64) {
      pages::close(id);
   }

   fn page_command(&self, control: PageCommand) -> Result<(), Denied> {
      pages::can_draw(control)
   }

   fn choose(
      &self,
      title: Option<&str>,
      message: Option<&str>,
      options: &[LookOfRow],
   ) -> Result<Option<u32>, Denied> {
      Ok(pages::choose(title, message, options))
   }

   fn profile_cards(&self) -> Result<(), Denied> {
      found(profile_card::ready())
   }

   fn plugin_tab_came(&self, tab: &PluginTab) -> Result<(), Denied> {
      context_menu::plugin_tab_came(tab);
      Ok(())
   }

   fn plugin_tab_left(&self, tab: &PluginTab) {
      context_menu::plugin_tab_left(tab.id);
   }

   fn fill_tab(&self, _: &PluginTab, _: u64, id: u64, page: &PagePlan) -> Result<(), Denied> {
      pages::open(id, page)
   }

   fn plugin_action_came(&self, action: &PluginAction) -> Result<(), Denied> {
      if context_menu::supports(action.target) {
         context_menu::plugin_row_came(action);
         return Ok(());
      }
      Err(Denied::NotOnThisPlatform)
   }

   fn plugin_action_left(&self, action: &PluginAction) {
      context_menu::plugin_row_left(action.id);
   }

   fn emoji_action_added(&self, action: &WasmEmojiAction) -> Result<(), Denied> {
      emoji_menu::added(action)
   }

   fn emoji_action_removed(&self, action: &WasmEmojiAction) {
      emoji_menu::removed(action.id);
   }

   fn gif_row_added(&self, action: &GifRow) -> Result<(), Denied> {
      gif_menu::added(action)
   }

   fn gif_row_removed(&self, action: &GifRow) {
      gif_menu::removed(action.id);
   }

   fn sticker_action_added(&self, action: &WasmStickerAction) -> Result<(), Denied> {
      emoji_menu::sticker_added(action)
   }

   fn sticker_action_removed(&self, action: &WasmStickerAction) {
      emoji_menu::sticker_removed(action.id);
   }

   fn mark_added(&self, decorator: &WasmMark) {
      redecorate(decorator.decoration, None);
   }

   fn mark_removed(&self, decorator: &WasmMark) {
      redecorate(decorator.decoration, None);
   }

   fn redecorate(&self, decorator: &WasmMark, only: Option<u64>) {
      redecorate(decorator.decoration, only);
   }

   fn plugin_command_came(&self, command: &PluginCommand) -> Result<(), CommandDenied> {
      commands::add(command)
   }

   fn plugin_command_left(&self, id: u64) {
      commands::remove(id);
   }

   fn hints_added(&self, rows: WasmHints) -> Result<(), Denied> {
      completions::added(rows)
   }

   fn hints_removed(&self, id: u64) {
      completions::removed(id);
   }

   #[cfg(any(x86_desktop, arm64_desktop))]
   fn write_in_composer(&self, text: &str) -> Result<(), Denied> {
      composer::input::insert(self, text)
   }

   #[cfg(any(x86_desktop, target_os = "macos"))]
   fn composer_keys(&self, on: bool) -> Result<(), Denied> {
      composer_keys::keys(on)
   }

   #[cfg(any(x86_desktop, target_os = "macos"))]
   fn composer_pastes(&self, on: bool) -> Result<(), Denied> {
      composer_keys::pastes(on)
   }

   fn claim_shortcut(&self, id: u64, shortcut: ShortcutPlan) -> Result<(), Denied> {
      let key = shortcuts::name_of_key(&shortcut.key).ok_or(Denied::NotFoundInThisBuild)?;
      shortcuts::hold(id, ShortcutPlan { key, ..shortcut });
      Ok(())
   }

   fn free_shortcut(&self, id: u64) {
      shortcuts::release(id);
   }

   fn claim_global_shortcut(&self, id: u64, shortcut: ShortcutPlan) -> Result<(), Denied> {
      desk::claim_global_shortcut(id, &shortcut)
   }

   fn free_global_shortcut(&self, id: u64) {
      desk::free_global_shortcut(id);
   }

   fn watch_double_taps(&self, on: bool) -> Result<(), Denied> {
      double_click::set_active(on);
      Ok(())
   }

   fn take(&self, plugin: &str, tweak: Tweak) -> Result<Holding, Denied> {
      let id = holds::take(plugin, tweaks::hold_for(tweak)?);
      id.map(Holding::Tweak).ok_or(Denied::NotFoundInThisBuild)
   }

   fn hide(&self, plugin: &str, id: &str) -> Result<Holding, Denied> {
      let id = holds::take(plugin, tweaks::hidden(id)?);
      id.map(Holding::Hidden).ok_or(Denied::NotFoundInThisBuild)
   }

   fn release_hold(&self, holding: Holding) {
      let (Holding::Hidden(id) | Holding::Tweak(id)) = holding;
      holds::release(id);
   }

   fn pickers(&self, picker: Picker, on: bool) {
      match picker {
         Picker::Emoji => emoji::unlock(on),
         Picker::Sticker => sticker::set_active(on),
      }
   }

   fn list_abilities(&self, list: SideList) -> Abilities {
      let mut can = Abilities::default();
      match list {
         SideList::Channels => {
            can.mark = channels::hooked();
            can.fade = can.mark;
         },
         SideList::DirectMessages => can.mark = members::dm_names_hooked(),
         SideList::Members => can.mark = members::member_names_hooked(),
         SideList::Servers => can.hide = server_list::filters(),
      }
      can
   }

   fn list_is_new(&self, list: SideList) {
      match list {
         SideList::Channels => channels::plan_redraw(),
         SideList::DirectMessages | SideList::Members => Place::Members.redraw(),
         SideList::Servers => server_list::refilter(),
      }
   }

   #[cfg(x86_desktop)]
   fn dm_layouts(&self) -> bool {
      dm_list::hooked()
   }

   #[cfg(x86_desktop)]
   fn set_dm_layout(&self, layout: DmLayout) -> Result<(), RuleError> {
      dm_list::set_plan(layout)
   }

   #[cfg(x86_desktop)]
   fn watch_dm_menus(&self, on: bool) {
      dm_list::watch(on);
   }

   #[cfg(x86_desktop)]
   fn dm_menu_channel(&self) -> Option<u64> {
      dm_list::picked()
   }

   fn message_on_screen(&self, message: u64) -> Option<Arc<str>> {
      rows::json(message)
   }

   fn messages_changed(&self) {
      accessories::redraw();
   }

   fn set_blurred(&self, message: u64, blurred: bool) {
      accessories::set_blurred(message, blurred);
   }

   fn shows_desktop(&self) -> bool {
      crate::glass::is_possible()
   }

   fn bends(&self) -> bool {
      crate::glass::can_bend()
   }

   fn set_picker(&self, active: bool) -> bool {
      let ready = picker::ready();
      if ready {
         picker::set_picking(active);
      }
      ready
   }

   fn show_picked_areas(&self, shown: bool) {
      picker::set_shown(shown);
   }

   fn clear_picked_areas(&self) {
      picker::clear();
   }

   #[cfg(x86_desktop)]
   fn set_image_zoom(&self, lens: Option<ZoomLens>) -> bool {
      image_zoom::set_lens(lens)
   }

   #[cfg(x86_desktop)]
   fn image_zoom_lens(&self) -> Option<ZoomLens> {
      image_zoom::lens()
   }

   fn wear_look(&self, id: u64, by: Wearer<'_>, look: &Look) -> Result<(), LookDenied> {
      look::set(id, by, look)
   }

   fn look_dropped(&self, id: u64) {
      looks::release(&looks::Owner::Wasm(id));
   }

   fn themes(&self) -> Result<Vec<ThemeFacts>, LookDenied> {
      look::themes()
   }

   fn show_theme_folder(&self) -> Result<(), LookDenied> {
      look::open_themes();
      Ok(())
   }

   fn fonts_here(&self) -> Result<Vec<String>, LookDenied> {
      look::fonts()
   }

   fn add_font(&self, into: &Path, link: &str) -> Result<String, LookDenied> {
      look::add_font(into, link)
   }

   fn get_emoji_style(&self, into: &Path) -> Result<u32, LookDenied> {
      look::emoji_style(into)
   }

   fn pick_picture(&self, into: &Path) -> Result<Option<String>, LookDenied> {
      picture::pick(into).map_err(LookDenied::Failed)
   }

   fn edit_layout(&self, pieces: &[ScreenPiece]) -> Result<Option<Vec<ScreenPiece>>, LookDenied> {
      layout_edit::edit(pieces).map_err(LookDenied::Failed)
   }

   fn import_design(&self, into: &Path) -> Result<Option<ImportedDesign>, LookDenied> {
      design_file::import(into).map_err(LookDenied::Failed)
   }

   fn export_design(
      &self,
      from: &Path,
      name: &str,
      design: &str,
      pictures: &[String],
   ) -> Result<bool, LookDenied> {
      design_file::export(from, name, design, pictures).map_err(LookDenied::Failed)
   }

   fn restart(&self) -> Result<(), LookDenied> {
      recovery::restart().map_err(LookDenied::Failed)
   }

   fn restart_in_background(&self) -> Result<(), Denied> {
      system::restart_in_background()
   }

   fn window_focused(&self) -> Option<bool> {
      system::window_focused()
   }

   fn window_minimized(&self) -> Option<bool> {
      system::window_minimized()
   }

   fn bring_to_front(&self) {
      system::bring_to_front();
   }

   fn hide_from_capture(&self, on: bool) -> Result<(), Denied> {
      system::hide_from_capture(on)
   }

   fn idle_ms(&self) -> Option<u32> {
      system::idle_ms()
   }

   fn memory_use(&self) -> Option<MemoryUse> {
      system::memory_use()
   }

   fn trim_memory(&self) -> Result<(), Denied> {
      system::trim_memory()
   }

   fn running_programs(&self, names: &[String]) -> Vec<String> {
      system::running_programs(names)
   }

   fn copy(&self, text: &str) -> Result<(), Denied> {
      phoenix_ui_desktop::copy(text).map_err(|err| failed("copy", &err))
   }

   fn follow_link(&self, url: &str) -> Result<(), Denied> {
      phoenix_ui_desktop::follow_link(url).map_err(|err| failed(&format!("open {url}"), &err))
   }

   fn open_in_client(&self, link: &str) -> Result<(), NavigationRefusal> {
      let handed_over = env::current_exe().and_then(|client| system::open_in_client(&client, link));
      handed_over.map_err(|err| {
         log::warn!("navigation: could not hand {link} to the client: {err}");
         NavigationRefusal::Failed
      })
   }

   fn show_cover(&self, id: u64, look: CoverLook) -> Result<(), Denied> {
      desk::show_cover(id, look)
   }

   fn close_cover(&self, id: u64) {
      desk::close_cover(id);
   }

   #[cfg(windows)]
   fn show_lock(&self, id: u64, face: &LockFace) -> Result<(), Denied> {
      lock::show(id, face)
   }

   #[cfg(windows)]
   fn answer_lock(&self, id: u64, text: &str, mood: LockMood) {
      lock::answer(id, text, mood);
   }

   #[cfg(windows)]
   fn open_lock(&self, id: u64) {
      lock::open(id);
   }

   fn stream_text(&self, id: u64, text: String) -> Result<(), StreamRefusal> {
      desk::stream_text(id, text)
   }

   fn set_stream_key(&self, id: u64, key: String) {
      desk::set_stream_key(id, key);
   }

   fn end_text_stream(&self, id: u64) {
      desk::end_text_stream(id);
   }

   fn play_sound(&self, plugin: &str, sound: WhereSoundIs, volume: u8) -> Result<(), AudioRefusal> {
      audio::play(plugin, sound, volume)
   }

   fn speak(&self, plugin: &str, text: &str, volume: u8, rate: i8) -> Result<(), AudioRefusal> {
      audio::speak(plugin, text, volume, rate)
   }

   fn stop_audio(&self, plugin: &str) {
      audio::stop(plugin);
   }

   #[cfg(x86_desktop)]
   fn set_volume_boost(&self, factor: f32) -> bool {
      volume_boost::set_factor(factor)
   }

   #[cfg(any(x86_desktop, arm64_desktop))]
   fn watch_voice_entry(&self, on: bool) -> Result<(), Denied> {
      found(!on || join_calls::ready())?;
      join_calls::let_plugins_listen(on);
      Ok(())
   }

   #[cfg(all(windows, x86_desktop))]
   fn enter_voice(&self, channel: u64) -> Result<(), VoiceRefusal> {
      voice_request::join(channel)
   }

   #[cfg(all(windows, x86_desktop))]
   fn screens(&self) -> Vec<(String, String)> {
      share::screens()
   }

   #[cfg(all(windows, x86_desktop))]
   fn front_window(&self) -> Option<String> {
      share::front_window()
   }

   #[cfg(all(windows, x86_desktop))]
   fn start_sharing(&self, source: &str) -> Result<(), ShareRefusal> {
      share::start(source)
   }

   #[cfg(all(windows, x86_desktop))]
   fn stop_sharing(&self, key: &str) -> Result<(), ShareRefusal> {
      share::stop(key)
   }

   #[cfg(windows)]
   fn start_recording(
      &self,
      plugin: &str,
      seconds: u32,
      microphone: bool,
   ) -> Result<(), RecordingRefusal> {
      voice_buffer::start(plugin, seconds, microphone)
   }

   #[cfg(windows)]
   fn record_microphone(&self, plugin: &str, on: bool) {
      voice_buffer::set_microphone(plugin, on);
   }

   #[cfg(windows)]
   fn save_recording(&self, plugin: &str) -> Result<String, RecordingRefusal> {
      voice_buffer::save(plugin)
   }

   #[cfg(windows)]
   fn end_recording(&self, plugin: &str) {
      voice_buffer::stop(plugin);
   }

   #[cfg(windows)]
   fn recordings_folder(&self) -> String {
      voice_buffer::folder()
   }

   #[cfg(windows)]
   fn pick_recordings_folder(&self) -> Result<String, RecordingRefusal> {
      voice_buffer::pick_folder()
   }
}
