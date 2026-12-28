use phoenix_sigs::locate;

use super::{
   Place,
   Search,
   get,
};

macro_rules! places {
   ($(
      $(#[$on:meta])*
      $place:ident: $found:ty = $name:literal, $early:expr, |$ix:ident| $find:expr;
   )*) => {
      $(
         $(#[$on])*
         pub static $place: Place<$found> = Place::new($name, $early, |$ix| $find);
      )*

      pub(super) const ALL: &[&dyn Search] = &[$($(#[$on])* &$place),*];

      #[cfg(test)]
      pub(super) const NAMES: &[&str] = &[$($name),*];
   };
}

const EARLY: bool = true;
const LATER: bool = false;
const ON_X86: bool = cfg!(x86_desktop);

places! {
   FAVORITE_MEDIA: locate::favorite_media::FavoriteMedia = "favorite_media::favorite_media", EARLY,
      |ix| locate::favorite_media::favorite_media(ix);
   TARGET_MENUS: locate::menu::TargetMenus = "menu::target_menus", EARLY,
      |ix| locate::menu::target_menus(ix, MESSAGE_CONTEXT_MENU.get(ix)?.item.bytes);
   #[cfg(target_arch = "x86_64")]
   PLUGIN_REQUESTS: locate::http::PluginRequests = "http::plugin_requests", EARLY,
      |ix| {
         let transport = get("http::http_transport", || locate::http::http_transport(ix))?;
         locate::http::plugin_requests(ix, &transport)
      };
   VOICE_NAME: locate::voice_name::VoiceName = "voice_name::styled", EARLY,
      |ix| locate::voice_name::voice_name(ix);
   #[cfg(x86_desktop)]
   DM_LIST: locate::dm_list::DmList = "dm_list::dm_list", EARLY,
      |ix| locate::dm_list::dm_list(ix);
   PICKER_MENU: locate::emoji_menu::PickerMenu = "emoji_menu::picker_menu", ON_X86,
      |ix| {
         let rows = TARGET_MENUS.get(ix)?.guild?.plain;
         let rows = rows.ok_or("the server menu has no item rows")?;
         locate::emoji_menu::picker_menu(ix, rows.make, rows.bytes)
      };
   #[cfg(all(x86_desktop, any(windows, target_os = "linux")))]
   WINDOW_FRAMES: locate::frames::WindowFrames = "frames::window_frames", EARLY,
      |ix| locate::frames::window_frames(ix);
   MESSAGE_CONTEXT_MENU: locate::menu::MessageMenu = "menu::message_context_menu", EARLY,
      |ix| locate::menu::message_context_menu(ix);
   LOCK_BADGES: Vec<locate::CodePatch> = "sticker::lock_badges2", EARLY,
      |ix| locate::sticker::lock_badges(ix);
   CLICKABLE: locate::clickable::Clickable = "clickable::clickable", EARLY,
      |ix| locate::clickable::clickable(ix);
   SCROLL_HANDLE: locate::scroll::ScrollHandle = "scroll::scroll_handle", EARLY,
      |ix| locate::scroll::scroll_handle(ix);
   MOUSE_MOVE: locate::scroll::MouseMove = "scroll::mouse_move", EARLY,
      |ix| locate::scroll::mouse_move(ix);
   SETTINGS_VISIBILITY: Vec<locate::settings::VisibilityGuard> = "locate::settings_visibility", EARLY,
      |ix| locate::settings::settings_visibility(ix);
   RAIL_PILL: locate::rail_pill::RailPill = "rail_pill::pill", EARLY,
      |ix| locate::rail_pill::pill(ix);
   #[cfg(all(windows, x86_desktop))]
   RAIL_FOLDERS: locate::rail_folders::RailFolders = "rail_folders::folders", EARLY,
      |ix| locate::rail_folders::folders(ix, RAIL_ITEM.get(ix)?);
   #[cfg(all(windows, x86_desktop))]
   RAIL_ROWS: locate::rail_folders::RailRows = "rail_folders::rows", EARLY,
      |ix| locate::rail_folders::rows(ix, RAIL_ITEM.get(ix)?, RAIL_FOLDERS.get(ix)?.open);

   ACCESS_GATE: usize = "locate::access_gate", EARLY,
      |ix| Ok(locate::access_gate(ix)?.start);
   BUILD_EXPIRY: locate::build_expiry::BuildExpiry = "build_expiry::state", EARLY,
      |ix| locate::build_expiry::state(ix);

   GPUI: locate::gpui::Gpui = "locate::gpui::gpui", LATER,
      |ix| locate::gpui::gpui(ix);
   GPUI_LAYOUTS: locate::gpui_layout::GpuiLayout = "gpui_layout::gpui_layouts", LATER,
      |ix| locate::gpui_layout::gpui_layouts(ix, &GPUI.get(ix)?);
   #[cfg(any(x86_desktop, arm64_desktop))]
   COMPOSER_INPUT: locate::gpui::composer_input::ComposerInput = "gpui::composer_input", EARLY,
      |ix| locate::gpui::composer_input::locate(ix);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   RICH_TEXT_FOCUS: locate::gpui::composer_input::RichTextFocus = "gpui::composer_input::focus", LATER,
      |ix| locate::gpui::composer_input::focus(ix);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   VIEW_NOTIFY: locate::gpui::ViewNotify = "gpui::view_notify", EARLY,
      |ix| locate::gpui::view_notify(ix);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   APP_BORROW: locate::gpui::AppBorrow = "gpui::app_borrow", EARLY,
      |ix| locate::gpui::app_borrow(ix);
   #[cfg(all(target_os = "linux", x86_desktop))]
   LINUX_EVENT_LOOP: locate::gpui::LinuxEventLoop = "gpui::linux_event_loop", EARLY,
      |ix| locate::gpui::linux_event_loop(ix);
   #[cfg(all(target_os = "linux", x86_desktop))]
   LINUX_CLIPBOARD: locate::clipboard::Clipboard = "clipboard::clipboard", EARLY,
      |ix| locate::clipboard::clipboard(ix);
   #[cfg(target_os = "linux")]
   PRIMARY_DISPLAY: locate::LinuxPrimaryDisplay = "locate::linux_primary_display", EARLY,
      |ix| locate::linux_primary_display(ix);
   #[cfg(target_os = "linux")]
   WAYLAND_FRAME: locate::WaylandFrame = "locate::wayland_frame", EARLY,
      |ix| locate::wayland_frame(ix);

   MODAL: locate::modal::Modal = "modal::modal", EARLY,
      |ix| {
         let div = GPUI_LAYOUTS.get(ix)?.div;
         locate::modal::modal(ix, GPUI.get(ix)?.div.finish, &div)
      };
   HITBOX_BEHAVIOR: locate::modal::HitboxBehavior = "modal::hitbox_behavior", EARLY,
      |ix| {
         let div = GPUI_LAYOUTS.get(ix)?.div;
         locate::modal::hitbox_behavior(ix, &div, MODAL.get(ix)?.dismiss.listeners.at)
      };
   DEFERRED: locate::modal::Deferred = "modal::deferred", EARLY,
      |ix| locate::modal::deferred(ix);
   ANIMATION_FRAME: usize = "modal::animation_frame", EARLY,
      |ix| locate::modal::animation_frame(ix);
   DISMISS_STACK: locate::dismiss_stack::DismissStack = "dismiss_stack::dismiss_stack", EARLY,
      |ix| locate::dismiss_stack::dismiss_stack(ix);
   TEXT_FIELDS: locate::fields::TextFields = "fields::text_fields", EARLY,
      |ix| locate::fields::text_fields(ix);
   SELECTABLE: locate::selectable::Selectable = "selectable::selectable", EARLY,
      |ix| locate::selectable::selectable(ix);
   SELECTION_COPY: usize = "selectable::copy_selection", EARLY,
      |ix| locate::selectable::copy_selection(ix);
   TEXT_END: locate::text_end::TextEnd = "text_end::text_end", EARLY,
      |ix| locate::text_end::text_end(ix);
   SCALE_FADE: locate::scale_fade::ScaleFade = "scale_fade::scale_fade", LATER,
      |ix| locate::scale_fade::scale_fade(ix);
   #[cfg(x86_desktop)]
   BLUR: locate::blur::Blur = "blur::blur", EARLY,
      |ix| locate::blur::blur(ix);
   MANA_THEME: locate::mana_theme::ManaTheme = "mana_theme::mana_theme", EARLY,
      |ix| locate::mana_theme::mana_theme(ix);
   SCENE_DRAW: locate::mana_theme::SceneDraw = "mana_theme::scene_draw", EARLY,
      |ix| locate::mana_theme::scene_draw(ix);
   VIEWS: locate::views::Views = "views::views", EARLY,
      |ix| locate::views::views(ix);

   SUBMENU: locate::menu::SubmenuLayout = "menu::submenu", EARLY,
      |ix| locate::menu::submenu(ix);
   STREAM_MENUS: locate::stream_menu::StreamMenus = "stream_menu::stream_menus", EARLY,
      |ix| {
         let menu = MESSAGE_CONTEXT_MENU.get(ix)?;
         locate::stream_menu::stream_menus(ix, menu.item.bytes, menu.calls.make)
      };
   FOLDER_MENU: locate::folder_menu::FolderMenu = "folder_menu::folder_menu", EARLY,
      |ix| {
         let server = TARGET_MENUS.get(ix)?.guild?;
         let rows = server.plain.ok_or("the server menu has no item rows")?;
         locate::folder_menu::folder_menu(ix, server.build, rows)
      };
   GIF_MENU: locate::gif_menu::GifMenu = "gif_menu::gif_menu", ON_X86,
      |ix| locate::gif_menu::gif_menu(ix);
   GIF_ITEM: locate::gif_menu::GifItem = "gif_menu::gif_item", ON_X86,
      |ix| locate::gif_menu::gif_item(ix);
   EMOJI_MENU: locate::emoji_menu::EmojiMenu = "emoji_menu::emoji_menu", ON_X86,
      |ix| locate::emoji_menu::emoji_menu(ix, &GIF_MENU.get(ix)?);
   EMOJI_SHAPE: locate::emoji_menu::EmojiShape = "emoji_menu::emoji_shape", ON_X86,
      |ix| locate::emoji_menu::emoji_shape(ix);

   COMMANDS: locate::commands::Commands = "commands::commands", EARLY,
      |ix| locate::commands::commands(ix);
   SUBMIT: locate::commands::Callee = "commands::submit", EARLY,
      |ix| locate::commands::submit(ix);
   BUILTIN_TABLE: locate::commands::BuiltinTable = "commands::builtin_table", EARLY,
      |ix| locate::commands::builtin_table(ix);
   BUILTIN_CODE: locate::commands::BuiltinCode = "commands::builtin_code", EARLY,
      |ix| locate::commands::builtin_code(ix, &BUILTIN_TABLE.get(ix)?);
   BUILTIN_RUN: locate::commands::BuiltinRun = "commands::builtin_run", EARLY,
      |ix| locate::commands::builtin_run(ix, &BUILTIN_CODE.get(ix)?);
   BUILTIN_LOOKUP: locate::commands::BuiltinLookup = "commands::builtin_lookup", EARLY,
      |ix| {
         let (table, run) = (BUILTIN_TABLE.get(ix)?, BUILTIN_RUN.get(ix)?);
         locate::commands::builtin_lookup(ix, &table, &run, SUBMIT.get(ix)?)
      };
   BUILTIN_ANALYTICS: locate::commands::Callee = "commands::builtin_analytics", EARLY,
      |ix| locate::commands::builtin_analytics(ix, &BUILTIN_LOOKUP.get(ix)?);
   BUILTIN_CHOICES: locate::commands::BuiltinChoices = "commands::builtin_choices", EARLY,
      |ix| locate::commands::builtin_choices(ix, &BUILTIN_CODE.get(ix)?);
   BUILTIN_OPTIONS: locate::commands::OptionLayout = "commands::builtin_option_layout", EARLY,
      |ix| locate::commands::builtin_option_layout(ix, &BUILTIN_CHOICES.get(ix)?);
   BUILTIN_SECTIONS: locate::commands::BuiltinSections = "commands::builtin_sections", EARLY,
      |ix| locate::commands::builtin_sections(ix, &BUILTIN_TABLE.get(ix)?, &BUILTIN_CODE.get(ix)?);
   AUTOCOMPLETE: locate::autocomplete::Autocomplete = "autocomplete::autocomplete", ON_X86,
      |ix| locate::autocomplete::autocomplete(ix);

   SERVER_TOOLTIP: locate::server_tooltip::Tooltip = "server_tooltip::tooltip", EARLY,
      |ix| locate::server_tooltip::tooltip(ix);
   RAIL_LIST: locate::rail::List = "rail::list", LATER,
      |ix| locate::rail::list(ix);
   RAIL_ITEM: usize = "rail::item", EARLY,
      |ix| locate::rail::item(ix);
   RAIL_ENTRIES: locate::rail_entries::RailEntries = "rail_entries::entries", LATER,
      |ix| locate::rail_entries::entries(ix, RAIL_ITEM.get(ix)?);
   #[cfg(all(windows, x86_desktop))]
   RAIL_TIPS: locate::rail::RailTips = "rail::tips", LATER,
      |ix| locate::rail::tips(ix);
   RAIL_ZONE: usize = "rail::drop_zone", LATER,
      |ix| locate::rail::drop_zone(ix);
   BLOB_MASK: locate::blob_mask::BlobMask = "blob_mask::blob_mask", LATER,
      |ix| locate::blob_mask::blob_mask(ix);
   FOLDER_GRID: locate::folder_icon::FolderGrid = "folder_icon::folder_grid", EARLY,
      |ix| locate::folder_icon::folder_grid(ix);
   DM_ROW: locate::rows::DmRow = "rows::dm_row", EARLY,
      |ix| locate::rows::dm_row(ix);
   PENDING_COUNTS: locate::counts::PendingCounts = "counts::pending_counts", EARLY,
      |ix| locate::counts::pending_counts(ix);
   CHANNEL_SIDEBAR: locate::channel::ChannelSidebar = "channel::channel_sidebar", EARLY,
      |ix| locate::channel::channel_sidebar(ix);
   BODY_LAYOUT: locate::body_layout::BodyLayout = "body_layout::body_layout", EARLY,
      |ix| {
         let style = GPUI_LAYOUTS.get(ix)?.style;
         locate::body_layout::body_layout(ix, &CHANNEL_SIDEBAR.get(ix)?, &style)
      };
   SIDE_PANEL: locate::side_panel::SidePanel = "side_panel::side_panel", EARLY,
      |ix| locate::side_panel::side_panel(ix, GPUI.get(ix)?.div.make);
   PAGE: usize = "side_panel::page", EARLY,
      |ix| locate::side_panel::page(ix, GPUI.get(ix)?.div.make);

   PANE_COMMANDS: locate::chat::PaneCommands = "chat::pane_commands", EARLY,
      |ix| locate::chat::pane_commands(ix);
   MESSAGE_ROW: locate::message::MessageRow = "message::message_row", ON_X86,
      |ix| locate::message::message_row(ix);
   HEADER: locate::header::MessageHeader = "header::message_header", LATER,
      |ix| locate::header::message_header(ix);
   HEADER_TEXT: locate::header::NodeText = "header::node_text",
      cfg!(any(x86_desktop, target_os = "macos")),
      |ix| locate::header::node_text(ix, &HEADER.get(ix)?);
   #[cfg(x86_desktop)]
   HEADER_IMAGE: locate::header::NodeLeaf = "header::node_image", EARLY,
      |ix| locate::header::node_image(ix, &HEADER.get(ix)?);
   #[cfg(x86_desktop)]
   HEADER_TOOLTIP: locate::header::NodeTooltip = "header::node_tooltip", EARLY,
      |ix| locate::header::node_tooltip(ix, &HEADER.get(ix)?);
   #[cfg(x86_desktop)]
   NAME_STYLE: locate::header::NameStyle = "header::name_style", EARLY,
      |ix| locate::header::name_style(ix, &HEADER.get(ix)?);
   #[cfg(x86_desktop)]
   POST_FILL: locate::post_bar::PostFill = "post_bar::fill", LATER,
      |ix| locate::post_bar::post_fill(ix);
   #[cfg(x86_desktop)]
   OWN_DRAWING: locate::own_drawing::OwnDrawing = "own_drawing::own_drawing", LATER,
      |ix| locate::own_drawing::own_drawing(ix, POST_FILL.get(ix)?.drawn, HEADER.get(ix)?.add_child);

   AVATAR_VIEWER: locate::media_viewer::AvatarViewer = "media_viewer::avatar_viewer", EARLY,
      |ix| locate::media_viewer::avatar_viewer(ix);
   #[cfg(x86_desktop)]
   FORGET_MEDIA: locate::image::ForgetMedia = "image::forget_media", EARLY,
      |ix| locate::image::forget_media(ix, &APP_BORROW.get(ix)?);
   GUILD_AFK: locate::call_idle::GuildAfk = "call_idle::guild_afk", EARLY,
      |ix| locate::call_idle::guild_afk(ix);
   CAMERA_PICTURE: usize = "camera::picture_decoder", EARLY,
      |ix| locate::camera::picture_decoder(ix);
   STREAM_QUALITY: locate::stream::StreamQuality = "stream::stream_quality", EARLY,
      |ix| locate::stream::stream_quality(ix);
   STREAM_SHAPE: locate::stream_picture::StreamShape = "stream_picture::shape", EARLY,
      |ix| locate::stream_picture::shape(ix);
   STREAM_UPSCALE: locate::stream_picture::StreamUpscale = "stream_picture::upscale", EARLY,
      |ix| locate::stream_picture::upscale(ix);
}
