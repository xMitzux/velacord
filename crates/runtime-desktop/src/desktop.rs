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
   BannerPicture,
   ButtonSpec,
   ChoiceSpec,
   CommandRefusal,
   CoverLook,
   Decoration,
   Here,
   Holding,
   ImportedDesign,
   Look,
   LookError,
   MemoryUse,
   MountSlot,
   NavigationRefusal,
   Notice,
   PageControl,
   PageSpec,
   PanelSpec,
   Picker,
   Platform,
   PresenceRefusal,
   ScreenPiece,
   ShortcutSpec,
   SoundSource,
   StreamRefusal,
   ThemeInfo,
   Tweak,
   UiRefusal,
   WasmAction,
   WasmCommand,
   WasmCompletions,
   WasmDecorator,
   WasmEmojiAction,
   WasmGifAction,
   WasmStickerAction,
   WasmTab,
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
      SideList,
   },
   remote,
   store::{
      self,
      Rows,
      StoreError,
   },
   update::{
      LoaderUpdates,
      Slot,
      Update,
   },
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

fn found(is_there: bool) -> Result<(), UiRefusal> {
   is_there.then_some(()).ok_or(UiRefusal::NotFoundInThisBuild)
}

fn failed(what: &str, err: &impl Display) -> UiRefusal {
   log::warn!("{what}: {err}");
   UiRefusal::Failed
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
      | Decoration::MemberName => {
         if let Some(place) = Place::of(decoration) {
            place.decorations().redecorate(only);
         }
      },
      Decoration::MessageContent
      | Decoration::MessageContentAbove
      | Decoration::MessageContentMarkup
      | Decoration::MessageHeader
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

   fn staff(&self, image: &'static Image<'static>) {
      staff::start(image);
   }

   fn gateway(&self, store: *mut c_void) {
      unsafe { staff::apply(store) };
   }

   fn store_owner(&self, store: *mut c_void, accounts: &[u64]) -> Option<u64> {
      unsafe { staff::owner(store, accounts) }
   }

   fn session_account(&self) -> Option<u64> {
      front_account::user()
   }

   fn front_account(&self) -> FrontAccount {
      whereabouts::front_account()
   }

   fn here(&self) -> Here {
      whereabouts::here()
   }

   fn send(&self, request: &Request) -> Result<Response, FetchError> {
      fetch::send(request)
   }

   fn query(&self, file: &Path, sql: &str, values: &[String]) -> Result<Rows, StoreError> {
      store::sqlite(file, sql, values)
   }

   fn discord(
      &self,
      method: &str,
      path: &str,
      headers: Vec<(String, String)>,
      body: Vec<u8>,
   ) -> Result<Response, DiscordError> {
      discord::send(method, path, headers, body)
   }

   fn authorize(&self, request: &Authorization) -> Result<String, DiscordError> {
      discord::authorize(request)
   }

   fn command(&self, name: &str, request: &str) -> Result<String, DiscordError> {
      use client_commands::Error;

      let name = name.to_owned();
      client_commands::run(request).map_err(|err| {
         match err {
            Error::Pending => DiscordError::CommandPending { name },
            Error::Unavailable => DiscordError::NoCommands,
            Error::Reply => {
               DiscordError::Command {
                  name,
                  message: "the reply is not UTF-8".to_owned(),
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
      resend::voice_state()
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

   fn plugins_changed(&self) {
      looks::follow_theme_plugins();
      backdrop::check_soon();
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
      picture: Option<BannerPicture<'_>>,
   ) {
      let picture = picture.map(|BannerPicture { round, url }| {
         notices::Picture {
            round,
            url: url.to_owned(),
         }
      });
      let banner = notices::Notice {
         picture,
         title: plain(title),
         body: body.map(plain),
         duration: (!sticky).then_some(notices::DURATION),
         ..notices::Notice::plain(plugin, title, body)
      };
      if notices::show(banner).is_none() {
         phoenix_ui_desktop::notify(title, body);
      }
   }

   fn loader_updates(&self) -> LoaderUpdates {
      managed::loader().updates()
   }

   fn update_loader(&self, slot: Slot, version: &str, update: &Update) {
      updates::run(slot, version, update);
   }

   fn discord_build(&self) -> Option<String> {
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

   fn native_query(&self, what: &str) -> Option<String> {
      #[cfg(target_os = "linux")]
      if let Some(window) = what.strip_prefix("window-input:") {
         return shortcuts::linux::query_window_input(window);
      }
      let answer = match what {
         "draw-hooked" => gpui_theme::draw_hooked(),
         "frames" => frames::available(),
         _ => return None,
      };
      Some(answer.to_string())
   }

   fn mount_button(
      &self,
      _: &str,
      slot: MountSlot,
      id: u64,
      button: &ButtonSpec,
   ) -> Result<(), UiRefusal> {
      mounted::mount(id, slot, button)
   }

   fn update_button(&self, id: u64, button: &ButtonSpec) {
      mounted::update(id, button);
   }

   fn unmount(&self, id: u64) {
      mounted::unmount(id);
   }

   fn set_folder_icon(&self, id: u64, folder: u64, url: &str) -> Result<(), UiRefusal> {
      found(folder_icons::set(id, folder, url))
   }

   fn user_panels(&self) -> Result<(), UiRefusal> {
      found(user_panel::hooked())
   }

   fn show_user_panel(&self, id: u64, panel: Option<&PanelSpec>) {
      match panel {
         Some(panel) => mounted::show_panel(id, panel),
         None => user_panel::remove(&[id]),
      }
   }

   fn remove_user_panel(&self, id: u64) {
      user_panel::remove(&[id]);
   }

   fn open_page(&self, id: u64, page: &PageSpec) -> Result<(), UiRefusal> {
      pages::open(id, page)
   }

   fn update_page(&self, id: u64, page: &PageSpec) {
      pages::update(id, page);
   }

   fn close_page(&self, id: u64) {
      pages::close(id);
   }

   fn page_control(&self, control: PageControl) -> Result<(), UiRefusal> {
      pages::can_draw(control)
   }

   fn choose(
      &self,
      title: Option<&str>,
      message: Option<&str>,
      options: &[ChoiceSpec],
   ) -> Result<Option<u32>, UiRefusal> {
      Ok(pages::choose(title, message, options))
   }

   fn profile_cards(&self) -> Result<(), UiRefusal> {
      found(profile_card::ready())
   }

   fn tab_added(&self, tab: &WasmTab) -> Result<(), UiRefusal> {
      context_menu::tab_added(tab);
      Ok(())
   }

   fn tab_removed(&self, tab: &WasmTab) {
      context_menu::tab_removed(tab.id);
   }

   fn show_tab(&self, _: &WasmTab, _: u64, id: u64, page: &PageSpec) -> Result<(), UiRefusal> {
      pages::open(id, page)
   }

   fn action_added(&self, action: &WasmAction) -> Result<(), UiRefusal> {
      if context_menu::supports(action.target) {
         context_menu::wasm_added(action);
         return Ok(());
      }
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn action_removed(&self, action: &WasmAction) {
      context_menu::wasm_removed(action.id);
   }

   fn emoji_action_added(&self, action: &WasmEmojiAction) -> Result<(), UiRefusal> {
      emoji_menu::added(action)
   }

   fn emoji_action_removed(&self, action: &WasmEmojiAction) {
      emoji_menu::removed(action.id);
   }

   fn gif_action_added(&self, action: &WasmGifAction) -> Result<(), UiRefusal> {
      gif_menu::added(action)
   }

   fn gif_action_removed(&self, action: &WasmGifAction) {
      gif_menu::removed(action.id);
   }

   fn sticker_action_added(&self, action: &WasmStickerAction) -> Result<(), UiRefusal> {
      emoji_menu::sticker_added(action)
   }

   fn sticker_action_removed(&self, action: &WasmStickerAction) {
      emoji_menu::sticker_removed(action.id);
   }

   fn decorator_added(&self, decorator: &WasmDecorator) {
      redecorate(decorator.decoration, None);
   }

   fn decorator_removed(&self, decorator: &WasmDecorator) {
      redecorate(decorator.decoration, None);
   }

   fn redecorate(&self, decorator: &WasmDecorator, only: Option<u64>) {
      redecorate(decorator.decoration, only);
   }

   fn command_added(&self, command: &WasmCommand) -> Result<(), CommandRefusal> {
      commands::add(command)
   }

   fn command_removed(&self, id: u64) {
      commands::remove(id);
   }

   fn completions_added(&self, rows: WasmCompletions) -> Result<(), UiRefusal> {
      completions::added(rows)
   }

   fn completions_removed(&self, id: u64) {
      completions::removed(id);
   }

   #[cfg(any(x86_desktop, arm64_desktop))]
   fn insert_composer(&self, text: &str) -> Result<(), UiRefusal> {
      composer::input::insert(self, text)
   }

   #[cfg(any(x86_desktop, target_os = "macos"))]
   fn composer_keys(&self, on: bool) -> Result<(), UiRefusal> {
      composer_keys::keys(on)
   }

   #[cfg(any(x86_desktop, target_os = "macos"))]
   fn composer_pastes(&self, on: bool) -> Result<(), UiRefusal> {
      composer_keys::pastes(on)
   }

   fn add_shortcut(&self, id: u64, shortcut: ShortcutSpec) -> Result<(), UiRefusal> {
      let key = shortcuts::key_name(&shortcut.key).ok_or(UiRefusal::NotFoundInThisBuild)?;
      shortcuts::hold(id, ShortcutSpec { key, ..shortcut });
      Ok(())
   }

   fn remove_shortcut(&self, id: u64) {
      shortcuts::release(id);
   }

   fn add_global_shortcut(&self, id: u64, shortcut: ShortcutSpec) -> Result<(), UiRefusal> {
      desk::add_global_shortcut(id, &shortcut)
   }

   fn remove_global_shortcut(&self, id: u64) {
      desk::remove_global_shortcut(id);
   }

   fn double_taps(&self, on: bool) -> Result<(), UiRefusal> {
      double_click::set_active(on);
      Ok(())
   }

   fn take(&self, plugin: &str, tweak: Tweak) -> Result<Holding, UiRefusal> {
      let id = holds::take(plugin, tweaks::hold_for(tweak)?);
      id.map(Holding::Tweak).ok_or(UiRefusal::NotFoundInThisBuild)
   }

   fn hide(&self, plugin: &str, id: &str) -> Result<Holding, UiRefusal> {
      let id = holds::take(plugin, tweaks::hidden(id)?);
      id.map(Holding::Hidden)
         .ok_or(UiRefusal::NotFoundInThisBuild)
   }

   fn let_go(&self, holding: Holding) {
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

   fn list_changed(&self, list: SideList) {
      match list {
         SideList::Channels => channels::redraw_soon(),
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
      let headings = layout.headings.into_iter().map(|heading| {
         dm_list::Heading {
            id:        heading.id,
            title:     heading.title,
            color:     heading.color,
            at:        heading.at,
            collapsed: heading.collapsed,
         }
      });
      let plan = dm_list::Plan {
         headings: headings.collect(),
         hidden:   layout.hidden,
         order:    layout.order,
      };
      dm_list::set_plan(plan).map_err(|dm_list::PlanError::TooMany| RuleError::TooMany)
   }

   #[cfg(x86_desktop)]
   fn watch_dm_menus(&self, on: bool) {
      dm_list::watch(on);
   }

   #[cfg(x86_desktop)]
   fn dm_menu_channel(&self) -> Option<u64> {
      dm_list::picked()
   }

   fn drawn_message(&self, message: u64) -> Option<Arc<str>> {
      rows::json(message)
   }

   fn messages_changed(&self) {
      accessories::redraw();
   }

   fn set_blurred(&self, message: u64, blurred: bool) {
      accessories::set_blurred(message, blurred);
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

   fn request_frames(&self) {
      os::request_frames();
   }

   fn animate_frames(&self, on: bool) -> bool {
      frames::set_animating(on)
   }

   fn present_again(&self, pace_with_display: bool) {
      frames::present_again(pace_with_display);
   }

   fn backdrop_changed(&self) {
      backdrop::changed();
   }

   fn set_look(&self, id: u64, look: &Look) -> Result<(), LookError> {
      look::set(id, look)
   }

   fn drop_look(&self, id: u64) {
      looks::release(&looks::Owner::Wasm(id));
   }

   fn themes(&self) -> Result<Vec<ThemeInfo>, LookError> {
      look::themes()
   }

   fn open_themes_folder(&self) -> Result<(), LookError> {
      look::open_themes();
      Ok(())
   }

   fn font_families(&self) -> Result<Vec<String>, LookError> {
      look::fonts()
   }

   fn add_font(&self, into: &Path, link: &str) -> Result<String, LookError> {
      look::add_font(into, link)
   }

   fn get_emoji_style(&self, into: &Path) -> Result<u32, LookError> {
      look::emoji_style(into)
   }

   fn pick_picture(&self, into: &Path) -> Result<Option<String>, LookError> {
      picture::pick(into).map_err(LookError::Failed)
   }

   fn edit_layout(&self, pieces: &[ScreenPiece]) -> Result<Option<Vec<ScreenPiece>>, LookError> {
      layout_edit::edit(pieces).map_err(LookError::Failed)
   }

   fn import_design(&self, into: &Path) -> Result<Option<ImportedDesign>, LookError> {
      design_file::import(into).map_err(LookError::Failed)
   }

   fn export_design(
      &self,
      from: &Path,
      name: &str,
      design: &str,
      pictures: &[String],
   ) -> Result<bool, LookError> {
      design_file::export(from, name, design, pictures).map_err(LookError::Failed)
   }

   fn restart(&self) -> Result<(), LookError> {
      recovery::restart().map_err(LookError::Failed)
   }

   fn restart_in_background(&self) -> Result<(), UiRefusal> {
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

   fn hide_from_capture(&self, on: bool) -> Result<(), UiRefusal> {
      system::hide_from_capture(on)
   }

   fn idle_ms(&self) -> Option<u32> {
      system::idle_ms()
   }

   fn memory_use(&self) -> Option<MemoryUse> {
      system::memory_use()
   }

   fn trim_memory(&self) -> Result<(), UiRefusal> {
      system::trim_memory()
   }

   fn running_programs(&self, names: &[String]) -> Vec<String> {
      system::running_programs(names)
   }

   fn copy(&self, text: &str) -> Result<(), UiRefusal> {
      phoenix_ui_desktop::copy(text).map_err(|err| failed("copy", &err))
   }

   fn open_url(&self, url: &str) -> Result<(), UiRefusal> {
      phoenix_ui_desktop::open_url(url).map_err(|err| failed(&format!("open {url}"), &err))
   }

   fn open_in_client(&self, link: &str) -> Result<(), NavigationRefusal> {
      let handed_over = env::current_exe().and_then(|client| system::open_in_client(&client, link));
      handed_over.map_err(|err| {
         log::warn!("navigation: could not hand {link} to the client: {err}");
         NavigationRefusal::Failed
      })
   }

   fn show_cover(&self, id: u64, look: CoverLook) -> Result<(), UiRefusal> {
      desk::show_cover(id, look)
   }

   fn close_cover(&self, id: u64) {
      desk::close_cover(id);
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

   fn play_sound(&self, plugin: &str, sound: SoundSource, volume: u8) -> Result<(), AudioRefusal> {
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
   fn voice_joins(&self, on: bool) -> Result<(), UiRefusal> {
      found(!on || voice_join::ready())?;
      voice_join::set_wasm_active(on);
      Ok(())
   }

   #[cfg(all(windows, x86_desktop))]
   fn join_voice(&self, channel: u64) -> Result<(), VoiceRefusal> {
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
   fn share_screen(&self, source: &str) -> Result<(), ShareRefusal> {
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
   fn stop_recording(&self, plugin: &str) {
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
