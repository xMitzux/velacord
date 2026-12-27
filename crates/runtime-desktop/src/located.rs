use std::{
   fs,
   num::NonZero,
   ops::Deref,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
   thread,
};

use phoenix_hook::image::{
   FunctionTable,
   Image,
};
use phoenix_runtime::located::{
   rebase,
   save as write_cache,
   span,
};
use phoenix_sigs::{
   Found,
   index::{
      Index,
      Isa,
   },
   locate::{
      self,
      autocomplete::{
         self,
         Autocomplete,
      },
      body_layout::{
         self,
         BodyLayout,
      },
      side_panel::{
         self,
         SidePanel,
      },
      build_expiry::{
         self,
         BuildExpiry,
      },
      call_idle::{
         self,
         GuildAfk,
      },
      channel::{
         self,
         ChannelSidebar,
      },
      chat::{
         self,
         PaneCommands,
      },
      commands::{
         self,
         BuiltinChoices,
         BuiltinCode,
         BuiltinLookup,
         BuiltinRun,
         BuiltinSections,
         BuiltinTable,
         Callee,
         Commands,
         OptionLayout,
      },
      counts::{
         self,
         PendingCounts,
      },
      dismiss_stack::{
         self,
         DismissStack,
      },
      emoji_menu::{
         self,
         EmojiMenu,
         EmojiShape,
         PickerMenu,
      },
      favorite_media::{
         self,
         FavoriteMedia,
      },
      fields::{
         self,
         TextFields,
      },
      gif_menu::{
         self,
         GifItem,
         GifMenu,
      },
      gpui::{
         self,
         Gpui,
      },
      gpui_layout::{
         self,
         GpuiLayout,
      },
      mana_theme::{
         self,
         ManaTheme,
         SceneDraw,
      },
      media_viewer::{
         self,
         AvatarViewer,
      },
      menu::{
         self,
         MessageMenu,
         SubmenuLayout,
         TargetMenus,
      },
      message::{
         self,
         MessageRow,
      },
      modal::{
         Deferred,
         self,
         HitboxBehavior,
         Modal,
      },
      rail::{
         self,
         List,
      },
      rail_entries::{
         self,
         RailEntries,
      },
      rail_pill::{
         self,
         RailPill,
      },
      rows::{
         self,
         DmRow,
      },
      scale_fade::{
         self,
         ScaleFade,
      },
      selectable::{
         self,
         Selectable,
      },
      server_tooltip::{
         self,
         Tooltip,
      },
      stream::{
         self,
         StreamQuality,
      },
      views::{
         self,
         Views,
      },
   },
};
use serde::{
   Deserialize,
   Serialize,
   de::DeserializeOwned,
};
use serde_json::{
   Map,
   Value,
};

const FILE: &str = "locators.json";

#[cfg(all(windows, x86_desktop))]
const SHIPPED: Option<&str> = Some(include_str!("../located/windows-x86_64.json"));
#[cfg(not(all(windows, x86_desktop)))]
const SHIPPED: Option<&str> = None;

pub struct LazyIndex<'img> {
   image: &'img Image<'img>,
   index: OnceLock<Index<'img>>,
}

impl<'img> LazyIndex<'img> {
   pub const fn new(image: &'img Image<'img>) -> Self {
      Self {
         image,
         index: OnceLock::new(),
      }
   }

   pub fn hookable(&self, func: usize) -> Found<String> {
      #[cfg(target_arch = "x86_64")]
      return locate::entry_moved(self.image, func)
         .map(|moved| format!("{func:#x} ({moved} bytes moved)"));
      #[cfg(not(target_arch = "x86_64"))]
      match self.image.function_bounds(func) {
         Some((start, end)) if start == func => {
            phoenix_sigs::locate::opening_hookable(self.image, func, end)
               .map(|()| format!("{func:#x}"))
         },
         _ => phoenix_sigs::locate::hookable(self, func),
      }
   }
}

impl<'img> Deref for LazyIndex<'img> {
   type Target = Index<'img>;

   fn deref(&self) -> &Index<'img> {
      self.index.get_or_init(|| {
         let started = std::time::Instant::now();
         let index = Index::new(self.image, Isa::HOST);
         log::info!(
            "locators: indexed Discord's code in {:?}",
            started.elapsed()
         );
         index
      })
   }
}

pub struct Locator<T> {
   name:   &'static str,
   locate: fn(&LazyIndex<'_>) -> Found<T>,
}

impl<T: Serialize + DeserializeOwned> Locator<T> {
   const fn new(name: &'static str, locate: fn(&LazyIndex<'_>) -> Found<T>) -> Self {
      Self { name, locate }
   }

   pub fn get(&self, ix: &LazyIndex<'_>) -> Found<T> {
      get(self.name, || (self.locate)(ix))
   }
}

trait Prefetch: Sync {
   fn name(&self) -> &'static str;
   fn run(&self, ix: &LazyIndex<'_>);
}

impl<T: Serialize + DeserializeOwned> Prefetch for Locator<T> {
   fn name(&self) -> &'static str {
      self.name
   }

   fn run(&self, ix: &LazyIndex<'_>) {
      let _ = self.get(ix);
   }
}

pub static ACCESS_GATE: Locator<usize> = Locator::new("locate::access_gate", |ix| {
   locate::access_gate(ix).map(|func| func.start)
});
pub static BUILD_EXPIRY: Locator<BuildExpiry> =
   Locator::new("build_expiry::state", |ix| build_expiry::state(ix));
pub static GPUI: Locator<Gpui> = Locator::new("locate::gpui::gpui", |ix| gpui::gpui(ix));
#[cfg(any(x86_desktop, arm64_desktop))]
pub static COMPOSER_INPUT: Locator<gpui::composer_input::ComposerInput> =
   Locator::new("gpui::composer_input", |ix| gpui::composer_input::locate(ix));
#[cfg(any(x86_desktop, target_os = "macos"))]
pub static RICH_TEXT_FOCUS: Locator<gpui::composer_input::RichTextFocus> =
   Locator::new("gpui::composer_input::focus", |ix| gpui::composer_input::focus(ix));
pub static GPUI_LAYOUTS: Locator<GpuiLayout> = Locator::new("gpui_layout::gpui_layouts", |ix| {
   gpui_layout::gpui_layouts(ix, &GPUI.get(ix)?)
});
pub static MODAL: Locator<Modal> = Locator::new("modal::modal", |ix| {
   let layout = GPUI_LAYOUTS.get(ix)?;
   modal::modal(ix, GPUI.get(ix)?.div_into_any, &layout.div)
});
pub static HITBOX_BEHAVIOR: Locator<HitboxBehavior> =
   Locator::new("modal::hitbox_behavior", |ix| {
      let layout = GPUI_LAYOUTS.get(ix)?;
      let listeners = MODAL.get(ix)?.dismiss.mouse_down_listeners;
      modal::hitbox_behavior(ix, &layout.div, listeners)
   });
#[cfg(any(x86_desktop, target_os = "macos"))]
pub static VIEW_NOTIFY: Locator<gpui::ViewNotify> =
   Locator::new("gpui::view_notify", |ix| gpui::view_notify(ix));
#[cfg(any(x86_desktop, target_os = "macos"))]
pub static APP_BORROW: Locator<gpui::AppBorrow> =
   Locator::new("gpui::app_borrow", |ix| gpui::app_borrow(ix));
#[cfg(all(target_os = "linux", x86_desktop))]
pub static LINUX_EVENT_LOOP: Locator<gpui::LinuxEventLoop> =
   Locator::new("gpui::linux_event_loop", |ix| gpui::linux_event_loop(ix));
#[cfg(all(target_os = "linux", x86_desktop))]
pub static LINUX_CLIPBOARD: Locator<locate::clipboard::Clipboard> =
   Locator::new("clipboard::clipboard", |ix| locate::clipboard::clipboard(ix));
#[cfg(x86_desktop)]
pub static FORGET_MEDIA: Locator<locate::image::ForgetMedia> = Locator::new("image::forget_media", |ix| {
   locate::image::forget_media(ix, &APP_BORROW.get(ix)?)
});
pub static TEXT_FIELDS: Locator<TextFields> =
   Locator::new("fields::text_fields", |ix| fields::text_fields(ix));
pub static DEFERRED: Locator<Deferred> =
   Locator::new("modal::deferred", |ix| modal::deferred(ix));
pub static ANIMATION_FRAME: Locator<usize> =
   Locator::new("modal::animation_frame", |ix| modal::animation_frame(ix));
pub static MESSAGE_CONTEXT_MENU: Locator<MessageMenu> =
   Locator::new("menu::message_context_menu", |ix| {
      menu::message_context_menu(ix)
   });
pub static TARGET_MENUS: Locator<TargetMenus> = Locator::new("menu::target_menus", |ix| {
   let item = MESSAGE_CONTEXT_MENU.get(ix)?.layout.size;
   menu::target_menus(ix, item)
});
pub static STREAM_MENUS: Locator<locate::stream_menu::StreamMenus> =
   Locator::new("stream_menu::stream_menus", |ix| {
      let menu = MESSAGE_CONTEXT_MENU.get(ix)?;
      locate::stream_menu::stream_menus(ix, menu.layout.size, menu.props_new)
   });
pub static FOLDER_MENU: Locator<locate::folder_menu::FolderMenu> =
   Locator::new("folder_menu::folder_menu", |ix| {
      let server = TARGET_MENUS.get(ix)?.guild?;
      let items = server.items.ok_or("the server menu has no item rows")?;
      locate::folder_menu::folder_menu(ix, server.build, items)
   });
pub static DM_ROW: Locator<DmRow> = Locator::new("rows::dm_row", |ix| rows::dm_row(ix));
#[cfg(target_os = "linux")]
pub static PRIMARY_DISPLAY: Locator<locate::LinuxPrimaryDisplay> =
   Locator::new("locate::linux_primary_display", |ix| {
      locate::linux_primary_display(ix)
   });
#[cfg(target_os = "linux")]
pub static WAYLAND_FRAME: Locator<locate::WaylandFrame> =
   Locator::new("locate::wayland_frame", |ix| locate::wayland_frame(ix));
pub static SUBMENU: Locator<SubmenuLayout> = Locator::new("menu::submenu", |ix| menu::submenu(ix));
pub static MANA_THEME: Locator<ManaTheme> =
   Locator::new("mana_theme::mana_theme", |ix| mana_theme::mana_theme(ix));
pub static VOICE_NAME: Locator<phoenix_sigs::locate::voice_name::VoiceName> =
   Locator::new("voice_name::styled", |ix| {
      phoenix_sigs::locate::voice_name::voice_name(ix)
   });
pub static SCENE_DRAW: Locator<SceneDraw> =
   Locator::new("mana_theme::scene_draw", |ix| mana_theme::scene_draw(ix));
#[cfg(all(x86_desktop, any(windows, target_os = "linux")))]
pub static WINDOW_FRAMES: Locator<phoenix_sigs::locate::frames::WindowFrames> =
   Locator::new("frames::window_frames", |ix| {
      phoenix_sigs::locate::frames::window_frames(ix)
   });
pub static COMMANDS: Locator<Commands> =
   Locator::new("commands::commands", |ix| commands::commands(ix));
pub static BUILTIN_TABLE: Locator<BuiltinTable> =
   Locator::new("commands::builtin_table", |ix| commands::builtin_table(ix));
pub static BUILTIN_CODE: Locator<BuiltinCode> = Locator::new("commands::builtin_code", |ix| {
   commands::builtin_code(ix, &BUILTIN_TABLE.get(ix)?)
});
pub static SUBMIT: Locator<Callee> = Locator::new("commands::submit", |ix| commands::submit(ix));
pub static BUILTIN_RUN: Locator<BuiltinRun> = Locator::new("commands::builtin_run", |ix| {
   commands::builtin_run(ix, &BUILTIN_CODE.get(ix)?)
});
pub static BUILTIN_LOOKUP: Locator<BuiltinLookup> =
   Locator::new("commands::builtin_lookup", |ix| {
      commands::builtin_lookup(
         ix,
         &BUILTIN_TABLE.get(ix)?,
         &BUILTIN_RUN.get(ix)?,
         SUBMIT.get(ix)?,
      )
   });
pub static BUILTIN_ANALYTICS: Locator<Callee> = Locator::new("commands::builtin_analytics", |ix| {
   commands::builtin_analytics(ix, &BUILTIN_LOOKUP.get(ix)?)
});
pub static BUILTIN_CHOICES: Locator<BuiltinChoices> =
   Locator::new("commands::builtin_choices", |ix| {
      commands::builtin_choices(ix, &BUILTIN_CODE.get(ix)?)
   });
pub static BUILTIN_OPTIONS: Locator<OptionLayout> =
   Locator::new("commands::builtin_option_layout", |ix| {
      commands::builtin_option_layout(ix, &BUILTIN_CHOICES.get(ix)?)
   });
pub static BUILTIN_SECTIONS: Locator<BuiltinSections> =
   Locator::new("commands::builtin_sections", |ix| {
      commands::builtin_sections(ix, &BUILTIN_TABLE.get(ix)?, &BUILTIN_CODE.get(ix)?)
   });
pub static GUILD_AFK: Locator<GuildAfk> =
   Locator::new("call_idle::guild_afk", |ix| call_idle::guild_afk(ix));
pub static VIEWS: Locator<Views> = Locator::new("views::views", |ix| views::views(ix));
pub static PANE_COMMANDS: Locator<PaneCommands> =
   Locator::new("chat::pane_commands", |ix| chat::pane_commands(ix));
pub static AVATAR_VIEWER: Locator<AvatarViewer> =
   Locator::new("media_viewer::avatar_viewer", |ix| {
      media_viewer::avatar_viewer(ix)
   });
pub static FAVORITE_MEDIA: Locator<FavoriteMedia> =
   Locator::new("favorite_media::favorite_media", |ix| {
      favorite_media::favorite_media(ix)
   });
pub static GIF_MENU: Locator<GifMenu> =
   Locator::new("gif_menu::gif_menu", |ix| gif_menu::gif_menu(ix));
pub static GIF_ITEM: Locator<GifItem> =
   Locator::new("gif_menu::gif_item", |ix| gif_menu::gif_item(ix));
pub static EMOJI_MENU: Locator<EmojiMenu> = Locator::new("emoji_menu::emoji_menu", |ix| {
   emoji_menu::emoji_menu(ix, &GIF_MENU.get(ix)?)
});
pub static PICKER_MENU: Locator<PickerMenu> = Locator::new("emoji_menu::picker_menu", |ix| {
   let items = TARGET_MENUS
      .get(ix)?
      .guild?
      .items
      .ok_or("the server menu has no item rows")?;
   emoji_menu::picker_menu(ix, items.new, items.size)
});
pub static EMOJI_SHAPE: Locator<EmojiShape> =
   Locator::new("emoji_menu::emoji_shape", |ix| emoji_menu::emoji_shape(ix));
pub static AUTOCOMPLETE: Locator<Autocomplete> =
   Locator::new("autocomplete::autocomplete", |ix| autocomplete::autocomplete(ix));
pub static PENDING_COUNTS: Locator<PendingCounts> =
   Locator::new("counts::pending_counts", |ix| counts::pending_counts(ix));
pub static SELECTABLE: Locator<Selectable> =
   Locator::new("selectable::selectable", |ix| selectable::selectable(ix));
pub static SELECTION_COPY: Locator<usize> =
   Locator::new("selectable::copy_selection", |ix| selectable::copy_selection(ix));
pub static RAIL_LIST: Locator<List> = Locator::new("rail::list", |ix| rail::list(ix));
pub static RAIL_ITEM: Locator<usize> = Locator::new("rail::item", |ix| rail::item(ix));
#[cfg(x86_desktop)]
pub static DM_LIST: Locator<locate::dm_list::DmList> =
   Locator::new("dm_list::dm_list", |ix| locate::dm_list::dm_list(ix));
pub static RAIL_ENTRIES: Locator<RailEntries> = Locator::new("rail_entries::entries", |ix| {
   rail_entries::entries(ix, RAIL_ITEM.get(ix)?)
});
#[cfg(all(windows, x86_desktop))]
pub static RAIL_FOLDERS: Locator<locate::rail_folders::RailFolders> =
   Locator::new("rail_folders::folders", |ix| locate::rail_folders::folders(ix, RAIL_ITEM.get(ix)?));
#[cfg(all(windows, x86_desktop))]
pub static RAIL_ROWS: Locator<locate::rail_folders::RailRows> =
   Locator::new("rail_folders::rows", |ix| locate::rail_folders::rows(ix, RAIL_ITEM.get(ix)?, RAIL_FOLDERS.get(ix)?.open));
#[cfg(all(windows, x86_desktop))]
pub static RAIL_TIPS: Locator<locate::rail::RailTips> = Locator::new("rail::tips", |ix| locate::rail::tips(ix));
pub static RAIL_ZONE: Locator<usize> = Locator::new("rail::drop_zone", |ix| locate::rail::drop_zone(ix));
pub static BLOB_MASK: Locator<locate::blob_mask::BlobMask> =
   Locator::new("blob_mask::blob_mask", |ix| locate::blob_mask::blob_mask(ix));
pub static RAIL_PILL: Locator<RailPill> =
   Locator::new("rail_pill::pill", |ix| rail_pill::pill(ix));
pub static DISMISS_STACK: Locator<DismissStack> =
   Locator::new("dismiss_stack::dismiss_stack", |ix| {
      dismiss_stack::dismiss_stack(ix)
   });
pub static BODY_LAYOUT: Locator<BodyLayout> = Locator::new("body_layout::body_layout", |ix| {
   let style = GPUI_LAYOUTS.get(ix)?.style;
   body_layout::body_layout(ix, &CHANNEL_SIDEBAR.get(ix)?, &style)
});
#[cfg(x86_desktop)]
pub static POST_FILL: Locator<locate::post_bar::PostFill> =
   Locator::new("post_bar::fill", |ix| locate::post_bar::post_fill(ix));
#[cfg(x86_desktop)]
pub static OWN_DRAWING: Locator<locate::own_drawing::OwnDrawing> =
   Locator::new("own_drawing::own_drawing", |ix| {
      locate::own_drawing::own_drawing(ix, POST_FILL.get(ix)?.drawn, HEADER.get(ix)?.child_node)
   });
pub static SIDE_PANEL: Locator<SidePanel> = Locator::new("side_panel::side_panel", |ix| {
   side_panel::side_panel(ix, GPUI.get(ix)?.div_new)
});
pub static PAGE: Locator<usize> = Locator::new("side_panel::page", |ix| {
   side_panel::page(ix, GPUI.get(ix)?.div_new)
});
pub static TEXT_END: Locator<locate::text_end::TextEnd> =
   Locator::new("text_end::text_end", |ix| locate::text_end::text_end(ix));
pub static CHANNEL_SIDEBAR: Locator<ChannelSidebar> =
   Locator::new("channel::channel_sidebar", |ix| {
      channel::channel_sidebar(ix)
   });
pub static STREAM_QUALITY: Locator<StreamQuality> =
   Locator::new("stream::stream_quality", |ix| stream::stream_quality(ix));
pub static STREAM_SHAPE: Locator<locate::stream_picture::StreamShape> =
   Locator::new("stream_picture::shape", |ix| locate::stream_picture::shape(ix));
pub static STREAM_UPSCALE: Locator<locate::stream_picture::StreamUpscale> =
   Locator::new("stream_picture::upscale", |ix| locate::stream_picture::upscale(ix));
pub static CAMERA_PICTURE: Locator<usize> =
   Locator::new("camera::picture_decoder", |ix| locate::camera::picture_decoder(ix));
pub static SERVER_TOOLTIP: Locator<Tooltip> =
   Locator::new("server_tooltip::tooltip", |ix| server_tooltip::tooltip(ix));
pub static HEADER: Locator<locate::header::MessageHeader> =
   Locator::new("header::message_header", |ix| locate::header::message_header(ix));
pub static HEADER_TEXT: Locator<locate::header::NodeText> =
   Locator::new("header::node_text", |ix| {
      locate::header::node_text(ix, &HEADER.get(ix)?)
   });
#[cfg(x86_desktop)]
pub static HEADER_IMAGE: Locator<locate::header::NodeImage> =
   Locator::new("header::node_image", |ix| {
      locate::header::node_image(ix, &HEADER.get(ix)?)
   });
#[cfg(x86_desktop)]
pub static HEADER_TOOLTIP: Locator<locate::header::NodeTooltip> =
   Locator::new("header::node_tooltip", |ix| {
      locate::header::node_tooltip(ix, &HEADER.get(ix)?)
   });
#[cfg(x86_desktop)]
pub static NAME_STYLE: Locator<locate::header::NameStyle> =
   Locator::new("header::name_style", |ix| {
      locate::header::name_style(ix, &HEADER.get(ix)?)
   });
pub static MESSAGE_ROW: Locator<MessageRow> =
   Locator::new("message::message_row", |ix| message::message_row(ix));
pub static SCALE_FADE: Locator<ScaleFade> =
   Locator::new("scale_fade::scale_fade", |ix| scale_fade::scale_fade(ix));
#[cfg(x86_desktop)]
pub static BLUR: Locator<locate::blur::Blur> =
   Locator::new("blur::blur", |ix| locate::blur::blur(ix));
pub static FOLDER_GRID: Locator<locate::folder_icon::FolderGrid> =
   Locator::new("folder_icon::folder_grid", |ix| {
      let interactivity = GPUI_LAYOUTS.get(ix)?.div.interactivity_size;
      let img = get("image::img_builders", || {
         locate::image::img_builders(ix, interactivity)
      })?;
      locate::folder_icon::folder_grid(ix, img.new)
   });

pub static SCROLL_HANDLE: Locator<locate::scroll::ScrollHandle> =
   Locator::new("scroll::scroll_handle", |ix| locate::scroll::scroll_handle(ix));
pub static MOUSE_MOVE: Locator<locate::scroll::MouseMove> =
   Locator::new("scroll::mouse_move", |ix| locate::scroll::mouse_move(ix));
pub static LOCK_BADGES: Locator<Vec<locate::CodePatch>> =
   Locator::new("sticker::lock_badges2", |ix| locate::sticker::lock_badges(ix));
pub static CLICKABLE: Locator<locate::clickable::Clickable> =
   Locator::new("clickable::clickable", |ix| locate::clickable::clickable(ix));
pub static SETTINGS_VISIBILITY: Locator<Vec<locate::settings::VisibilityGuard>> =
   Locator::new("locate::settings_visibility", |ix| locate::settings::settings_visibility(ix));
#[cfg(target_arch = "x86_64")]
pub static PLUGIN_REQUESTS: Locator<locate::http::PluginRequests> =
   Locator::new("http::plugin_requests", |ix| {
      let transport = get("http::http_transport", || locate::http::http_transport(ix))?;
      locate::http::plugin_requests(ix, &transport)
   });

pub fn prefetch(ix: &LazyIndex<'_>) {
   let locators: &[&dyn Prefetch] = &[
      &FAVORITE_MEDIA,
      &TARGET_MENUS,
      #[cfg(target_arch = "x86_64")]
      &PLUGIN_REQUESTS,
      &VOICE_NAME,
      #[cfg(x86_desktop)]
      &DM_LIST,
      #[cfg(x86_desktop)]
      &PICKER_MENU,
      #[cfg(all(x86_desktop, any(windows, target_os = "linux")))]
      &WINDOW_FRAMES,
      &MESSAGE_CONTEXT_MENU,
      &LOCK_BADGES,
      &CLICKABLE,
      &SCROLL_HANDLE,
      &MOUSE_MOVE,
      &SETTINGS_VISIBILITY,
      &RAIL_PILL,
      #[cfg(all(windows, x86_desktop))]
      &RAIL_FOLDERS,
      #[cfg(all(windows, x86_desktop))]
      &RAIL_ROWS,
      &ACCESS_GATE,
      #[cfg(any(x86_desktop, arm64_desktop))]
      &COMPOSER_INPUT,
      &TEXT_FIELDS,
      &ANIMATION_FRAME,
      #[cfg(any(x86_desktop, target_os = "macos"))]
      &VIEW_NOTIFY,
      #[cfg(any(x86_desktop, target_os = "macos"))]
      &APP_BORROW,
      #[cfg(x86_desktop)]
      &FORGET_MEDIA,
      #[cfg(all(target_os = "linux", x86_desktop))]
      &LINUX_EVENT_LOOP,
      #[cfg(all(target_os = "linux", x86_desktop))]
      &LINUX_CLIPBOARD,
      &DM_ROW,
      &MODAL,
      &HITBOX_BEHAVIOR,
      &DEFERRED,
      #[cfg(target_os = "linux")]
      &PRIMARY_DISPLAY,
      #[cfg(target_os = "linux")]
      &WAYLAND_FRAME,
      &SUBMENU,
      &BUILD_EXPIRY,
      &MANA_THEME,
      &COMMANDS,
      &BUILTIN_TABLE,
      &BUILTIN_CODE,
      &SUBMIT,
      &BUILTIN_RUN,
      &BUILTIN_LOOKUP,
      &BUILTIN_ANALYTICS,
      &BUILTIN_CHOICES,
      &BUILTIN_OPTIONS,
      &BUILTIN_SECTIONS,
      &GUILD_AFK,
      &VIEWS,
      &PANE_COMMANDS,
      &SCENE_DRAW,
      &AVATAR_VIEWER,
      #[cfg(x86_desktop)]
      &GIF_MENU,
      #[cfg(x86_desktop)]
      &GIF_ITEM,
      #[cfg(x86_desktop)]
      &EMOJI_MENU,
      #[cfg(x86_desktop)]
      &EMOJI_SHAPE,
      #[cfg(x86_desktop)]
      &AUTOCOMPLETE,
      &PENDING_COUNTS,
      &SELECTABLE,
      &SELECTION_COPY,
      &RAIL_ITEM,
      &DISMISS_STACK,
      &CHANNEL_SIDEBAR,
      &TEXT_END,
      &BODY_LAYOUT,
      &SIDE_PANEL,
      &PAGE,
      &STREAM_QUALITY,
      &STREAM_SHAPE,
      &STREAM_UPSCALE,
      &STREAM_MENUS,
      &FOLDER_MENU,
      &CAMERA_PICTURE,
      &SERVER_TOOLTIP,
      #[cfg(x86_desktop)]
      &MESSAGE_ROW,
      #[cfg(any(x86_desktop, target_os = "macos"))]
      &HEADER_TEXT,
      #[cfg(x86_desktop)]
      &NAME_STYLE,
      #[cfg(x86_desktop)]
      &HEADER_IMAGE,
      #[cfg(x86_desktop)]
      &HEADER_TOOLTIP,
      &FOLDER_GRID,
      #[cfg(x86_desktop)]
      &BLUR,
   ];
   let missing = cache().as_ref().map(|cache| {
      locators
         .iter()
         .filter(|locator| !cache.saved.results.contains_key(locator.name()))
         .collect::<Vec<_>>()
   });
   let Some(missing) = missing else {
      return;
   };
   let next = AtomicUsize::new(0);
   let workers = thread::available_parallelism()
      .map_or(1, NonZero::get)
      .min(missing.len());
   thread::scope(|scope| {
      for _ in 0..workers {
         scope.spawn(|| {
            while let Some(locator) = missing.get(next.fetch_add(1, Ordering::Relaxed)) {
               locator.run(ix);
            }
         });
      }
   });
}

#[derive(Serialize, Deserialize)]
struct Saved {
   key:     String,
   base:    u64,
   end:     u64,
   results: Map<String, Value>,
}

struct Cache {
   path:    PathBuf,
   saved:   Saved,
   changed: bool,
   reused:  usize,
   found:   usize,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn cache() -> std::sync::MutexGuard<'static, Option<Cache>> {
   CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn load(image: &Image<'_>, home: &Path) {
   let Some((base, end)) = span(image) else {
      return;
   };
   let build = build(image);
   let key = key(&build, image);
   let path = home.join(FILE);
   let mut changed = false;
   let results = fs::read(&path)
      .ok()
      .and_then(|bytes| known(&bytes, &key, base))
      .or_else(|| {
         let found = known(SHIPPED?.as_bytes(), &build, base)?;
         log::info!("locators: {} came with this version of Velacord", found.len());
         changed = true;
         Some(found)
      })
      .unwrap_or_default();
   *cache() = Some(Cache {
      path,
      saved: Saved {
         key,
         base,
         end,
         results,
      },
      changed,
      reused: 0,
      found: 0,
   });
}

fn known(bytes: &[u8], key: &str, base: u64) -> Option<Map<String, Value>> {
   let mut saved = serde_json::from_slice::<Saved>(bytes)
      .ok()
      .filter(|saved| saved.key == key)?;
   let moved = base.wrapping_sub(saved.base);
   if moved != 0 {
      for value in saved.results.values_mut() {
         rebase(value, saved.base..saved.end, moved);
      }
   }
   Some(saved.results)
}

pub fn get<T: Serialize + DeserializeOwned>(
   name: &'static str,
   locate: impl FnOnce() -> Found<T>,
) -> Found<T> {
   let saved = cache()
      .as_ref()
      .and_then(|cache| cache.saved.results.get(name).cloned());
   if let Some(saved) = saved
      && let Ok(found) = serde_json::from_value::<Result<T, String>>(saved)
   {
      if let Some(cache) = cache().as_mut() {
         cache.reused += 1;
      }
      return found;
   }
   let started = std::time::Instant::now();
   let found = locate();
   let took = started.elapsed();
   if took > std::time::Duration::from_millis(300) {
      log::info!("locators: {name} took {took:?}");
   }
   if let Some(cache) = cache().as_mut()
      && let Ok(value) = serde_json::to_value(&found)
   {
      cache.saved.results.insert(name.to_owned(), value);
      cache.changed = true;
      cache.found += 1;
   }
   found
}

pub fn save() {
   let Some(cache) = cache().take() else {
      return;
   };
   log::info!(
      "locators: {} reused, {} found on this build",
      cache.reused,
      cache.found
   );
   if !cache.changed {
      return;
   }
   if let Err(err) = write_cache(&cache.path, &cache.saved) {
      log::warn!("locators: could not save {}: {err}", cache.path.display());
   }
}

fn key(build: &str, image: &Image<'_>) -> String {
   let modified = fs::metadata(&image.path)
      .ok()
      .and_then(|file| file.modified().ok())
      .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
      .map_or(0, |time| time.as_nanos());
   format!("{build}:{modified}")
}

fn build(image: &Image<'_>) -> String {
   let size = fs::metadata(&image.path).map_or(0, |file| file.len());
   let build = image.build_id.as_ref().map_or_else(
      || {
         match &image.table {
            FunctionTable::Pdata(pdata) => pdata.bytes(image).map_or(0, fnv),
            _ => 0,
         }
      },
      |id| fnv(id.as_bytes()),
   );
   format!("{}:{size}:{build}", phoenix_sigs::SOURCE)
}

fn fnv(bytes: &[u8]) -> u64 {
   bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, &byte| {
      (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   const WINDOWS: &str = include_str!("../located/windows-x86_64.json");

   #[test]
   fn the_shipped_places_come_from_the_current_search_code() {
      let saved = serde_json::from_str::<Saved>(WINDOWS).unwrap();
      let source = saved.key.split(':').next().unwrap();
      assert_eq!(
         source,
         phoenix_sigs::SOURCE,
         "the search code changed, start Discord with this build and run scripts/ship-places.mjs"
      );
      assert!(saved.results.len() > 150, "only {} places", saved.results.len());
   }

   #[test]
   fn a_place_list_only_counts_for_its_own_build() {
      let saved = Saved {
         key:     "source:10:20".to_owned(),
         base:    0x1_4000_0000,
         end:     0x1_5000_0000,
         results: serde_json::from_str(r#"{"a::b": {"Ok": [5368713216, 136]}}"#).unwrap(),
      };
      let bytes = serde_json::to_vec(&saved).unwrap();
      assert!(known(&bytes, "source:10:21", 0x1_4000_0000).is_none());
      assert!(known(b"{", "source:10:20", 0x1_4000_0000).is_none());
      let found = known(&bytes, "source:10:20", 0x7_0000_0000).unwrap();
      assert_eq!(found["a::b"]["Ok"], serde_json::json!([0x7_0000_1000_u64, 136]));
   }
}
