use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::Mutex,
   time::Instant,
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   Error,
   Plugin,
   Started,
};
use phoenix_sigs::registry::EventTable;

#[expect(
   clippy::wildcard_imports,
   reason = "every part of this crate is installed here"
)]
use crate::*;
use crate::{
   Desktop,
   detour::X86_STUB,
   gate,
   health::{
      self,
      Kind,
      critical,
      feature,
      require,
   },
   located::{
      self,
      LazyMap,
   },
   switches::locked,
};

static PREPARED: Mutex<Option<Image<'static>>> = Mutex::new(None);

macro_rules! features {
   ($($(#[$when:meta])* $name:ident: $install:expr;)*) => {$(
      $(#[$when])*
      feature(stringify!($name), || $install);
   )*};
}

pub fn prepare(home: &Path) -> Result<(), Error> {
   phoenix_runtime::set_platform(&Desktop);
   safe_mode::decide(home);
   let image = phoenix_runtime::target()?;
   located::load(&image, home);
   let ix = LazyMap::new(&image);
   let started = Instant::now();
   located::prefetch(&ix);
   log::info!("locators: prefetch done in {:?}", started.elapsed());

   let connected = placed_together(|| {
      gate::open(&image, &ix, home);
      windows_and_menus(&image, &ix);
      lists_and_messages(&image, &ix, home);
      pictures_and_calls(&image, &ix);
      looks_and_system(&image, &ix);
      let connected = connection(&image, &ix);
      #[cfg(arm64_desktop)]
      feature("message_writer", || message::writer::install(&ix));
      connected
   });

   health::report_health();
   located::save();
   drop(ix);
   image.forget();
   connected?;
   *locked(&PREPARED) = Some(image);
   #[cfg(windows)]
   memory::start();
   Ok(())
}

fn placed_together<T>(install: impl FnOnce() -> T) -> T {
   let (installed, refused) = phoenix_hook::together(install);
   if let Some(first) = refused.first() {
      let reason = format!("{} hooks did not stay, the first: {first}", refused.len());
      health::record("hooks", Kind::Feature, Err(reason));
   }
   installed
}

pub fn only_lift_gate(home: &Path) -> Result<(), Error> {
   phoenix_runtime::set_platform(&Desktop);
   let image = phoenix_runtime::target()?;
   gate::open(&image, &LazyMap::new(&image), home);
   #[cfg(windows)]
   restart::redirect::install(&image);
   Ok(())
}

pub fn start(home: PathBuf, bundled: Vec<Plugin>) -> Result<Started, Error> {
   #[cfg(x86_desktop)]
   volume_boost::moved(&home);
   safe_mode::begin(&home);
   phoenix_runtime::lock_before_plugins(&home);
   #[cfg(windows)]
   system::keep_restore_clicks();
   mana_theme::read_saved(&home);
   phoenix_runtime::update::take_ready(&home, &home.join("plugins"));

   let prepared = locked(&PREPARED).take();
   if let Some(image) = prepared {
      return phoenix_runtime::start_with_hooks(image, home, &Desktop, bundled);
   }
   let started = connect_late()
      .and_then(|image| phoenix_runtime::start_with_hooks(image, home, &Desktop, bundled));
   if started.is_err() && !health::snapshot().worst_failures().is_empty() {
      recovery::start();
   }
   started
}

fn connect_late() -> Result<Image<'static>, Error> {
   let image = phoenix_runtime::target()?;
   placed_together(|| {
      phoenix_runtime::hook(&image)?;
      let ix = LazyMap::new(&image);
      discord::install(&image, &ix);
      gateway_send::install(&image, &ix);
      observers::install(&image, &ix);
      Ok::<_, Error>(())
   })?;
   Ok(image)
}

fn windows_and_menus(image: &Image<'static>, ix: &LazyMap<'_>) {
   #[cfg(windows)]
   feature("installed_build", || gate::only_newer_builds(image, ix));
   settings::install(image, ix);
   let has_builders = require(gpui::located(), "the builders of GPUI can't be read");
   critical("gpui", has_builders);
   let has_settings = require(
      settings::hooked(),
      "the section in User Settings can't be drawn",
   );
   critical("settings", has_settings);
   features! {
      #[cfg(windows)]
      restart: restart::redirect::install(image);
      staff: staff::prepare(ix);
   }
   #[cfg(windows)]
   modal::hook_redraw(ix);
   features! {
      #[cfg(any(x86_desktop, target_os = "macos"))]
      targeted_redraw: redraw::install(image, ix);
      #[cfg(x86_desktop)]
      picture_memory: picture_cache::install(ix);
   }
   modal::install(image, ix);
   features! {
      #[cfg(all(target_os = "linux", x86_desktop))]
      clipboard: clipboard::install(ix);
      #[cfg(any(x86_desktop, target_os = "macos"))]
      window_keys: window_keys::install(image, ix);
      #[cfg(any(x86_desktop, target_os = "macos"))]
      enter_to_send: enter_to_send::install(image, ix);
      modal_dismiss: modal::hook_dismiss(ix);
   }
   if X86_STUB {
      selectable::install(ix);
      border_scroll::install(ix);
   }
   let has_overlays = require(
      modal::hooked(),
      "nothing can be drawn on top, Workspace::render_overlays isn't followed",
   );
   health::record("notices", Kind::Feature, has_overlays.clone());
   critical("modal", has_overlays);
   features! {
      context_menu: context_menu::install(image, ix);
      gif_menu: gif_menu::install(image, ix);
      emoji_menu: emoji_menu::install(image, ix);
      completions: completions::install(image, ix);
      double_click: double_click::pane::install(ix);
      client_commands: client_commands::install(image, ix);
      builtin_commands: builtins::install(image, ix);
   }
}

fn lists_and_messages(
   image: &Image<'static>,
   ix: &LazyMap<'_>,
   #[cfg_attr(
      not(x86_desktop),
      expect(unused_variables, reason = "only the louder volume keeps a file here")
   )]
   home: &Path,
) {
   #[cfg(not(arm64_desktop))]
   let header = headers::locate(image, ix);
   features! {
      accessories: accessories::install(image, ix);
      #[cfg(x86_desktop)]
      mention_colors: mention_colors::install(image, ix);
      #[cfg(x86_desktop)]
      voice_colors: voice_colors::install(image, ix);
      #[cfg(x86_desktop)]
      image_zoom: image_zoom::install(image, ix);
      #[cfg(x86_desktop)]
      volume_boost: volume_boost::install(image, ix, home);
      #[cfg(all(windows, x86_desktop))]
      own_buttons: own_buttons::install(image, ix);
      roles_in_profile: switches::find_roles(ix);
      members: members::install(image, ix);
      channels: channels::install(image, ix);
   }
   #[cfg(not(arm64_desktop))]
   feature("headers", || headers::install(image, header));
   if X86_STUB {
      feature("message", || message::install(ix));
   }
   features! {
      #[cfg(arm64_desktop)]
      headers: headers::arm64::install(image, ix);
      counts: counts::install(image, ix);
      server_tooltip: server_tooltip::install(image, ix);
      folder_icons: folder_icons::install(image, ix);
      server_list: server_list::install(image, ix);
      #[cfg(all(windows, x86_desktop))]
      folders: folders::install(image, ix);
      #[cfg(x86_desktop)]
      dm_list: dm_list::install(image, ix);
      picture_viewer: picture_viewer::install(image, ix);
      #[cfg(x86_desktop)]
      favorite_media: favorite_media::install(image, ix);
      icons: icons::install(image, ix);
      emoji_style: emoji_style::install(image, ix);
      composer: switches::find_gift(ix);
      buttons_of_composer: composer::buttons::install(image, ix);
      gif_picker: gif_picker::install(image, ix);
      user_panel: user_panel::install(image, ix);
   }
   if X86_STUB {
      views::install(ix);
   }
   features! {
      spotify: switches::find_spotify(ix);
      sidebar: sidebar::install(image, ix);
      arrange: arrange::install(image, ix);
      forward: switches::find_forward(ix);
      profile_card: profile_card::install(ix);
      link_to_person: switches::find_unloaded_users(ix);
      reactions: reactions::install(ix);
      #[cfg(x86_desktop)]
      reaction_faces: reaction_faces::install(image, ix);
      super_reactions: super_reactions::install(image, ix);
      #[cfg(target_os = "linux")]
      titlebar: titlebar::install(image, ix);
      toolbar: toolbar::install(image, ix);
      badges: badges::install(image, ix);
   }
}

fn pictures_and_calls(image: &Image<'static>, ix: &LazyMap<'_>) {
   features! {
      emoji: emoji::install(image, ix);
      sticker: sticker::install(image, ix);
      sticker_icons: sticker_icons::install(image, ix);
      #[cfg(any(x86_desktop, arm64_desktop))]
      gif_paste: gif_paste::install(image, ix);
      #[cfg(all(windows, x86_desktop))]
      voice_request: voice_request::install(image, ix);
      #[cfg(any(x86_desktop, arm64_desktop))]
      join_calls: join_calls::install(image, ix);
      stream: stream::install(image, ix);
      stream_shape: stream::install_shape(image, ix);
      stream_upscale: upscale::install(image, ix);
      camera: camera::install(image, ix);
      #[cfg(windows)]
      go_live: go_live::install(ix);
      stream_codec: stream_codec::install(image, ix);
      #[cfg(any(windows, target_os = "linux"))]
      resend: resend::install(ix);
      #[cfg(all(target_os = "linux", x86_desktop))]
      wheel: wheel::install(image, ix);
      #[cfg(x86_desktop)]
      post_bar: post_bar::install(image, ix);
      #[cfg(x86_desktop)]
      above: above::install(ix);
      #[cfg(x86_desktop)]
      fade_times: fade_times::install(image, ix);
      #[cfg(x86_desktop)]
      reply_mention: reply_mention::install(image, ix);
      #[cfg(all(windows, x86_desktop))]
      hover_delete: hover_delete::install(image, ix);
      #[cfg(x86_desktop)]
      blur: blur::install(ix);
      call_bar: call_bar::install(image, ix);
      call_idle_dm: call_idle::hook_direct(image, ix);
      call_idle_afk: call_idle::hook_server_idle(image, ix);
      sound_level: sound_level::install(image, ix);
   }
}

fn looks_and_system(image: &Image<'static>, ix: &LazyMap<'_>) {
   features! {
      window_font: window_font::install(image, ix);
      text_end: text_end::install(image, ix);
      mana_theme: mana_theme::install(image, ix);
      window_theme: window_theme::install(image, ix);
      os_redraw: os::install(image, ix);
      #[cfg(target_os = "macos")]
      krisp: krisp::install(image);
      #[cfg(target_os = "linux")]
      shortcuts: shortcuts::linux::install();
   }
}

fn connection(image: &Image<'static>, ix: &LazyMap<'_>) -> Result<(), Error> {
   let known = located::get("registry::gateway", || {
      let found = EventTable::locate(image).map_err(|err| err.to_string())?;
      Ok(found.entries().to_vec())
   });
   let connected = known.map_or_else(
      |_| phoenix_runtime::hook(image).map(drop),
      |entries| {
         let registry = EventTable::from_entries(entries);
         phoenix_runtime::hook_found(image, registry).map(drop)
      },
   );
   critical(
      "gateway",
      connected.as_ref().copied().map_err(ToString::to_string),
   );
   connected?;
   features! {
      ready: ready::install(image, ix);
      ready_supplemental: ready::supplemental(image, ix);
      #[cfg(arm64_desktop)]
      direct_calls: redirect_calls(image);
   }
   discord::install(image, ix);
   let has_requests = require(discord::hooked(), "Discord's HTTP code isn't followed");
   critical("discord", has_requests);
   features! {
      gateway_send: gateway_send::install(image, ix);
      dispatch_watch: observers::install(image, ix);
      early_delete: accessories::install_optimistic_delete(image, ix);
      pending_delete: pending_delete::install(image, ix);
   }
   Ok(())
}

#[cfg(arm64_desktop)]
fn redirect_calls(image: &Image<'static>) {
   use phoenix_runtime::gateway;

   let detour = gateway::redirect_entry_or_call();
   let handlers = gateway::handlers();
   let hooked = handlers.iter().filter(|&&handler| {
      match unsafe { image.redirect_entry_else_calls(handler, detour) } {
         Ok(original) => {
            gateway::pass_to_handler(handler, original);
            true
         },
         Err(err) => {
            log::warn!("gateway: the handler at {handler:#x} can't be followed: {err}");
            false
         },
      }
   });
   let hooked = hooked.count();
   let all = handlers.len();
   log::info!("gateway: following {hooked} of {all} handlers for direct calls");
}
