#![cfg(any(windows, target_os = "macos", target_os = "linux"))]

#[cfg(x86_desktop)]
mod above;
mod accessories;
mod arrange;
mod picture;
#[cfg(all(target_os = "linux", x86_desktop))]
mod clipboard;
#[cfg(x86_desktop)]
mod picture_cache;
mod audio;
mod avatar_viewer;
mod backdrop;
mod badges;
#[cfg(x86_desktop)]
pub mod blur;
mod brand;
mod picker;
mod place;
#[cfg(x86_desktop)] mod image_zoom;
#[cfg(x86_desktop)] mod volume_boost;
#[cfg(all(windows, x86_desktop))] mod own_buttons;
#[cfg(x86_desktop)] mod reaction_faces;
#[cfg(windows)]
mod call_check;
mod builtins;
mod cache;
mod call_buttons;
mod camera;
mod call_idle;
mod channel_gate;
mod channel_line;
mod channels;
mod client_commands;
mod front_account;
mod commands;
mod completions;
mod composer;
mod config;
mod context_menu;
mod counts;
mod design_file;
mod desk;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod composer_keys;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod ctrl_enter;
mod discord;
mod discord_pins;
#[cfg(any(windows, target_os = "linux"))] mod discord_prompt;
#[cfg(any(windows, target_os = "linux"))] mod discord_update;
mod discord_version;
mod edge_scroll;
mod double_click;
mod emoji;
mod emoji_menu;
mod emoji_style;
#[cfg(x86_desktop)]
mod favorite_media;
mod fetch;
mod folder_icons;
#[cfg(all(windows, x86_desktop))]
mod folders;
mod forward;
#[cfg(windows)]
mod frame_limit;
mod frames;
mod gateway_send;
mod gif_menu;
#[cfg(any(x86_desktop, arm64_desktop))]
mod gif_paste;
mod gif_picker;
#[cfg(windows)]
mod go_live;
mod gpui;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod gpui_shortcuts;
mod gpui_font;
mod web_font;
mod gpui_theme;
mod headers;
mod health;
mod held_send;
mod holds;
mod image_metadata;
mod icons;
mod js;
#[cfg(target_os = "macos")]
mod krisp;
mod located;
mod layout;
mod layout_edit;
mod looks;
pub mod mana_theme;
mod managed;
mod markup;
mod image_server;
#[cfg(x86_desktop)]
mod dm_list;
mod members;
#[cfg(windows)]
mod memory;
#[cfg(x86_desktop)]
mod mention_colors;
#[cfg(x86_desktop)]
mod voice_colors;
mod message;
#[cfg(x86_desktop)]
mod message_fade;
#[cfg(x86_desktop)]
mod reply_ping;
#[cfg(all(windows, x86_desktop))]
mod hover_delete;
#[cfg(x86_desktop)]
mod post_bar;
mod modal;
mod notices;
mod observers;
mod onboarding;
mod os;
mod pending_delete;
mod profile_card;
mod reactions;
mod ready;
mod recovery;
mod removal;
#[cfg(any(windows, target_os = "linux"))]
mod resend;
#[cfg(any(x86_desktop, target_os = "macos"))]
mod redraw;
#[cfg(windows)]
mod restart;
mod roles;
mod rich_presence;
mod rows;
mod safe_mode;
mod selectable;
mod server_list;
mod server_tooltip;
mod settings;
mod shortcuts;
mod sidebar;
mod sound_volume;
mod spotify;
mod staff;
mod sticker;
mod sticker_icons;
mod system;
mod stream;
mod upscale;
mod super_reactions;
mod text_end;
#[cfg(target_os = "linux")]
mod titlebar;
mod toolbar;
mod user_link;
mod user_panel;
#[cfg(windows)]
#[path = "../../inject/src/channel.rs"]
mod channel;
#[cfg(windows)]
#[path = "../../inject/src/version_info.rs"]
mod version_info;
mod views;
#[cfg(any(x86_desktop, arm64_desktop))]
mod voice_join;
#[cfg(all(windows, x86_desktop))]
mod voice_request;
#[cfg(windows)]
mod voice_unblock;
#[cfg(windows)]
mod voice_buffer;
#[cfg(all(windows, x86_desktop))]
mod share;
mod stream_codec;
#[cfg(all(target_os = "linux", x86_desktop))] mod wheel;

use std::{
   cell::LazyCell,
   collections::HashMap,
   ffi::c_void,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Arc,
      LazyLock,
      Mutex,
      PoisonError,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   ButtonSpec,
   ButtonStyle,
   ChoiceSpec,
   Decoration,
   Error,
   Here,
   Holding,
   IconSpec,
   Look,
   LookError,
   MountSlot,
   Notice,
   PageEvent,
   PageControl,
   PageKind,
   PageNode,
   PageSpec,
   PanelSpec,
   Picker,
   Platform,
   Plugin,
   ShortcutSpec,
   Started,
   ThemeInfo,
   Tweak,
   UiRefusal,
   WasmAction,
   WasmCompletions,
   WasmDecorator,
   WasmEmojiAction,
   WasmGifAction,
   WasmStickerAction,
   WasmTab,
   account::FrontAccount,
   lists::{
      Abilities as ListAbilities,
      SideList,
   },
   discord::{
      Authorization,
      DiscordError,
   },
   fetch::{
      FetchError,
      Request,
      Response,
   },
   permissions::{
      Permission,
      Permissions,
   },
   remote::{
      self,
      Done,
   },
   store::{
      self,
      Rows,
      StoreError,
   },
};
use phoenix_sigs::registry::GatewayRegistry;
use rquickjs::{
   Ctx,
   Object,
};

use crate::{
   call_idle::Timer,
   composer::buttons,
   counts::Count,
   holds::Hold,
};
use crate::os::{
   DesktopOs,
   Os,
};

struct Desktop;

static MOUNTED: LazyLock<Mutex<HashMap<u64, MountSlot>>> = LazyLock::new(Mutex::default);

static PAGES: LazyLock<Mutex<HashMap<u64, u64>>> = LazyLock::new(Mutex::default);

const UPDATE_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

fn page_modal(id: u64, page: &PageSpec) -> modal::PageModalSpec {
   let mut root = page.root.clone();
   let mut sections = Vec::with_capacity(3);
   let main = root.children.last().filter(|_| page.dialog.is_none()).and_then(|last| {
      match &last.kind {
         PageKind::Button {
            label,
            style: ButtonStyle::Primary,
            disabled: false,
            ..
         } => Some((last.key, label.clone())),
         _ => None,
      }
   });
   if let Some((key, label)) = main {
      root.children.pop();
      sections.push(modal::ModalSection::Footer(vec![modal::ModalButton {
         label,
         danger: false,
         primary: true,
         on_press: Arc::new(move || {
            phoenix_runtime::wasm_page_event(id, PageEvent::Pressed(key));
         }),
      }]));
   }
   if let Some(dialog) = &page.dialog {
      sections.push(modal::ModalSection::Dialog {
         subtitle: dialog.subtitle.clone(),
         size:     dialog.size,
      });
      let mut buttons = Vec::new();
      if let Some(footer) = &dialog.footer {
         footer_buttons(id, footer, &mut buttons);
      }
      sections.push(modal::ModalSection::Footer(buttons));
   }
   sections.insert(0, modal::ModalSection::Tree {
      page: id,
      root,
      on_event: Arc::new(move |event| phoenix_runtime::wasm_page_event(id, event)),
   });
   modal::PageModalSpec {
      title: page.title.clone(),
      sections,
   }
}

fn footer_buttons(id: u64, node: &PageNode, buttons: &mut Vec<modal::ModalButton>) {
   if let PageKind::Button {
      label,
      style,
      active,
      disabled,
      ..
   } = &node.kind
   {
      let (key, disabled) = (node.key, *disabled);
      buttons.push(modal::ModalButton {
         label:    label.clone(),
         danger:   *style == ButtonStyle::Danger && !disabled,
         primary:  (*style == ButtonStyle::Primary || *active) && !disabled,
         on_press: Arc::new(move || {
            if !disabled {
               phoenix_runtime::wasm_page_event(id, PageEvent::Pressed(key));
            }
         }),
      });
   }
   for child in &node.children {
      footer_buttons(id, child, buttons);
   }
}

#[derive(serde::Deserialize)]
struct DialogRequest {
   title:     Option<String>,
   message:   Option<String>,
   text:      Option<String>,
   monospace: Option<bool>,
   highlight: Option<bool>,
   options:   Option<Vec<DialogItem>>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum DialogItem {
   Label(String),
   Item {
      label:  String,
      #[serde(default)]
      danger: bool,
   },
}

#[derive(serde::Serialize)]
struct DialogAnswer {
   index: i32,
}

#[derive(serde::Serialize)]
struct HealthReply {
   patches:        Vec<health::Patch>,
   window_seen:    bool,
   modal_rendered: bool,
}

pub(crate) const X86_CODE: bool = cfg!(target_arch = "x86_64");

unsafe fn typed<F: Copy>(hooked: Result<usize, phoenix_hook::Error>, what: &str) -> Option<F> {
   const { assert!(size_of::<F>() == size_of::<usize>()) };
   match hooked {
      Ok(orig) => Some(unsafe { std::mem::transmute_copy::<usize, F>(&orig) }),
      Err(err) => {
         log::warn!("{what}: {err}");
         None
      },
   }
}

pub(crate) unsafe fn hook<F: Copy>(
   image: &Image<'static>,
   target: usize,
   detour: usize,
   what: &str,
) -> Option<F> {
   unsafe { typed(image.hook_entry(target, detour), what) }
}

pub(crate) unsafe fn hook_call<F: Copy>(
   image: &Image<'static>,
   site: usize,
   detour: usize,
   what: &str,
) -> Option<F> {
   unsafe { typed(image.hook_call(site, &[], detour), what) }
}

pub(crate) unsafe fn hook_sret<F: Copy>(
   image: &Image<'static>,
   target: usize,
   detour: usize,
   what: &str,
) -> Option<F> {
   #[cfg(arm64_desktop)]
   let hooked = unsafe { image.hook_sret_entry(target, detour, None) };
   #[cfg(not(arm64_desktop))]
   let hooked = unsafe { image.hook_entry(target, detour) };
   unsafe { typed(hooked, what) }
}

pub(crate) fn sret_wrap(addr: usize) -> Result<usize, &'static str> {
   if X86_CODE {
      Ok(addr)
   } else {
      phoenix_hook::image::sret_caller(addr).ok_or("no memory for sret caller thunk")
   }
}

static PREPARED: Mutex<Option<(Image<'static>, &'static GatewayRegistry)>> = Mutex::new(None);

#[expect(clippy::too_many_lines, reason = "one line per feature, in install order")]
pub fn prepare(home: &Path) -> Result<(), Error> {
   use health::{
      critical,
      feature,
      require,
   };

   phoenix_runtime::set_platform(&Desktop);
   safe_mode::decide(home);
   let image = phoenix_runtime::target()?;
   located::load(&image, home);
   let ix = located::LazyIndex::new(&image);
   let prefetching = std::time::Instant::now();
   located::prefetch(&ix);
   log::info!("locators: prefetch done in {:?}", prefetching.elapsed());
   critical("access_gate", open_access_gate(&image, &ix));
   open_gate_extras(&image, &ix);
   match config::read(home) {
      Some(config) if config.patch_build_expiry => {
         feature("build_expiry", || remove_build_expiry(&image, &ix));
      },
      Some(_) => {},
      None => log::warn!(
         "launcher.conf exists but cannot be read, leaving build expiry as shipped"
      ),
   }
   #[cfg(windows)]
   feature("installed_build", || ignore_older_builds(&image, &ix));
   settings::install(&image, &ix);
   critical(
      "gpui",
      require(gpui::located(), "GPUI builders did not decode"),
   );
   critical(
      "settings",
      require(
         settings::hooked(),
         "the User Settings section render is not hooked",
      ),
   );
   #[cfg(windows)]
   feature("restart", || restart::install(&image));
   feature("staff", || staff::prepare(&ix));
   #[cfg(windows)]
   modal::install_redraw(&ix);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   feature("targeted_redraw", || redraw::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("picture_memory", || picture_cache::install(&ix));
   modal::install(&image, &ix);
   #[cfg(all(target_os = "linux", x86_desktop))]
   feature("clipboard", || clipboard::install(&ix));
   #[cfg(any(x86_desktop, target_os = "macos"))]
   feature("gpui_shortcuts", || gpui_shortcuts::install(&image, &ix));
   #[cfg(any(x86_desktop, target_os = "macos"))]
   feature("ctrl_enter", || ctrl_enter::install(&image, &ix));
   feature("modal_dismiss", || modal::install_dismiss(&ix));
   if X86_CODE {
      selectable::install(&ix);
      edge_scroll::install(&ix);
   }
   let modal = require(modal::hooked(), "Workspace::render_overlays is not hooked");
   health::record("notices", health::Kind::Feature, modal.clone());
   critical("modal", modal);
   feature("context_menu", || context_menu::install(&image, &ix));
   feature("gif_menu", || gif_menu::install(&image, &ix));
   feature("emoji_menu", || emoji_menu::install(&image, &ix));
   feature("completions", || completions::install(&image, &ix));
   feature("double_click", || double_click::pane::install(&ix));
   feature("client_commands", || client_commands::install(&image, &ix));
   feature("builtin_commands", || builtins::install(&image, &ix));
   let header = X86_CODE.then(|| headers::locate(&image, &ix));
   feature("accessories", || accessories::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("mention_colors", || mention_colors::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("voice_colors", || voice_colors::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("image_zoom", || image_zoom::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("volume_boost", || volume_boost::install(&image, &ix, home));
   #[cfg(all(windows, x86_desktop))]
   feature("own_buttons", || own_buttons::install(&image, &ix));
   feature("profile_roles", || roles::install(&ix));
   feature("members", || members::install(&image, &ix));
   feature("channels", || channels::install(&image, &ix));
   if let Some(header) = header {
      feature("headers", || headers::install(&image, header));
      feature("message", || message::install(&ix));
   } else {
      #[cfg(arm64_desktop)]
      feature("headers", || headers::arm64::install(&image, &ix));
   }
   feature("counts", || counts::install(&image, &ix));
   feature("server_tooltip", || server_tooltip::install(&image, &ix));
   feature("folder_icons", || folder_icons::install(&image, &ix));
   feature("server_list", || server_list::install(&image, &ix));
   #[cfg(all(windows, x86_desktop))]
   feature("folders", || folders::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("dm_list", || dm_list::install(&image, &ix));
   feature("avatar_viewer", || avatar_viewer::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("favorite_media", || favorite_media::install(&image, &ix));
   feature("icons", || icons::install(&image, &ix));
   feature("emoji_style", || emoji_style::install(&image, &ix));
   feature("composer", || composer::install(&ix));
   feature("composer_buttons", || composer::buttons::install(&image, &ix));
   feature("gif_picker", || gif_picker::install(&image, &ix));
   feature("user_panel", || user_panel::install(&image, &ix));
   if X86_CODE {
      views::install(&ix);
   }
   feature("spotify", || spotify::install(&ix));
   feature("sidebar", || sidebar::install(&image, &ix));
   feature("arrange", || arrange::install(&image, &ix));
   feature("forward", || forward::install(&ix));
   feature("profile_card", || profile_card::install(&ix));
   feature("user_link", || user_link::install(&ix));
   feature("reactions", || reactions::install(&ix));
   #[cfg(x86_desktop)]
   feature("reaction_faces", || reaction_faces::install(&image, &ix));
   feature("super_reactions", || super_reactions::install(&image, &ix));
   #[cfg(target_os = "linux")]
   feature("titlebar", || titlebar::install(&image, &ix));
   feature("toolbar", || toolbar::install(&image, &ix));
   feature("badges", || badges::install(&image, &ix));
   feature("emoji", || emoji::install(&image, &ix));
   feature("sticker", || sticker::install(&image, &ix));
   feature("sticker_icons", || sticker_icons::install(&image, &ix));
   #[cfg(any(x86_desktop, arm64_desktop))]
   feature("gif_paste", || gif_paste::install(&image, &ix));
   #[cfg(all(windows, x86_desktop))]
   feature("voice_request", || voice_request::install(&image, &ix));
   #[cfg(any(x86_desktop, arm64_desktop))]
   feature("voice_join", || voice_join::install(&image, &ix));
   feature("stream", || stream::install(&image, &ix));
   feature("stream_shape", || stream::install_shape(&image, &ix));
   feature("stream_upscale", || upscale::install(&image, &ix));
   feature("camera", || camera::install(&image, &ix));
   #[cfg(windows)]
   feature("go_live", || go_live::install(&ix));
   feature("stream_codec", || stream_codec::install(&image, &ix));
   #[cfg(any(windows, target_os = "linux"))]
   feature("resend", || resend::install(&ix));
   #[cfg(all(target_os = "linux", x86_desktop))]
   feature("wheel", || wheel::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("post_bar", || post_bar::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("above", || above::install(&ix));
   #[cfg(x86_desktop)]
   feature("message_fade", || message_fade::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("reply_ping", || reply_ping::install(&image, &ix));
   #[cfg(all(windows, x86_desktop))]
   feature("hover_delete", || hover_delete::install(&image, &ix));
   #[cfg(x86_desktop)]
   feature("blur", || blur::install(&ix));
   feature("call_buttons", || call_buttons::install(&image, &ix));
   feature("call_idle_dm", || call_idle::install_dm(&image, &ix));
   feature("call_idle_afk", || call_idle::install_guild_afk(&image, &ix));
   feature("sound_volume", || sound_volume::install(&image, &ix));
   feature("gpui_font", || gpui_font::install(&image, &ix));
   feature("text_end", || text_end::install(&image, &ix));
   feature("mana_theme", || mana_theme::install(&image, &ix));
   feature("gpui_theme", || gpui_theme::install(&image, &ix));
   feature("window_frames", || frames::install(&ix));
   feature("os_redraw", || Os::install(&image, &ix));
   #[cfg(target_os = "macos")]
   feature("krisp", || krisp::install(&image));
   #[cfg(target_os = "linux")]
   feature("shortcuts", shortcuts::linux::install);
   let walked = located::get("registry::gateway", || {
      GatewayRegistry::locate(&image)
         .map(|walked| walked.entries().to_vec())
         .map_err(|err| err.to_string())
   });
   let registry = walked.map_or_else(
      |_| phoenix_runtime::hook(&image),
      |entries| phoenix_runtime::hook_walked(&image, GatewayRegistry::from_entries(entries)),
   );
   critical(
      "gateway",
      registry.as_ref().map(|_| ()).map_err(ToString::to_string),
   );
   if registry.is_ok() {
      feature("ready", || ready::install(&image, &ix));
      feature("ready_supplemental", || ready::supplemental(&image, &ix));
      #[cfg(arm64_desktop)]
      feature("direct_calls", || route_direct_calls(&image));
      discord::install(&image, &ix);
      critical(
         "discord",
         require(discord::hooked(), "the HTTP transport is not hooked"),
      );
      feature("gateway_send", || gateway_send::install(&image, &ix));
      feature("dispatch_observers", || observers::install(&image, &ix));
      feature("optimistic_delete", || {
         accessories::install_optimistic_delete(&image, &ix);
      });
      feature("pending_delete", || pending_delete::install(&image, &ix));
   }
   #[cfg(arm64_desktop)]
   feature("message_writer", || message::writer::install(&ix));
   health::log_summary();
   located::save();
   drop(ix);
   *PREPARED.lock().unwrap_or_else(PoisonError::into_inner) = Some((image, registry?));
   #[cfg(windows)]
   {
      memory::start();
   }
   Ok(())
}

pub fn open_gate_only(home: &Path) -> Result<(), Error> {
   phoenix_runtime::set_platform(&Desktop);
   let image = phoenix_runtime::target()?;
   let ix = located::LazyIndex::new(&image);
   let _ = open_access_gate(&image, &ix);
   open_gate_extras(&image, &ix);
   match config::read(home) {
      Some(config) if config.patch_build_expiry => {
         remove_build_expiry(&image, &ix);
      },
      Some(_) => {},
      None => log::warn!(
         "launcher.conf exists but cannot be read, leaving build expiry as shipped"
      ),
   }
   #[cfg(windows)]
   restart::install(&image);
   Ok(())
}

pub fn start(home: PathBuf, bundled: Vec<Plugin>) -> Result<Started, Error> {
   #[cfg(x86_desktop)]
   volume_boost::moved(&home);
   safe_mode::begin(&home);
   #[cfg(windows)]
   system::keep_restore_clicks();
   mana_theme::load_persisted(&home);
   phoenix_runtime::update::adopt_staged(&home, &home.join("plugins"));
   let prepared = PREPARED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .take();
   if let Some((image, registry)) = prepared {
      return phoenix_runtime::start_hooked(&Desktop, image, registry, home, bundled);
   }
   let started = (|| {
      let image = phoenix_runtime::target()?;
      let registry = phoenix_runtime::hook(&image)?;
      let ix = located::LazyIndex::new(&image);
      discord::install(&image, &ix);
      gateway_send::install(&image, &ix);
      observers::install(&image, &ix);
      phoenix_runtime::start_hooked(&Desktop, image, registry, home, bundled)
   })();
   if started.is_err() && !health::snapshot().critical_failures().is_empty() {
      recovery::start();
   }
   started
}

fn open_access_gate(
   image: &Image<'static>,
   ix: &crate::located::LazyIndex<'_>,
) -> Result<(), String> {
   const ALLOWED: [u8; 3] = [0xB0, 0x02, 0xC3];

   let allowed = if X86_CODE {
      &ALLOWED[..]
   } else {
      &phoenix_sigs::locate::NO_GATE[..]
   };
   let access = located::ACCESS_GATE
      .get(ix)
      .inspect_err(|err| log::warn!("access gate: {err}, leaving it"))?;
   match unsafe { image.write_code(access, allowed) } {
      Ok(()) => {
         log::info!("access gate: open");
         Ok(())
      },
      Err(err) => {
         log::error!("access gate: {err}");
         Err(err.to_string())
      },
   }
}

fn open_gate_extras(image: &Image<'static>, ix: &located::LazyIndex<'_>) {
   health::feature("notification_gate", || close_enforced(image, ix));
   #[cfg(target_os = "macos")]
   if !X86_CODE {
      health::feature("webview_pages", || keep_pages_over_frame(image, ix));
   }
}

fn close_enforced(image: &Image<'static>, ix: &located::LazyIndex<'_>) {
   let enforced = located::get("locate::access_enforced_patches", || {
      phoenix_sigs::locate::access_enforced_patches(ix)
   });
   match enforced.map(|patches| unsafe { phoenix_sigs::locate::apply_all(image, &patches, true) }) {
      Ok(Ok(())) => log::info!("access gate: not enforced, message alerts are on"),
      Ok(Err(err)) => log::error!("access gate: {err}"),
      Err(err) => log::warn!("access gate: {err}, message alerts stay off"),
   }
}

#[cfg(target_os = "macos")]
fn keep_pages_over_frame(image: &Image<'static>, ix: &located::LazyIndex<'_>) {
   use phoenix_sigs::locate::{
      apply_all,
      macos::UnderFrame,
   };
   let found = match located::get("macos::pages_under_frame", || {
      phoenix_sigs::locate::macos::pages_under_frame(ix)
   }) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("webview pages_under_frame: {err}, leaving it");
         return;
      },
   };
   let written = match &found {
      UnderFrame::Getter(func) => unsafe {
         image.write_code(*func, &phoenix_sigs::locate::RETURN_FALSE)
      },
      UnderFrame::Reads(patches) => unsafe { apply_all(image, patches, true) },
   };
   match written {
      Ok(()) => log::info!("webview: pages_under_frame disabled @ {found:x?}"),
      Err(err) => log::error!("webview pages_under_frame: {err}"),
   }
}

#[cfg(arm64_desktop)]
fn route_direct_calls(image: &Image<'static>) {
   let detour = phoenix_runtime::gateway::entry_detour_with_fallback();
   let handlers = phoenix_runtime::gateway::handlers();
   let mut hooked = 0;
   for &handler in &handlers {
      match unsafe { image.hook_entry_with_fallback(handler, detour) } {
         Ok(trampoline) => {
            phoenix_runtime::gateway::call_handler_through(handler, trampoline);
            hooked += 1;
         },
         Err(err) => log::warn!("desktop: gateway handler {handler:#x} not hooked: {err}"),
      }
   }
   log::info!(
      "desktop: {hooked} of {} gateway handlers hooked for direct calls",
      handlers.len()
   );
}

#[cfg(windows)]
fn ignore_older_builds(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = located::get("installed_build::only_newer", || {
      phoenix_sigs::locate::installed_build::only_newer(ix)
   });
   let patch = match found {
      Ok(patch) => patch,
      Err(err) => {
         log::info!("older builds: {err}, leaving the update check as shipped");
         return;
      },
   };
   match unsafe { phoenix_sigs::locate::apply_all(image, &[patch], true) } {
      Ok(()) => log::info!("older builds: no longer offered as an update"),
      Err(err) => log::error!("older builds: {err}"),
   }
}

fn remove_build_expiry(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match located::BUILD_EXPIRY.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("build expiry: {err}, leaving it");
         return;
      },
   };
   let Some(never) = image.read(found.tail, found.len).map(<[u8]>::to_vec) else {
      log::warn!("build expiry: the tail at {:#x} is not mapped, leaving it", found.tail);
      return;
   };
   match unsafe { image.write_code(found.state, &never) } {
      Ok(()) => log::info!("build expiry: off"),
      Err(err) => log::error!("build expiry: {err}"),
   }
}

impl Platform for Desktop {
   fn send(&self, request: &Request) -> Result<Response, FetchError> {
      fetch::send(request)
   }

   fn query(&self, database: &Path, sql: &str, args: &[String]) -> Result<Rows, StoreError> {
      phoenix_runtime::store::sqlite(database, sql, args)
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
      client_commands::run(request).map_err(|err| {
         match err {
            client_commands::Error::Unavailable => DiscordError::NoCommands,
            client_commands::Error::Pending => {
               DiscordError::CommandPending {
                  name: name.to_owned(),
               }
            },
            client_commands::Error::Reply => {
               DiscordError::Command {
                  name:    name.to_owned(),
                  message: "the reply is not UTF-8".to_owned(),
               }
            },
         }
      })
   }

   fn front_account(&self) -> FrontAccount {
      let Some(state) = phoenix_runtime::state() else {
         return FrontAccount::NotReady;
      };
      if let Some(id) = front_account::user() {
         return FrontAccount::User(id);
      }
      front_account::note_fallback();
      let files = state.files_dir();
      if let Some(id) = phoenix_runtime::store::main_account(&files).and_then(|id| id.parse().ok())
      {
         return FrontAccount::User(id);
      }
      #[cfg(any(x86_desktop, arm64_desktop))]
      if let Some(id) = composer::input::drawn_channel().and_then(|ch| account_of(&files, ch)) {
         return FrontAccount::User(id);
      }
      last_front(&state.home, None)
         .filter(|id| files.join("store").join(id.to_string()).join("cache.sqlite").is_file())
         .map_or(FrontAccount::Untracked, FrontAccount::User)
   }

   fn session_account(&self) -> Option<u64> {
      front_account::user()
   }

   fn mount_button(
      &self,
      _plugin: &str,
      slot: MountSlot,
      id: u64,
      button: &ButtonSpec,
   ) -> Result<(), UiRefusal> {
      let drawn = match slot {
         MountSlot::ComposerActions => buttons::hooked(),
         MountSlot::AccountActions => buttons::account_hooked(),
         MountSlot::HeaderActions => toolbar::ready(),
         MountSlot::ServerList => server_list::ready(),
         MountSlot::GifPicker => gif_picker::buttons_ready(),
      };
      if !drawn {
         return Err(UiRefusal::NotFoundInThisBuild);
      }
      MOUNTED
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .insert(id, slot);
      self.update_button(id, button);
      Ok(())
   }

   fn update_button(&self, id: u64, button: &ButtonSpec) {
      const ACCENT: u32 = 0xFF58_65F2;
      const DIMMED: u32 = 0x3800_0000;

      let slot = MOUNTED
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .get(&id)
         .copied();
      let label = button.label.clone();
      let danger = button.style == ButtonStyle::Danger;
      let tint = if danger {
         Some(mana_theme::color_to_argb(
            mana_theme::read_token("status-danger")
               .unwrap_or_else(|| mana_theme::velacord_palette().danger),
         ))
      } else {
         button.active.then_some(ACCENT)
      };
      let background = danger.then_some(DIMMED);
      match slot {
         Some(slot @ (MountSlot::ComposerActions | MountSlot::AccountActions)) => {
            let place = if slot == MountSlot::AccountActions {
               buttons::Place::Account
            } else {
               buttons::Place::Composer
            };
            let icon = button.icon.as_ref().and_then(icons::path);
            buttons::set(place, buttons::Button {
               id,
               label,
               tint,
               background,
               icon,
            });
         },
         Some(MountSlot::HeaderActions) => {
            let name = match &button.icon {
               Some(IconSpec::Mana(name)) => Some(name.as_str()),
               Some(IconSpec::Svg(_) | IconSpec::Url(_)) | None => None,
            };
            let icon = context_menu::map_icon(name).or_else(|| context_menu::map_icon(None));
            if let Some(icon) = icon {
               toolbar::set(id, icon, label, 0);
            }
         },
         Some(MountSlot::ServerList) => server_list::set(server_list::Button { id, label }),
         Some(MountSlot::GifPicker) => gif_picker::set_button(
            buttons::Button {
               id,
               label,
               tint,
               background,
               icon: button.icon.as_ref().and_then(icons::path),
            },
            button.menu.clone(),
         ),
         None => {},
      }
   }

   fn unmount(&self, id: u64) {
      let slot = MOUNTED
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .remove(&id);
      match slot {
         Some(MountSlot::ComposerActions | MountSlot::AccountActions) => buttons::remove(&[id]),
         Some(MountSlot::HeaderActions) => toolbar::remove(id),
         Some(MountSlot::ServerList) => server_list::remove(&[id]),
         Some(MountSlot::GifPicker) => gif_picker::remove(id),
         None => folder_icons::remove(id),
      }
   }

   fn set_folder_icon(&self, id: u64, folder: u64, url: &str) -> Result<(), UiRefusal> {
      if folder_icons::set(id, folder, url) {
         Ok(())
      } else {
         Err(UiRefusal::NotFoundInThisBuild)
      }
   }

   fn add_shortcut(&self, id: u64, mut shortcut: ShortcutSpec) -> Result<(), UiRefusal> {
      shortcut.key = shortcuts::key_name(&shortcut.key).ok_or(UiRefusal::NotFoundInThisBuild)?;
      shortcuts::hold_wasm(id, shortcut);
      Ok(())
   }

   fn remove_shortcut(&self, id: u64) {
      shortcuts::release_wasm(id);
   }

   fn user_panels(&self) -> Result<(), UiRefusal> {
      if user_panel::hooked() {
         Ok(())
      } else {
         Err(UiRefusal::NotFoundInThisBuild)
      }
   }

   fn show_user_panel(&self, id: u64, panel: Option<&PanelSpec>) {
      let Some(panel) = panel else {
         user_panel::remove(&[id]);
         return;
      };
      user_panel::set(user_panel::Panel {
         id,
         image: panel.image.clone(),
         title: panel.title.clone(),
         subtitle: panel.subtitle.clone(),
         progress: panel.progress.as_ref().map(|progress| {
            user_panel::Progress {
               value: progress.value,
               start: progress.start.clone(),
               end:   progress.end.clone(),
            }
         }),
         buttons: panel
            .buttons
            .iter()
            .map(|button| {
               user_panel::Button {
                  id:     button.id,
                  label:  button.label.clone(),
                  icon:   button.icon.as_ref().and_then(icons::path),
                  active: button.active,
               }
            })
            .collect(),
      });
   }

   fn remove_user_panel(&self, id: u64) {
      user_panel::remove(&[id]);
   }

   fn open_page(&self, id: u64, page: &PageSpec) -> Result<(), UiRefusal> {
      if !modal::hooked() {
         return Err(UiRefusal::NotFoundInThisBuild);
      }
      let dismissed: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
         PAGES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
         modal::recycle_page(id);
         phoenix_runtime::wasm_page_event(id, PageEvent::Dismissed);
      });
      let shown = modal::open_page_closing(page_modal(id, page), Some(dismissed));
      PAGES
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .insert(id, shown);
      Ok(())
   }

   fn update_page(&self, id: u64, page: &PageSpec) {
      let shown = PAGES
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .get(&id)
         .copied();
      if let Some(shown) = shown {
         modal::replace_page(shown, page_modal(id, page));
         modal::recycle_replaced(id, &page.root);
      }
   }

   fn close_page(&self, id: u64) {
      let shown = PAGES
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .remove(&id);
      if let Some(shown) = shown {
         modal::close_page(shown);
      }
      modal::recycle_page(id);
   }

   fn take(&self, plugin: &str, tweak: Tweak) -> Result<Holding, UiRefusal> {
      let hold = match tweak {
         Tweak::HideFriendRequestCount => Hold::HiddenCount(Count::FriendRequests),
         Tweak::HideMessageRequestCount => Hold::HiddenCount(Count::MessageRequests),
         Tweak::KeepDmCalls => Hold::CallIdleOff(Timer::DmCall),
         Tweak::NoAfkMove => Hold::CallIdleOff(Timer::GuildAfk),
         Tweak::SaveAvatars => Hold::AvatarViewer,
         Tweak::FavoriteMedia => Hold::FavoriteMedia,
         Tweak::CollapseChannels => Hold::CollapsedChannels,
         Tweak::ExpandProfileRoles => Hold::ExpandRoles,
         Tweak::StayAfterForward => Hold::StayAfterForward,
         Tweak::OpenUnloadedUsers => Hold::OpenUnloadedUsers,
         Tweak::SuperReactions => Hold::SuperReactions,
         Tweak::SpotifyKeepPlayingInVoice => Hold::Spotify(spotify::Tweak::NoAutoPause),
         Tweak::SpotifyKeepActivityWhenIdle => Hold::Spotify(spotify::Tweak::IdleActivity),
         Tweak::UnlockStreamQuality => Hold::StreamQuality,
         Tweak::WheelLineHeight if cfg!(all(target_os = "linux", x86_desktop)) => {
            Hold::WheelLineHeight
         },
         Tweak::NativeTitlebar if cfg!(target_os = "linux") => Hold::NativeTitlebar,
         Tweak::NoAnimationMessageFade if cfg!(x86_desktop) => Hold::NoMessageFade,
         Tweak::CtrlEnterSend if cfg!(any(x86_desktop, target_os = "macos")) => Hold::CtrlEnterSend,
         Tweak::GifPaste => Hold::GifPaste,
         Tweak::ReplyPingOff if cfg!(x86_desktop) => Hold::ReplyPingOff,
         Tweak::ReplyPingShift if cfg!(x86_desktop) => Hold::ReplyPingShift,
         Tweak::ReplyPingExcept if cfg!(x86_desktop) => Hold::ReplyPingExcept,
         Tweak::ReplyPingFor(user) if cfg!(x86_desktop) => Hold::ReplyPingFor(user),
         Tweak::ReplyPingRole(role) if cfg!(x86_desktop) => Hold::ReplyPingRole(role),
         Tweak::QuickDeleteButton if cfg!(all(windows, x86_desktop)) => Hold::QuickDeleteButton,
         Tweak::VoiceUnblock if cfg!(windows) => Hold::VoiceUnblock,
         Tweak::QuickReactions(count) if (1..=reactions::MOST).contains(&count) => {
            Hold::QuickReactions(count)
         },
         Tweak::SoundVolume(percent) if percent <= 100 => Hold::SoundVolume(percent),
         Tweak::StreamHeight(height) if (144..=2160).contains(&height) => {
            Hold::StreamHeight(height)
         },
         Tweak::StreamRate(rate) if (5..=144).contains(&rate) => Hold::StreamRate(rate),
         Tweak::StreamKilobits(kilobits) if (500..=50_000).contains(&kilobits) => {
            Hold::StreamKilobits(kilobits)
         },
         Tweak::StreamCodec(first, second) => {
            Hold::StreamCodec(stream_codec::Wanted { first, second })
         },
         Tweak::SharperStreams => Hold::SharperStreams(upscale::Upscaler::AnyCard),
         Tweak::SharperStreamsNvidia if cfg!(windows) => Hold::SharperStreams(upscale::Upscaler::Nvidia),
         Tweak::QuickReactions(_)
         | Tweak::SoundVolume(_)
         | Tweak::StreamHeight(_)
         | Tweak::StreamRate(_)
         | Tweak::StreamKilobits(_) => return Err(UiRefusal::Failed),
         Tweak::NoHaptics
         | Tweak::WheelLineHeight
         | Tweak::NativeTitlebar
         | Tweak::NoAnimationMessageFade
         | Tweak::CtrlEnterSend
         | Tweak::ReplyPingOff
         | Tweak::ReplyPingShift
         | Tweak::ReplyPingExcept
         | Tweak::ReplyPingFor(_)
         | Tweak::ReplyPingRole(_)
         | Tweak::QuickDeleteButton
         | Tweak::VoiceUnblock
         | Tweak::SharperStreamsNvidia => {
            return Err(UiRefusal::NotOnThisPlatform);
         },
         Tweak::NoF1 => Hold::NoF1,
      };
      holds::take(plugin, hold)
         .map(Holding::Tweak)
         .ok_or(UiRefusal::NotFoundInThisBuild)
   }

   fn hide(&self, plugin: &str, id: &str) -> Result<Holding, UiRefusal> {
      let hold = match id {
         "composer.gift" => Hold::HiddenGift,
         "dm.call" => Hold::HiddenCalls,
         "avatars" => Hold::CoveredAvatars,
         "image-metadata" => Hold::StrippedImageMetadata,
         "image-metadata.toasts" => Hold::AnnouncedImageMetadata,
         _ => {
            let row = composer::Row::named(id).ok_or(UiRefusal::NotOnThisPlatform)?;
            Hold::HiddenRow(row)
         },
      };
      holds::take(plugin, hold)
         .map(Holding::Hidden)
         .ok_or(UiRefusal::NotFoundInThisBuild)
   }

   fn let_go(&self, holding: Holding) {
      match holding {
         Holding::Tweak(id) | Holding::Hidden(id) => holds::release(id),
      }
   }

   fn pickers(&self, picker: Picker, on: bool) {
      match picker {
         Picker::Emoji => emoji::unlock_wasm(on),
         Picker::Sticker => sticker::set_wasm(on),
      }
   }

   fn here(&self) -> Here {
      let database = LazyCell::new(|| store::database(&phoenix_runtime::state()?.files_dir()).ok());
      let selected = || {
         let database = database.as_deref()?;
         place::selected(database, || {
            let raw = store::meta(database, "selected").ok().flatten()?;
            serde_json::from_str(&raw).ok()
         })
      };
      let (channel, guild) = place::shown(
         place::COMPOSER.last(),
         place::CHANNEL_LIST.last(),
         selected,
         |channel| guild_of(|| database.as_deref(), channel),
      );
      Here { channel, guild }
   }

   #[cfg(any(x86_desktop, arm64_desktop))]
   fn insert_composer(&self, text: &str) -> Result<(), UiRefusal> {
      composer::input::insert(self, text)
   }

   fn set_picker(&self, active: bool) -> bool {
      if !picker::ready() {
         return false;
      }
      picker::set_picking(active);
      true
   }

   #[cfg(x86_desktop)]
   fn set_image_zoom(&self, lens: Option<phoenix_runtime::ZoomLens>) -> bool {
      image_zoom::set_lens(lens)
   }

   #[cfg(x86_desktop)]
   fn image_zoom_lens(&self) -> Option<phoenix_runtime::ZoomLens> {
      image_zoom::lens()
   }

   #[cfg(x86_desktop)]
   fn set_volume_boost(&self, factor: f32) -> bool {
      volume_boost::set_factor(factor)
   }


   fn show_picked_areas(&self, shown: bool) {
      picker::set_shown(shown);
   }

   fn clear_picked_areas(&self) {
      picker::clear();
   }

   fn set_blurred(&self, message: u64, blurred: bool) {
      accessories::set_blurred(message, blurred);
   }

   fn double_taps(&self, on: bool) -> Result<(), UiRefusal> {
      double_click::set_wasm_active(on);
      Ok(())
   }

   fn list_abilities(&self, list: SideList) -> ListAbilities {
      match list {
         SideList::Servers => {
            ListAbilities {
               hide: server_list::filters(),
               ..ListAbilities::default()
            }
         },
         SideList::DirectMessages => {
            ListAbilities {
               mark: members::dm_names_hooked(),
               ..ListAbilities::default()
            }
         },
         SideList::Channels => {
            ListAbilities {
               mark: channels::hooked(),
               fade: channels::hooked(),
               ..ListAbilities::default()
            }
         },
         SideList::Members => {
            ListAbilities {
               mark: members::member_names_hooked(),
               ..ListAbilities::default()
            }
         },
      }
   }

   fn list_changed(&self, list: SideList) {
      match list {
         SideList::Servers => server_list::refilter(),
         SideList::DirectMessages | SideList::Members => members::Place::Members.redraw(),
         SideList::Channels => channels::redraw_soon(),
      }
   }

   fn dm_layouts(&self) -> bool {
      #[cfg(x86_desktop)]
      {
         dm_list::hooked()
      }
      #[cfg(not(x86_desktop))]
      {
         false
      }
   }

   #[cfg(x86_desktop)]
   fn set_dm_layout(
      &self,
      layout: phoenix_runtime::lists::DmLayout,
   ) -> Result<(), phoenix_runtime::lists::RuleError> {
      let plan = dm_list::Plan {
         hidden:   layout.hidden,
         order:    layout.order,
         headings: layout
            .headings
            .into_iter()
            .map(|heading| {
               dm_list::Heading {
                  id:        heading.id,
                  at:        heading.at,
                  title:     heading.title,
                  color:     heading.color,
                  collapsed: heading.collapsed,
               }
            })
            .collect(),
      };
      dm_list::set_plan(plan).map_err(|dm_list::PlanError::TooMany| {
         phoenix_runtime::lists::RuleError::TooMany
      })
   }

   #[cfg(x86_desktop)]
   fn watch_dm_menus(&self, on: bool) {
      dm_list::watch(on);
   }

   #[cfg(x86_desktop)]
   fn dm_menu_channel(&self) -> Option<u64> {
      dm_list::picked()
   }

   fn composer_keys(&self, on: bool) -> Result<(), UiRefusal> {
      #[cfg(any(x86_desktop, target_os = "macos"))]
      {
         composer_keys::keys(on)
      }
      #[cfg(not(any(x86_desktop, target_os = "macos")))]
      {
         let _ = on;
         Err(UiRefusal::NotOnThisPlatform)
      }
   }

   fn composer_pastes(&self, on: bool) -> Result<(), UiRefusal> {
      #[cfg(any(x86_desktop, target_os = "macos"))]
      {
         composer_keys::pastes(on)
      }
      #[cfg(not(any(x86_desktop, target_os = "macos")))]
      {
         let _ = on;
         Err(UiRefusal::NotOnThisPlatform)
      }
   }

   fn voice_joins(&self, on: bool) -> Result<(), UiRefusal> {
      #[cfg(any(x86_desktop, arm64_desktop))]
      {
         if on && !voice_join::ready() {
            return Err(UiRefusal::NotFoundInThisBuild);
         }
         voice_join::set_wasm_active(on);
         Ok(())
      }
      #[cfg(not(any(x86_desktop, arm64_desktop)))]
      {
         let _ = on;
         Err(UiRefusal::NotOnThisPlatform)
      }
   }

   fn command_added(
      &self,
      command: &phoenix_runtime::WasmCommand,
   ) -> Result<(), phoenix_runtime::CommandRefusal> {
      commands::add_wasm(command)
   }

   fn command_removed(&self, id: u64) {
      commands::remove_wasm(id);
   }

   fn themes(&self) -> Result<Vec<ThemeInfo>, LookError> {
      if !gpui_theme::is_supported() {
         return Err(LookError::NotOnThisPlatform);
      }
      Ok(gpui_theme::list(&looks::themes_dir())
         .into_iter()
         .map(|theme| {
            ThemeInfo {
               file:        theme.file,
               name:        theme.name,
               description: theme.description,
               author:      theme.author,
            }
         })
         .collect())
   }

   fn set_look(&self, id: u64, look: &Look) -> Result<(), LookError> {
      let owner = looks::Owner::Wasm(id);
      match look {
         Look::ThemeFile(file) => looks::apply_file(owner, file).map_err(LookError::Failed),
         Look::ThemeCss(css) => {
            if !gpui_theme::is_supported() {
               return Err(LookError::NotOnThisPlatform);
            }
            looks::set_css(owner, css)
               .then_some(())
               .ok_or_else(|| LookError::Failed("the CSS sets no supported tokens".to_owned()))
         },
         Look::Arrangement(arrangement) => {
            looks::arrange(owner, arrangement);
            Ok(())
         },
         Look::ServerBar(bar) => {
            looks::set_server_bar(owner, bar)
               .then_some(())
               .ok_or(LookError::NotOnThisPlatform)
         },
         Look::Folders(rules) => {
            looks::set_folders(owner, *rules)
               .then_some(())
               .ok_or(LookError::NotOnThisPlatform)
         },
         Look::CameraPicture(file) => {
            if !camera::ready() {
               return Err(LookError::NotOnThisPlatform);
            }
            looks::set_camera(owner, file).map_err(LookError::Failed)
         },
         Look::Layout(pieces) => {
            looks::set_layout(owner, pieces)
               .then_some(())
               .ok_or(LookError::NotOnThisPlatform)
         },
         Look::Fonts { main, mono } => {
            if !gpui_font::is_supported() {
               return Err(LookError::NotOnThisPlatform);
            }
            looks::set_fonts(owner, main, mono);
            Ok(())
         },
         Look::EmojiStyle(dir) => looks::set_emoji(owner, dir).map_err(LookError::Failed),
      }
   }

   fn drop_look(&self, id: u64) {
      looks::release(&looks::Owner::Wasm(id));
   }

   fn open_themes_folder(&self) -> Result<(), LookError> {
      let dir = looks::themes_dir();
      std::thread::spawn(move || gpui_theme::open_dir(&dir));
      Ok(())
   }

   fn edit_layout(&self, pieces: &[phoenix_runtime::ScreenPiece]) -> Result<Option<Vec<phoenix_runtime::ScreenPiece>>, LookError> {
      layout_edit::edit(pieces).map_err(LookError::Failed)
   }

   fn export_design(&self, from: &Path, name: &str, design: &str, pictures: &[String]) -> Result<bool, LookError> {
      design_file::export(from, name, design, pictures).map_err(LookError::Failed)
   }

   fn import_design(&self, into: &Path) -> Result<Option<phoenix_runtime::ImportedDesign>, LookError> {
      design_file::import(into).map_err(LookError::Failed)
   }

   fn pick_picture(&self, into: &Path) -> Result<Option<String>, LookError> {
      picture::pick(into).map_err(LookError::Failed)
   }

   fn font_families(&self) -> Result<Vec<String>, LookError> {
      if !gpui_font::is_supported() {
         return Err(LookError::Failed(
            "Fonts can't be changed right now. Restart Discord and try again.".to_owned(),
         ));
      }
      Ok(gpui_font::families())
   }

   fn get_emoji_style(&self, into: &Path) -> Result<u32, LookError> {
      if !emoji_style::supported() {
         return Err(LookError::NotOnThisPlatform);
      }
      emoji_style::prepare(into).map_err(LookError::Failed)
   }

   fn add_font(&self, into: &Path, link: &str) -> Result<String, LookError> {
      if !cfg!(windows) {
         return Err(LookError::NotOnThisPlatform);
      }
      if !gpui_font::is_supported() {
         return Err(LookError::Failed(
            "Fonts can't be changed right now. Restart Discord and try again.".to_owned(),
         ));
      }
      web_font::add(into, link).map_err(LookError::Failed)
   }

   fn restart(&self) -> Result<(), LookError> {
      recovery::restart().map_err(LookError::Failed)
   }

   fn drawn_message(&self, id: u64) -> Option<Arc<str>> {
      rows::json(id)
   }

   fn hide_from_capture(&self, on: bool) -> Result<(), UiRefusal> {
      system::hide_from_capture(on)
   }

   fn window_focused(&self) -> Option<bool> {
      system::window_focused()
   }

   fn memory_use(&self) -> Option<phoenix_runtime::MemoryUse> {
      system::memory_use()
   }

   fn trim_memory(&self) -> Result<(), UiRefusal> {
      system::trim_memory()
   }

   fn restart_in_background(&self) -> Result<(), UiRefusal> {
      system::restart_in_background()
   }

   fn add_global_shortcut(&self, id: u64, shortcut: ShortcutSpec) -> Result<(), UiRefusal> {
      desk::add_global_shortcut(id, &shortcut)
   }

   fn remove_global_shortcut(&self, id: u64) {
      desk::remove_global_shortcut(id);
   }

   fn show_cover(&self, id: u64, look: phoenix_runtime::CoverLook) -> Result<(), UiRefusal> {
      desk::show_cover(id, look)
   }

   fn close_cover(&self, id: u64) {
      desk::close_cover(id);
   }

   fn stream_text(&self, id: u64, text: String) -> Result<(), phoenix_runtime::StreamRefusal> {
      desk::stream_text(id, text)
   }

   fn set_stream_key(&self, id: u64, key: String) {
      desk::set_stream_key(id, key);
   }

   fn end_text_stream(&self, id: u64) {
      desk::end_text_stream(id);
   }

   fn bring_to_front(&self) {
      system::bring_to_front();
   }

   fn window_minimized(&self) -> Option<bool> {
      system::window_minimized()
   }

   fn idle_ms(&self) -> Option<u32> {
      system::idle_ms()
   }

   fn running_programs(&self, names: &[String]) -> Vec<String> {
      system::running_programs(names)
   }

   fn native_query(&self, what: &str) -> Option<String> {
      #[cfg(target_os = "linux")]
      if let Some(target) = what.strip_prefix("window-input:") {
         return shortcuts::linux::query_window_input(target);
      }
      match what {
         "draw-hooked" => Some(gpui_theme::draw_hooked().to_string()),
         "frames" => Some(frames::available().to_string()),
         _ => None,
      }
   }

   fn request_frames(&self) {
      Os::request_frames();
   }

   fn animate_frames(&self, on: bool) -> bool {
      frames::set_animating(on)
   }

   fn present_again(&self, pace_with_display: bool) {
      frames::present_again(pace_with_display);
   }

   fn copy(&self, text: &str) -> Result<(), UiRefusal> {
      phoenix_ui_desktop::copy(text).map_err(|err| {
         log::warn!("copy: {err}");
         UiRefusal::Failed
      })
   }

   fn open_url(&self, url: &str) -> Result<(), UiRefusal> {
      phoenix_ui_desktop::open_url(url).map_err(|err| {
         log::warn!("open {url}: {err}");
         UiRefusal::Failed
      })
   }

   fn play_sound(
      &self,
      plugin: &str,
      sound: phoenix_runtime::SoundSource,
      volume: u8,
   ) -> Result<(), phoenix_runtime::AudioRefusal> {
      audio::play(plugin, sound, volume)
   }

   fn speak(
      &self,
      plugin: &str,
      text: &str,
      volume: u8,
      rate: i8,
   ) -> Result<(), phoenix_runtime::AudioRefusal> {
      audio::speak(plugin, text, volume, rate)
   }

   fn stop_audio(&self, plugin: &str) {
      audio::stop(plugin);
   }

   fn open_in_client(&self, link: &str) -> Result<(), phoenix_runtime::NavigationRefusal> {
      let exe = std::env::current_exe().map_err(|err| {
         log::warn!("navigation: no client path: {err}");
         phoenix_runtime::NavigationRefusal::Failed
      })?;
      system::open_in_client(&exe, link)
         .map_err(|err| {
            log::warn!("navigation: could not hand {link} to the client: {err}");
            phoenix_runtime::NavigationRefusal::Failed
         })
   }

   #[cfg(windows)]
   fn start_recording(
      &self,
      plugin: &str,
      seconds: u32,
      microphone: bool,
   ) -> Result<(), phoenix_runtime::RecordingRefusal> {
      voice_buffer::start(plugin, seconds, microphone)
   }

   #[cfg(windows)]
   fn record_microphone(&self, plugin: &str, on: bool) {
      voice_buffer::set_microphone(plugin, on);
   }

   #[cfg(windows)]
   fn save_recording(&self, plugin: &str) -> Result<String, phoenix_runtime::RecordingRefusal> {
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
   fn pick_recordings_folder(&self) -> Result<String, phoenix_runtime::RecordingRefusal> {
      voice_buffer::pick_folder()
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
   fn share_screen(&self, source: &str) -> Result<(), phoenix_runtime::ShareRefusal> {
      share::start(source)
   }

   #[cfg(all(windows, x86_desktop))]
   fn stop_sharing(&self, key: &str) -> Result<(), phoenix_runtime::ShareRefusal> {
      share::stop(key)
   }

   #[cfg(all(windows, x86_desktop))]
   fn join_voice(&self, channel: u64) -> Result<(), phoenix_runtime::VoiceRefusal> {
      voice_request::join(channel)
   }

   fn show_activity(
      &self,
      plugin: &str,
      application: u64,
      activity: &serde_json::Value,
   ) -> Result<(), phoenix_runtime::PresenceRefusal> {
      rich_presence::show(plugin, application, activity)
   }

   fn clear_activity(&self, plugin: &str) {
      rich_presence::clear(plugin);
   }

   fn keep_activity_first(&self, plugin: &str, on: bool) {
      rich_presence::keep_first(plugin, on);
   }

   fn init(&self, ctx: &Ctx<'_>) -> rquickjs::Result<()> {
      ctx.store_userdata(js::Desktop::default())
         .map_err(|err| rquickjs::Exception::throw_internal(ctx, &err.to_string()))?;
      Ok(())
   }

   fn api<'js>(
      &self,
      ctx: &Ctx<'js>,
      plugin: &str,
      permissions: &Permissions,
      api: &Object<'js>,
      messages: &Object<'js>,
   ) -> rquickjs::Result<()> {
      if permissions.allows(Permission::Native) {
         api.set("native", js::native::object(ctx)?)?;
      }
      js::ui::desktop_patch_api(ctx, plugin, api, messages)
   }

   fn unload(&self, ctx: &Ctx<'_>, plugin: &str) {
      js::unload(ctx, plugin);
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

   #[cfg(any(windows, target_os = "linux"))]
   fn resend_voice_state(&self) -> bool {
      resend::voice_state()
   }

   #[cfg(any(windows, target_os = "linux"))]
   fn resend_presence(&self) -> bool {
      resend::presence()
   }

   fn started(&self, _first_run: bool, _plugins: &[String]) {
      looks::follow_theme_plugins();
      let Some(state) = phoenix_runtime::state() else {
         return;
      };
      let _ = std::fs::create_dir_all(state.plugins_dir());
      remote::require_token(&state.plugins_dir().with_file_name("debug-shell-token"));
      if std::env::var_os("VELACORD_DEVTOOLS").is_some() {
         start_shell();
      }
      phoenix_ui_desktop::start_tray(phoenix_ui_desktop::TrayConfig {
         devtools_url:     Arc::new(start_shell),
         plugins_dir:      state.plugins_dir(),
         on_reload_all:    Some(Arc::new(phoenix_runtime::reload_all)),
         on_check_updates: Some(Arc::new(phoenix_runtime::update::check_now)),
         on_safe_restart:  Some(Arc::new(safe_mode::restart_without_plugins)),
      });
      if let Some(reason) = safe_mode::reason() {
         let body = match reason {
            safe_mode::Reason::Asked => {
               "You restarted without plugins. Plugins are off for this start. Restart Discord to load them again."
            },
            safe_mode::Reason::Unclean => {
               "Discord crashed twice in a row, so Velacord paused itself and Discord runs as usual. Velacord turns back on by itself with its next update."
            },
         };
         phoenix_ui_desktop::notify("Velacord safe mode", Some(body));
      } else {
         let ready_body = format!(
            "Open User Settings -> Velacord, or press {} for DevTools",
            phoenix_ui_desktop::DEVTOOLS_SHORTCUT
         );
         if phoenix_runtime::first_time("ready-notice", &ready_body) {
            phoenix_ui_desktop::notify("Velacord ready", Some(&ready_body));
         }
         std::thread::spawn(ask_badge);
         phoenix_runtime::missing::offer();
         phoenix_runtime::badge_exit::check();
      }
      phoenix_runtime::hidden_channels::check();
      std::thread::spawn(discord_version::check);
      match phoenix_ui_desktop::claim_links() {
         Ok(()) | Err(phoenix_ui_desktop::Error::Unsupported) => {},
         Err(err) => log::info!("discord links stay with Discord: {err}"),
      }
      match phoenix_ui_desktop::claim_startup() {
         Ok(()) | Err(phoenix_ui_desktop::Error::Unsupported) => {},
         Err(err) => log::info!("discord startup stays with Discord: {err}"),
      }
      let _ = managed::applied();
      #[cfg(windows)]
      frame_limit::follow_settings();
      let config = config::load();
      if config.auto_update {
         std::thread::spawn(|| {
            phoenix_runtime::update::check_and_update();
            recovery::refresh_launcher();
            loop {
               std::thread::sleep(UPDATE_EVERY);
               if config::load().auto_update {
                  phoenix_runtime::update::check_and_update();
               }
            }
         });
      }
      if !health::snapshot().critical_failures().is_empty() {
         recovery::start();
      } else if !config.onboarded {
         onboarding::start();
      }
   }

   fn plugins_changed(&self) {
      looks::follow_theme_plugins();
      backdrop::check_soon();
      settings::refresh();
   }

   fn backdrop_changed(&self) {
      backdrop::changed();
   }

   fn refresh(&self) {
      settings::refresh();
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
      picture: Option<phoenix_runtime::BannerPicture<'_>>,
   ) {
      let shown = notices::show(notices::Notice {
         source:    plugin.to_owned(),
         title:     plain(title),
         body:      body.map(plain),
         accent:    None,
         duration:  (!sticky).then_some(notices::DURATION),
         pressable: false,
         picture:   picture.map(|picture| {
            notices::Picture {
               url:   picture.url.to_owned(),
               round: picture.round,
            }
         }),
         actions:   Vec::new(),
      });
      if shown.is_none() {
         phoenix_ui_desktop::notify(title, body);
      }
   }

   fn notify(&self, notice: Notice<'_>) {
      match notice {
         Notice::UpdateAvailable(update) => {
            let mut parts = Vec::new();
            if let Some(version) = &update.loader {
               if let Some(why) = managed::kept(version)
                  && !loader_is_installed(version)
               {
                  parts.push(format!(
                     "Velacord {version} did not apply: {}",
                     why.describe()
                  ));
               } else {
                  let hint = if loader_is_installed(version) {
                     "restart to apply"
                  } else if recovery::installs_loader() {
                     "apply in Velacord Settings"
                  } else {
                     "restart to update"
                  };
                  parts.push(format!("Velacord {version} ({hint})"));
               }
            }
            if !update.plugins.is_empty() {
               parts.push(plugin_count(&update.plugins));
            }
            let body = if parts.is_empty() {
               "Open Settings -> Velacord".to_owned()
            } else {
               parts.join(" · ")
            };
            phoenix_ui_desktop::notify("Velacord update available", Some(&body));
         },
         Notice::PluginsUpdated(names) if !names.is_empty() => {
            let body = format!("Reloaded {}", plugin_count(&names));
            phoenix_ui_desktop::notify("Plugins updated", Some(&body));
         },
         Notice::PluginsUpdated(_) => {},
      }
   }

   fn loader_updates(&self) -> phoenix_runtime::update::LoaderUpdates {
      managed::loader().updates()
   }

   fn discord_build(&self) -> Option<String> {
      discord_version::installed()
   }

   fn update_loader(
      &self,
      slot: phoenix_runtime::update::Slot,
      version: &str,
      update: &phoenix_runtime::update::Update,
   ) {
      let installed = install_update(&slot, version, update);
      let restart = installed.as_ref().is_ok_and(|_| update_is_staged(update));
      let msg = installed.unwrap_or_else(|msg| {
         log::error!("loader update: {msg}");
         "Couldn't update Velacord. Try again later.".to_owned()
      });
      if !restart {
         slot.finish(Some(msg.clone()));
         phoenix_ui_desktop::toast(&msg);
         return;
      }
      #[cfg(windows)]
      {
         let waits = call_check::in_call();
         let msg = if waits {
            format!("Updated to Velacord {version}. Discord restarts when your call ends.")
         } else {
            format!("Updated to Velacord {version}. Restarting Discord...")
         };
         slot.finish(Some(msg.clone()));
         phoenix_ui_desktop::toast(&msg);
         std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(2));
            while call_check::in_call() {
               std::thread::sleep(std::time::Duration::from_secs(5));
            }
            restart_after_update();
         });
      }
      #[cfg(not(windows))]
      {
         slot.finish(Some(msg.clone()));
         phoenix_ui_desktop::toast(&msg);
      }
   }

   fn route(&self, request: &remote::Request) -> Option<remote::Reply> {
      let html = || {
         (
            "200 OK",
            "text/html; charset=utf-8",
            phoenix_ui_desktop::DASHBOARD_HTML.as_bytes().to_vec(),
         )
      };
      match (request.method.as_str(), request.path.as_str()) {
         ("GET", "/ui") => Some(html()),
         ("GET", "/") if request.accept.contains("text/html") => Some(html()),
         ("POST", "/ui/devtools") => {
            phoenix_ui_desktop::open_devtools();
            Some(remote::ok_json(&Done::Started))
         },
         ("POST", "/ui/choose") => Some(dialog(&request.body, false)),
         ("POST", "/ui/sheet") => Some(dialog(&request.body, true)),
         ("GET", "/health") => {
            Some(remote::ok_json(&HealthReply {
               patches:        health::snapshot().patches,
               window_seen:    modal::window_seen(),
               modal_rendered: modal::rendered(),
            }))
         },
         ("POST", "/commands") => Some(command_route(&request.body)),
         ("GET", "/themes/tokens") => {
            let names = remote::query_param(&request.query, "names").and_then(|raw| {
               let list: Vec<String> = raw
                  .split(',')
                  .map(|part| part.trim().to_owned())
                  .filter(|part| !part.is_empty())
                  .collect();
               (!list.is_empty()).then_some(list)
            });
            Some(remote::ok_json(&mana_theme::debug_tokens(names.as_deref())))
         },
         ("POST", "/themes/reload") => {
            #[derive(serde::Serialize)]
            struct ReloadReply {
               reloaded: bool,
               active:   bool,
            }
            if mana_theme::is_supported() {
               match mana_theme::reload_active() {
                  Ok(reloaded) => {
                     Some(remote::ok_json(&ReloadReply {
                        reloaded: reloaded.is_some(),
                        active:   reloaded.unwrap_or(false),
                     }))
                  },
                  Err(err) => Some(remote::err("400 Bad Request", &err)),
               }
            } else {
               Some(remote::err(
                  "503 Service Unavailable",
                  "themes are not supported on this build",
               ))
            }
         },
         ("GET", "/themes/quick-css") => {
            #[derive(serde::Serialize)]
            struct QuickCssReply {
               quick_css: String,
            }
            Some(remote::ok_json(&QuickCssReply {
               quick_css: mana_theme::quick_css(),
            }))
         },
         ("POST", "/themes/quick-css") => {
            #[derive(serde::Deserialize)]
            struct QuickCssBody {
               css: String,
            }
            #[derive(serde::Serialize)]
            struct QuickCssSaved {
               saved: bool,
            }
            if !mana_theme::is_supported() {
               return Some(remote::err(
                  "503 Service Unavailable",
                  "themes are not supported on this build",
               ));
            }
            let Ok(parsed) = serde_json::from_slice::<QuickCssBody>(&request.body) else {
               return Some(remote::err(
                  "400 Bad Request",
                  "expected JSON body {\"css\": \"...\"}",
               ));
            };
            match mana_theme::set_quick_css(&parsed.css) {
               Ok(()) => Some(remote::ok_json(&QuickCssSaved { saved: true })),
               Err(err) => Some(remote::err("409 Conflict", &err)),
            }
         },
         #[cfg(all(target_os = "macos", debug_assertions))]
         ("GET", "/ui/screen") => Some(screen()),
         #[cfg(all(target_os = "macos", debug_assertions))]
         ("POST", "/ui/input") => Some(input(&request.body)),
         _ => None,
      }
   }

   fn routes(&self) -> &'static str {
      if cfg!(all(target_os = "macos", debug_assertions)) {
         ", GET /ui, POST /ui/devtools, POST /ui/{choose,sheet}, GET /health, POST /commands, GET \
          /themes/tokens, POST /themes/reload, GET /themes/quick-css, POST /themes/quick-css, GET \
          /ui/screen, POST /ui/input"
      } else {
         ", GET /ui, POST /ui/devtools, POST /ui/{choose,sheet}, GET /health, POST /commands, GET \
          /themes/tokens, POST /themes/reload, GET /themes/quick-css, POST /themes/quick-css"
      }
   }

   fn about(&self) -> Vec<(&'static str, String)> {
      let health = health::snapshot();
      let failed = health
         .critical_failures()
         .into_iter()
         .chain(health.feature_failures())
         .map(|patch| patch.name)
         .collect::<Vec<_>>();
      let patches = if failed.is_empty() {
         format!("all {} ok", health.patches.len())
      } else {
         format!(
            "{} of {} failed: {}",
            failed.len(),
            health.patches.len(),
            failed.join(", ")
         )
      };
      let mut info = vec![
         ("System", format!("{} ({})", Os::system(), std::env::consts::ARCH)),
         (
            "Discord",
            discord_version::installed().unwrap_or_else(|| "unknown".to_owned()),
         ),
         ("Patches", patches),
      ];
      if config::load().developer_mode {
         info.push(("Velacord developer mode", "on".to_owned()));
      }
      info
   }

   fn choose(
      &self,
      title: Option<&str>,
      message: Option<&str>,
      options: &[ChoiceSpec],
   ) -> Result<Option<u32>, UiRefusal> {
      let body = message.map(|text| {
         modal::ModalSection::Text {
            title: None,
            text:  text.to_owned(),
         }
      });
      let items = options
         .iter()
         .map(|option| {
            modal::ChoiceOption {
               label:  option.label.clone(),
               danger: option.danger,
            }
         })
         .collect();
      let title = title.unwrap_or("Velacord").to_owned();
      let picked = modal::ask(title, body, items, Duration::from_secs(600));
      Ok(u32::try_from(picked).ok())
   }

   fn profile_cards(&self) -> Result<(), UiRefusal> {
      if profile_card::ready() {
         Ok(())
      } else {
         Err(UiRefusal::NotFoundInThisBuild)
      }
   }

   fn page_control(&self, control: PageControl) -> Result<(), UiRefusal> {
      let drawn = match control {
         PageControl::Segmented => gpui::hosted::has_segmented(),
         PageControl::Progress => gpui::hosted::has_progress(),
         PageControl::Slider => gpui::hosted::has_slider() && modal::has_entities(),
         PageControl::Radio => gpui::hosted::has_radio(),
         PageControl::Checkbox => gpui::hosted::has_checkbox(),
         PageControl::Badge => gpui::hosted::has_badge(),
         PageControl::Card
         | PageControl::Stat
         | PageControl::Split
         | PageControl::ListItem => true,
      };
      if drawn && modal::hooked() && gpui::supports_push_any() {
         Ok(())
      } else {
         Err(UiRefusal::NotFoundInThisBuild)
      }
   }

   fn action_added(&self, action: &WasmAction) -> Result<(), UiRefusal> {
      if !context_menu::supports(action.target) {
         return Err(UiRefusal::NotOnThisPlatform);
      }
      context_menu::wasm_added(action);
      Ok(())
   }

   fn action_removed(&self, action: &WasmAction) {
      context_menu::wasm_removed(action.id);
   }

   fn gif_action_added(&self, action: &WasmGifAction) -> Result<(), UiRefusal> {
      gif_menu::added(action)
   }

   fn gif_action_removed(&self, action: &WasmGifAction) {
      gif_menu::removed(action.id);
   }

   fn emoji_action_added(&self, action: &WasmEmojiAction) -> Result<(), UiRefusal> {
      emoji_menu::added(action)
   }

   fn emoji_action_removed(&self, action: &WasmEmojiAction) {
      emoji_menu::removed(action.id);
   }

   fn sticker_action_added(&self, action: &WasmStickerAction) -> Result<(), UiRefusal> {
      emoji_menu::sticker_added(action)
   }

   fn sticker_action_removed(&self, action: &WasmStickerAction) {
      emoji_menu::sticker_removed(action.id);
   }

   fn completions_added(&self, rows: WasmCompletions) -> Result<(), UiRefusal> {
      completions::added(rows)
   }

   fn completions_removed(&self, id: u64) {
      completions::removed(id);
   }

   fn decorator_added(&self, decorator: &WasmDecorator) {
      redecorate(decorator.decoration, None);
   }

   fn decorator_removed(&self, decorator: &WasmDecorator) {
      redecorate(decorator.decoration, None);
   }

   fn tab_added(&self, tab: &WasmTab) -> Result<(), UiRefusal> {
      context_menu::tab_added(tab);
      Ok(())
   }

   fn tab_removed(&self, tab: &WasmTab) {
      context_menu::tab_removed(tab.id);
   }

   fn show_tab(
      &self,
      _tab: &WasmTab,
      _user: u64,
      id: u64,
      page: &PageSpec,
   ) -> Result<(), UiRefusal> {
      self.open_page(id, page)
   }

   fn redecorate(&self, decorator: &WasmDecorator, id: Option<u64>) {
      redecorate(decorator.decoration, id);
   }
}

fn redecorate(decoration: Decoration, id: Option<u64>) {
   match decoration {
      Decoration::MessageContent
      | Decoration::MessageHeader
      | Decoration::MessageContentMarkup
      | Decoration::MessageContentAbove
      | Decoration::MessageText => {
         if let Some(message) = id {
            context_menu::message_changed(message);
         }
         accessories::redecorate(id);
      },
      Decoration::ServerTooltip => server_tooltip::redecorate(id),
      #[cfg(x86_desktop)]
      Decoration::MentionName => mention_colors::redecorate(id),
      #[cfg(not(x86_desktop))]
      Decoration::MentionName => {},
      #[cfg(x86_desktop)]
      Decoration::ReactionFaces => reaction_faces::redecorate(id),
      #[cfg(not(x86_desktop))]
      Decoration::ReactionFaces => {},
      Decoration::ProfileSection => {},
      Decoration::MemberName
      | Decoration::AuthorName
      | Decoration::AuthorRole
      | Decoration::ChannelStart
      | Decoration::ChannelEnd => {
         if let Some(place) = members::Place::of(decoration) {
            place.decorations().redecorate(id);
         }
      },
   }
}

#[cfg(all(target_os = "macos", debug_assertions))]
fn screen() -> remote::Reply {
   phoenix_ui_desktop::input::screenshot().map_or_else(
      || remote::err("503 Service Unavailable", "no window to capture"),
      |png| ("200 OK", "image/png", png),
   )
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Input {
   Click {
      x:     f64,
      y:     f64,
      #[serde(default)]
      count: u8,
      #[serde(default)]
      right: bool,
   },
   Scroll {
      x:  f64,
      y:  f64,
      #[serde(default)]
      dx: i32,
      dy: i32,
   },
   Text {
      text: String,
   },
   Key {
      key:  KeyName,
      #[serde(default)]
      mods: Vec<Modifier>,
   },
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Modifier {
   Shift,
   Control,
   Option,
   Command,
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum KeyName {
   Named(NamedKey),
   Char(char),
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum NamedKey {
   Return,
   Tab,
   Escape,
   Backspace,
   Delete,
   Left,
   Right,
   Down,
   Up,
   Home,
   End,
   PageUp,
   PageDown,
}

#[cfg(all(target_os = "macos", debug_assertions))]
fn input(body: &[u8]) -> remote::Reply {
   use phoenix_ui_desktop::input::{
      Key,
      modifier,
   };
   let Ok(input) = serde_json::from_slice::<Input>(body) else {
      return remote::err(
         "400 Bad Request",
         "expected a click, scroll, text or key input",
      );
   };
   let done = match input {
      Input::Click { x, y, count, right } => phoenix_ui_desktop::input::click(x, y, count, right),
      Input::Scroll { x, y, dx, dy } => phoenix_ui_desktop::input::scroll(x, y, dx, dy),
      Input::Text { text } => phoenix_ui_desktop::input::type_text(&text),
      Input::Key { key, mods } => {
         let key = match key {
            KeyName::Char(char) => Key::Char(char),
            KeyName::Named(named) => {
               match named {
                  NamedKey::Return => Key::Return,
                  NamedKey::Tab => Key::Tab,
                  NamedKey::Escape => Key::Escape,
                  NamedKey::Backspace => Key::Backspace,
                  NamedKey::Delete => Key::Delete,
                  NamedKey::Left => Key::Left,
                  NamedKey::Right => Key::Right,
                  NamedKey::Down => Key::Down,
                  NamedKey::Up => Key::Up,
                  NamedKey::Home => Key::Home,
                  NamedKey::End => Key::End,
                  NamedKey::PageUp => Key::PageUp,
                  NamedKey::PageDown => Key::PageDown,
               }
            },
         };
         let flags = mods.into_iter().fold(0, |flags, held| {
            flags
               | match held {
                  Modifier::Shift => modifier::SHIFT,
                  Modifier::Control => modifier::CONTROL,
                  Modifier::Option => modifier::OPTION,
                  Modifier::Command => modifier::COMMAND,
               }
         });
         phoenix_ui_desktop::input::press(key, flags)
      },
   };
   if done {
      remote::ok_json(&Done::Started)
   } else {
      remote::err("503 Service Unavailable", "no window to send input to")
   }
}

fn start_shell() -> String {
   remote::set_flag(true);
   remote::ensure_started();
   remote::dashboard_url()
}

fn dialog(body: &[u8], sheet: bool) -> remote::Reply {
   let Ok(request) = serde_json::from_slice::<DialogRequest>(body) else {
      return remote::err("400 Bad Request", "expected a JSON dialog request");
   };
   let options = request
      .options
      .unwrap_or_default()
      .into_iter()
      .map(|item| {
         match item {
            DialogItem::Label(label) => {
               modal::ChoiceOption {
                  label,
                  danger: false,
               }
            },
            DialogItem::Item { label, danger } => modal::ChoiceOption { label, danger },
         }
      })
      .collect::<Vec<_>>();
   let content = if sheet {
      request.text.map(|text| {
         modal::ModalSection::Code {
            title: None,
            text,
            monospace: request.monospace.unwrap_or_default(),
            highlight: request.highlight.unwrap_or_default(),
         }
      })
   } else {
      request
         .message
         .map(|text| modal::ModalSection::Text { title: None, text })
   };
   if content.is_none() && options.is_empty() {
      return remote::err(
         "400 Bad Request",
         if sheet {
            "a sheet needs text"
         } else {
            "a choose dialog needs a message or options"
         },
      );
   }
   let title = request.title.unwrap_or_else(|| "Velacord".to_owned());
   let index = modal::ask(title, content, options, Duration::from_secs(120));
   remote::ok_json(&DialogAnswer { index })
}

static INSTALLED_UPDATE: Mutex<Option<InstalledUpdate>> = Mutex::new(None);

struct InstalledUpdate {
   version: String,
   staged:  Option<phoenix_runtime::update::Update>,
}

impl InstalledUpdate {
   fn ready_for(&self, update: &phoenix_runtime::update::Update) -> bool {
      self.staged.as_ref().is_some_and(|staged| {
         staged.loader == update.loader
            && update.plugin_crcs.iter().all(|(name, crc)| {
               staged.plugin_crcs.get(name) == Some(crc)
                  && staged.wasm.contains(name) == update.wasm.contains(name)
            })
      })
   }
}

fn loader_is_installed(version: &str) -> bool {
   INSTALLED_UPDATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .is_some_and(|installed| installed.version.as_str() >= version)
}

fn update_is_staged(update: &phoenix_runtime::update::Update) -> bool {
   INSTALLED_UPDATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .is_some_and(|installed| installed.ready_for(update))
}

const BADGES: &str = "global-badges";

const BADGE_SETTING: &str = "velacordUser";
const BADGE_ANSWER: &str = "badge-question.asked";

fn badges_on() -> bool {
   phoenix_runtime::plugins()
      .iter()
      .any(|plugin| plugin.name == BADGES && matches!(plugin.state, phoenix_runtime::PluginState::On))
}

fn ask_badge() {
   loop {
      std::thread::sleep(std::time::Duration::from_secs(20));
      if !badges_on() {
         continue;
      }
      let Some(state) = phoenix_runtime::state() else {
         return;
      };
      let file = state.home.join(BADGE_ANSWER);
      let answer = std::fs::read_to_string(&file).unwrap_or_default();
      match answer.as_str() {
         "shown" | "hidden" | "no" => return,
         _ => {},
      }
      let Some(show) = (answer == "yes").then_some(true).or_else(choose_badge) else {
         return;
      };
      phoenix_runtime::set_setting(BADGES, BADGE_SETTING, phoenix_runtime::Chosen::Switch(show));
      if let Err(err) = std::fs::write(&file, if show { "shown" } else { "hidden" }) {
         log::warn!("badge question: {}: {err}", file.display());
      }
      return;
   }
}

fn choose_badge() -> Option<bool> {
   let picked = phoenix_runtime::platform()?.choose(
      Some("Do you want to show your Velacord badge?"),
      Some(
         "It is a small icon next to your name. Other people with Velacord can see it and know that \
          you use Velacord too.\n\n\
          If you say yes, your Discord ID is saved on velacord.dev. A scrambled form of your IP \
          address is kept there for one day to stop abuse.\n\n\
          If you say no, your ID is not saved there.\n\n\
          You can change this any time in the settings of Global Badges. Turn the badge off and your \
          ID is deleted right away. If you stop using Velacord, it is deleted after 7 days.\n\n\
          To show you the badges of others, Global Badges looks up the people on your screen on \
          velacord.dev. Turn the plugin off if you don't want that.",
      ),
      &[ChoiceSpec::new("Show my badge", false), ChoiceSpec::new("No thanks", false)],
   );
   picked.ok().map(|answer| answer == Some(0))
}

fn restart_after_update() {
   let Some(slot) = phoenix_runtime::update::begin("Restarting Velacord...") else {
      return;
   };
   std::thread::spawn(move || {
      if let Err(err) = recovery::restart() {
         log::warn!("restart after update: {err}");
         let msg = "Couldn't restart Discord. Close it and open it again.".to_owned();
         slot.finish(Some(msg.clone()));
         phoenix_ui_desktop::toast(&msg);
      }
   });
}

fn install_update(
   slot: &phoenix_runtime::update::Slot,
   version: &str,
   update: &phoenix_runtime::update::Update,
) -> Result<String, String> {
   use phoenix_runtime::update;

   let ready = format!("Updated to Velacord {version}. Restart Velacord to apply.");
   if update_is_staged(update) {
      return Ok(ready);
   }
   if !loader_is_installed(version) {
      #[cfg(any(windows, target_os = "linux"))]
      discord_update::stage_for_loader(&|step| slot.step(step))?;
      slot.step(format!("Downloading Velacord {version}..."));
      recovery::install_loader(version, update)?;
      *INSTALLED_UPDATE
         .lock()
         .unwrap_or_else(PoisonError::into_inner) = Some(InstalledUpdate {
         version: version.to_owned(),
         staged:  None,
      });
   }

   slot.step("Staging plugin updates...");
   if let Some(installed) = INSTALLED_UPDATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_mut()
   {
      installed.staged = None;
   }
   let failed_plugins = update::stage_plugins(version, update);
   Ok(if failed_plugins.is_empty() {
      if let Some(installed) = INSTALLED_UPDATE
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .as_mut()
      {
         installed.staged = Some(update.clone());
      }
      ready
   } else {
      format!(
         "Updated loader to Velacord {version}, but failed to stage {} plugin(s) ({}). Restart \
          Velacord to apply.",
         failed_plugins.len(),
         failed_plugins.join("; ")
      )
   })
}

fn command_route(body: &[u8]) -> remote::Reply {
   match client_commands::run(&String::from_utf8_lossy(body)) {
      Ok(reply) => {
         serde_json::from_str::<serde_json::Value>(&reply).map_or_else(
            |_| remote::err("502 Bad Gateway", "the command answered with invalid JSON"),
            |reply| remote::ok_json(&reply),
         )
      },
      Err(err) => remote::err("409 Conflict", &format!("{err:?}")),
   }
}

fn plain(text: &str) -> String {
   let mut out = text.to_owned();
   for mark in ["**", "__", "~~", "`"] {
      out = out.replace(mark, "");
   }
   out.lines().map(plain_italics).collect::<Vec<_>>().join("\n")
}

fn plain_italics(line: &str) -> String {
   let chars: Vec<char> = line.chars().collect();
   let mut skip = vec![false; chars.len()];
   let mut open: Option<usize> = None;
   for (at, &ch) in chars.iter().enumerate() {
      if ch != '*' {
         continue;
      }
      let before = at.checked_sub(1).map(|i| chars[i]);
      let after = chars.get(at + 1).copied();
      match open {
         None if after.is_some_and(|c| !c.is_whitespace()) && before.is_none_or(|c| !c.is_alphanumeric()) => {
            open = Some(at);
         },
         Some(start) if before.is_some_and(|c| !c.is_whitespace()) && after.is_none_or(|c| !c.is_alphanumeric()) => {
            skip[start] = true;
            skip[at] = true;
            open = None;
         },
         _ => {},
      }
   }
   chars.iter().zip(skip).filter(|(_, gone)| !gone).map(|(ch, _)| *ch).collect()
}

fn last_front(home: &std::path::Path, seen: Option<u64>) -> Option<u64> {
   static LAST: std::sync::Mutex<Option<Option<u64>>> = std::sync::Mutex::new(None);
   let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
   let file = home.join("front-account");
   if let Some(id) = seen {
      let _ = std::fs::write(&file, id.to_string());
      *last = Some(Some(id));
      return Some(id);
   }
   *last.get_or_insert_with(|| {
      std::fs::read_to_string(&file).ok().and_then(|text| text.trim().parse().ok())
   })
}

#[cfg(any(x86_desktop, arm64_desktop))]
fn account_of(files: &std::path::Path, channel: u64) -> Option<u64> {
   static KNOWN: std::sync::Mutex<(u64, Option<u64>)> = std::sync::Mutex::new((0, None));
   let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
   if known.0 == channel {
      return known.1;
   }
   let key = [format!("%:{channel:020}")];
   let owners = std::fs::read_dir(files.join("store"))
      .into_iter()
      .flatten()
      .filter_map(Result::ok)
      .filter_map(|entry| {
         let id = entry.file_name().to_str()?.parse::<u64>().ok()?;
         let database = entry.path().join("cache.sqlite");
         database.is_file().then_some((id, database))
      })
      .filter(|(_, database)| {
         store::query(database, "SELECT k FROM channels WHERE k LIKE ? LIMIT 1", &key)
            .ok()
            .is_some_and(|rows| rows.first("k").is_some())
      })
      .map(|(id, _)| id)
      .collect::<Vec<_>>();
   let owner = match owners.as_slice() {
      [only] => Some(*only),
      _ => known.1,
   };
   if owner != known.1
      && let Some(owner) = owner
   {
      log::info!("desktop account: the open chat belongs to account {owner}");
      if let Some(state) = phoenix_runtime::state() {
         last_front(&state.home, Some(owner));
      }
   }
   *known = (channel, owner);
   owner
}

fn guild_of<'a>(database: impl FnOnce() -> Option<&'a std::path::Path>, channel: u64) -> Option<String> {
   const MOST_KNOWN: usize = 256;
   const LOOK_AGAIN: Duration = Duration::from_secs(5);
   static KNOWN: std::sync::Mutex<Vec<(u64, Option<String>)>> = std::sync::Mutex::new(Vec::new());
   static MISSING: std::sync::Mutex<Option<(u64, Instant)>> = std::sync::Mutex::new(None);
   let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
   if let Some((_, guild)) = known.iter().find(|(seen, _)| *seen == channel) {
      return guild.clone();
   }
   let mut missing = MISSING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
   if missing.is_some_and(|(seen, at)| seen == channel && at.elapsed() < LOOK_AGAIN) {
      return None;
   }
   let rows = store::query(
      database()?,
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
      &[format!("%:{channel:020}")],
   )
   .ok()?;
   let Some(key) = rows.first("k").and_then(|cell| cell.text()) else {
      *missing = Some((channel, Instant::now()));
      return None;
   };
   drop(missing);
   let guild = key
      .split(':')
      .next()
      .and_then(|guild| guild.parse::<u64>().ok())
      .filter(|&guild| guild != 0)
      .map(|guild| guild.to_string());
   if known.len() >= MOST_KNOWN {
      known.clear();
   }
   known.push((channel, guild.clone()));
   guild
}

pub(crate) fn plugin_count<S: AsRef<str>>(names: &[S]) -> String {
   match names {
      [one] => format!("1 plugin: {}", one.as_ref()),
      [first, second] => format!("2 plugins: {}, {}", first.as_ref(), second.as_ref()),
      _ => format!("{} plugins", names.len()),
   }
}
