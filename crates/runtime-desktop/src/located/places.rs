use phoenix_sigs::locate;

use super::{
   Place,
   Search,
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
   TARGET_MENUS: locate::menu::TargetMenus = "menu::menus_on_target", EARLY,
      |ix| locate::menu::menus_on_target(ix, MESSAGE_CONTEXT_MENU.get(ix)?.item.bytes);
   #[cfg(target_arch = "x86_64")]
   PLUGIN_REQUESTS: locate::http::RequestsByPlugins = "http::requests_by_plugins", EARLY,
      |ix| {
         let transport = super::get("http::transport_for_http", || locate::http::transport_for_http(ix))?;
         locate::http::requests_by_plugins(ix, &transport)
      };
   VOICE_NAME: locate::name_in_voice::NameInVoice = "name_in_voice::styled", EARLY,
      |ix| locate::name_in_voice::name_in_voice(ix);
   #[cfg(x86_desktop)]
   DM_LIST: locate::dm_list::DmList = "dm_list::dm_list", EARLY,
      |ix| locate::dm_list::dm_list(ix);
   PICKER_MENU: locate::emoji_menu::PickerMenu = "emoji_menu::picker_menu", ON_X86,
      |ix| {
         let rows = TARGET_MENUS.get(ix)?.guild?.plain;
         let rows = rows.ok_or("no rows in the server menu")?;
         locate::emoji_menu::picker_menu(ix, rows.make, rows.bytes)
      };
   MESSAGE_CONTEXT_MENU: locate::menu::MenuOnMessage = "menu::menu_for_message", EARLY,
      |ix| locate::menu::menu_for_message(ix);
   LOCK_BADGES: Vec<locate::PatchOfCode> = "sticker::lock_badges2", EARLY,
      |ix| locate::sticker::lock_badges(ix);
   CLICKABLE: locate::clickable::Clickable = "clickable::clickable", EARLY,
      |ix| locate::clickable::clickable(ix);
   SCROLL_HANDLE: locate::scroll::HandleOfScroll = "scroll::handle_of_scroll", EARLY,
      |ix| locate::scroll::handle_of_scroll(ix);
   MOUSE_MOVE: locate::scroll::MoveOfMouse = "scroll::move_of_mouse", EARLY,
      |ix| locate::scroll::move_of_mouse(ix);
   SETTINGS_VISIBILITY: Vec<locate::settings::GuardOfSight> = "locate::sight_in_settings", EARLY,
      |ix| locate::settings::sight_in_settings(ix);
   RAIL_PILL: locate::rail_pill::RailPill = "rail_pill::pill", EARLY,
      |ix| locate::rail_pill::pill(ix);
   #[cfg(all(windows, x86_desktop))]
   RAIL_FOLDERS: locate::rail_folders::RailFolders = "rail_folders::folders", EARLY,
      |ix| locate::rail_folders::folders(ix, ITEM_IN_RAIL.get(ix)?);
   #[cfg(all(windows, x86_desktop))]
   RAIL_ROWS: locate::rail_folders::RailRows = "rail_folders::rows", EARLY,
      |ix| locate::rail_folders::rows(ix, ITEM_IN_RAIL.get(ix)?, RAIL_FOLDERS.get(ix)?.open);
   #[cfg(all(windows, x86_desktop))]
   RAIL_UNREAD: usize = "rail_folders::unread", LATER,
      |ix| {
         locate::rail_folders::unread(ix, RAIL_LIST.get(ix)?.render, RAIL_FOLDERS.get(ix)?.open)
      };

   GATE_OF_ACCESS: usize = "locate::gate_of_access", EARLY,
      |ix| Ok(locate::gate_of_access(ix)?.start);
   BUILD_EXPIRY: locate::build_age::ExpiryState = "build_age::state", EARLY,
      |ix| locate::build_age::state(ix);

   GPUI: locate::gpui::Gpui = "locate::gpui::gpui", LATER,
      |ix| locate::gpui::gpui(ix);
   GPUI_LAYOUTS: locate::gpui_layout::GpuiLayout = "gpui_layout::all_shapes", LATER,
      |ix| locate::gpui_layout::all_shapes(ix, &GPUI.get(ix)?);
   #[cfg(any(x86_desktop, arm64_desktop))]
   COMPOSER_INPUT: locate::gpui::field_of_composer::FieldOfComposer = "gpui::field_of_composer", EARLY,
      |ix| locate::gpui::field_of_composer::locate(ix);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   RICH_TEXT_FOCUS: locate::gpui::field_of_composer::FocusOfRichText = "gpui::field_of_composer::focus", LATER,
      |ix| locate::gpui::field_of_composer::focus(ix);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   VIEW_NOTIFY: locate::gpui::NoticeToView = "gpui::notice_to_view", EARLY,
      |ix| locate::gpui::notice_to_view(ix);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   APP_BORROW: locate::gpui::BorrowOfApp = "gpui::borrow_of_app", EARLY,
      |ix| locate::gpui::borrow_of_app(ix);
   #[cfg(all(target_os = "linux", x86_desktop))]
   LINUX_EVENT_LOOP: locate::gpui::LoopOnLinux = "gpui::loop_on_linux", EARLY,
      |ix| locate::gpui::loop_on_linux(ix);
   #[cfg(all(target_os = "linux", x86_desktop))]
   LINUX_CLIPBOARD: locate::clipboard::Clipboard = "clipboard::clipboard", EARLY,
      |ix| locate::clipboard::clipboard(ix);
   #[cfg(target_os = "linux")]
   PRIMARY_DISPLAY: locate::MainScreen = "locate::linux_primary_display", EARLY,
      |ix| locate::main_screen(ix);
   #[cfg(target_os = "linux")]
   WAYLAND_FRAME: locate::FrameLoop = "locate::frame_on_wayland", EARLY,
      |ix| locate::frame_on_wayland(ix);

   MODAL: locate::modal::Modal = "modal::modal", EARLY,
      |ix| {
         let div = GPUI_LAYOUTS.get(ix)?.div;
         locate::modal::modal(ix, GPUI.get(ix)?.div.finish, &div)
      };
   MOUSE_BLOCKING: usize = "modal::mouse_blocking", EARLY,
      |ix| locate::modal::mouse_blocking(ix, &GPUI_LAYOUTS.get(ix)?.div);
   HITBOX_BEHAVIOR: locate::modal::HitboxBehavior = "modal::hitbox_behavior", EARLY,
      |ix| {
         let div = GPUI_LAYOUTS.get(ix)?.div;
         locate::modal::hitbox_behavior(ix, &div, MODAL.get(ix)?.dismiss.listeners.at)
      };
   DEFERRED: locate::modal::Deferred = "modal::deferred", EARLY,
      |ix| locate::modal::deferred(ix);
   ANIMATION_FRAME: usize = "modal::frame_of_animation", EARLY,
      |ix| locate::modal::frame_of_animation(ix);
   DISMISS_STACK: locate::dismiss_stack::DismissOrder = "dismiss_stack::dismiss_stack", EARLY,
      |ix| locate::dismiss_stack::dismiss_stack(ix);
   TEXT_FIELDS: locate::fields::FieldsWithText = "fields::fields_with_text", EARLY,
      |ix| locate::fields::fields_with_text(ix);
   SELECTABLE: locate::selectable::Selectable = "selectable::selectable", EARLY,
      |ix| locate::selectable::selectable(ix);
   SELECTION_COPY: usize = "selectable::copies_selection", EARLY,
      |ix| locate::selectable::copies_selection(ix);
   TEXT_END: locate::text_end::TextEnd = "text_end::text_end", EARLY,
      |ix| locate::text_end::text_end(ix);
   SCALE_FADE: locate::scale_fade::ScaleFade = "scale_fade::scale_fade", LATER,
      |ix| locate::scale_fade::scale_fade(ix);
   #[cfg(x86_desktop)]
   BLUR: locate::blur::Blur = "blur::blur", EARLY,
      |ix| locate::blur::blur(ix);
   MANA_THEME: locate::mana_theme::ManaTheme = "mana_theme::mana_theme", EARLY,
      |ix| locate::mana_theme::mana_theme(ix);
   SCENE_DRAW: locate::mana_theme::ScenePaint = "mana_theme::draws_scene", EARLY,
      |ix| locate::mana_theme::draws_scene(ix);
   VIEWS: locate::views::ViewList = "views::views", EARLY,
      |ix| locate::views::views(ix);

   SUBMENU: locate::menu::SubmenuShape = "menu::submenu", EARLY,
      |ix| locate::menu::submenu(ix);
   STREAM_MENUS: locate::stream_menu::StreamMenus = "stream_menu::stream_menus", EARLY,
      |ix| {
         let menu = MESSAGE_CONTEXT_MENU.get(ix)?;
         locate::stream_menu::stream_menus(ix, menu.item.bytes, menu.calls.make)
      };
   FOLDER_MENU: locate::folder_menu::FolderMenu = "folder_menu::folder_menu", EARLY,
      |ix| {
         let server = TARGET_MENUS.get(ix)?.guild?;
         let rows = server.plain.ok_or("no rows in the server menu")?;
         locate::folder_menu::folder_menu(ix, server.build, rows)
      };
   GIF_MENU: locate::gif_menu::GifMenu = "gif_menu::gif_menu", ON_X86,
      |ix| locate::gif_menu::gif_menu(ix);
   GIF_ITEM: locate::gif_menu::ItemOfGif = "gif_menu::item_of_gif", ON_X86,
      |ix| locate::gif_menu::item_of_gif(ix);
   EMOJI_MENU: locate::emoji_menu::EmojiMenu = "emoji_menu::emoji_menu", ON_X86,
      |ix| locate::emoji_menu::emoji_menu(ix, &GIF_MENU.get(ix)?);
   EMOJI_SHAPE: locate::emoji_menu::EmojiShape = "emoji_menu::emoji_shape", ON_X86,
      |ix| locate::emoji_menu::emoji_shape(ix);

   COMMANDS: locate::commands::Commands = "commands::commands", EARLY,
      |ix| locate::commands::commands(ix);
   SUBMIT: locate::commands::Callee = "commands::submit", EARLY,
      |ix| locate::commands::submit(ix);
   BUILTIN_TABLE: locate::commands::CommandTable = "commands::builtin_table", EARLY,
      |ix| locate::commands::command_table(ix);
   BUILTIN_CODE: locate::commands::CommandCode = "commands::builtin_code", EARLY,
      |ix| locate::commands::command_code(ix, &BUILTIN_TABLE.get(ix)?);
   BUILTIN_RUN: locate::commands::CommandRunner = "commands::builtin_run", EARLY,
      |ix| locate::commands::command_runner(ix, &BUILTIN_CODE.get(ix)?);
   BUILTIN_LOOKUP: locate::commands::CommandLookup = "commands::builtin_lookup", EARLY,
      |ix| {
         let (table, run) = (BUILTIN_TABLE.get(ix)?, BUILTIN_RUN.get(ix)?);
         locate::commands::command_lookup(ix, &table, &run, SUBMIT.get(ix)?)
      };
   BUILTIN_ANALYTICS: locate::commands::Callee = "commands::builtin_analytics", EARLY,
      |ix| locate::commands::command_analytics(ix, &BUILTIN_LOOKUP.get(ix)?);
   BUILTIN_CHOICES: locate::commands::CommandChoices = "commands::builtin_choices", EARLY,
      |ix| locate::commands::command_choices(ix, &BUILTIN_CODE.get(ix)?);
   BUILTIN_OPTIONS: locate::commands::OptionShape = "commands::builtin_option_layout", EARLY,
      |ix| locate::commands::command_option_layout(ix, &BUILTIN_CHOICES.get(ix)?);
   BUILTIN_SECTIONS: locate::commands::CommandSections = "commands::builtin_sections", EARLY,
      |ix| locate::commands::command_sections(ix, &BUILTIN_TABLE.get(ix)?, &BUILTIN_CODE.get(ix)?);
   AUTOCOMPLETE: locate::autocomplete::Autocomplete = "autocomplete::autocomplete", ON_X86,
      |ix| locate::autocomplete::autocomplete(ix);

   SERVER_TOOLTIP: locate::server_tooltip::Tooltip = "server_tooltip::tooltip", EARLY,
      |ix| locate::server_tooltip::tooltip(ix);
   RAIL_LIST: locate::rail::List = "rail::list", LATER,
      |ix| locate::rail::list(ix);
   ITEM_IN_RAIL: usize = "rail::item", EARLY,
      |ix| locate::rail::item(ix);
   RAIL_ENTRIES: locate::rail_entries::RailEntries = "rail_entries::entries", LATER,
      |ix| locate::rail_entries::entries(ix, ITEM_IN_RAIL.get(ix)?);
   #[cfg(all(windows, x86_desktop))]
   RAIL_TIPS: locate::rail::RailTips = "rail::tips", LATER,
      |ix| locate::rail::tips(ix);
   RAIL_ZONE: usize = "rail::drop_zone", LATER,
      |ix| locate::rail::drop_zone(ix);
   #[cfg(all(windows, x86_desktop))]
   RAIL_DROPS: locate::scroll::Listeners = "rail::drops", LATER,
      |ix| locate::rail::drops(ix, RAIL_LIST.get(ix)?.render);
   BLOB_MASK: locate::blob_mask::BlobMask = "blob_mask::blob_mask", LATER,
      |ix| locate::blob_mask::blob_mask(ix);
   FOLDER_GRID: locate::folder_icon::GridOfFolder = "folder_icon::grid_of_folder", EARLY,
      |ix| locate::folder_icon::grid_of_folder(ix);
   DM_ROW: locate::rows::RowOfDirect = "rows::row_of_direct", EARLY,
      |ix| locate::rows::row_of_direct(ix);
   PENDING_COUNTS: locate::counts::OpenTallies = "counts::open_tallies", EARLY,
      |ix| locate::counts::open_tallies(ix);
   CHANNEL_SIDEBAR: locate::channel::ChannelColumn = "channel::channel_sidebar", EARLY,
      |ix| locate::channel::channel_column(ix);
   BODY_LAYOUT: locate::body_layout::BodyLayout = "body_layout::body_layout", EARLY,
      |ix| {
         let style = GPUI_LAYOUTS.get(ix)?.style;
         locate::body_layout::body_layout(ix, &CHANNEL_SIDEBAR.get(ix)?, &style)
      };
   SIDE_PANEL: locate::side_panel::SidePanel = "side_panel::side_panel", EARLY,
      |ix| locate::side_panel::side_panel(ix, GPUI.get(ix)?.div.make);
   PAGE: usize = "side_panel::page", EARLY,
      |ix| locate::side_panel::page(ix, GPUI.get(ix)?.div.make);

   PANE_COMMANDS: locate::chat::PaneActions = "chat::commands_of_pane", EARLY,
      |ix| locate::chat::commands_of_pane(ix);
   MESSAGE_ROW: locate::message::RowOfMessage = "message::row_of_message", ON_X86,
      |ix| locate::message::row_of_message(ix);
   HEADER: locate::header::HeaderOfMessage = "header::header_of_message", LATER,
      |ix| locate::header::header_of_message(ix);
   HEADER_TEXT: locate::header::TextInNode = "header::text_in_node",
      cfg!(any(x86_desktop, target_os = "macos")),
      |ix| locate::header::text_in_node(ix, &HEADER.get(ix)?);
   #[cfg(x86_desktop)]
   HEADER_IMAGE: locate::header::NodeLeaf = "header::node_image", EARLY,
      |ix| locate::header::node_image(ix, &HEADER.get(ix)?);
   #[cfg(x86_desktop)]
   HEADER_TOOLTIP: locate::header::NodeTooltip = "header::node_tooltip", EARLY,
      |ix| locate::header::node_tooltip(ix, &HEADER.get(ix)?);
   #[cfg(x86_desktop)]
   STYLE_FOR_NAME: locate::header::StyleForName = "header::style_for_name", EARLY,
      |ix| locate::header::style_for_name(ix, &HEADER.get(ix)?);
   #[cfg(x86_desktop)]
   POST_FILL: locate::post_bar::PostFill = "post_bar::fill", LATER,
      |ix| locate::post_bar::post_fill(ix);
   #[cfg(x86_desktop)]
   OWN_DRAWING: locate::own_drawing::OwnDrawing = "own_drawing::own_drawing", LATER,
      |ix| locate::own_drawing::own_drawing(ix, POST_FILL.get(ix)?.drawn, HEADER.get(ix)?.add_child);

   AVATAR_VIEWER: locate::media_viewer::PictureViewer = "media_viewer::avatar_viewer", EARLY,
      |ix| locate::media_viewer::picture_viewer(ix);
   #[cfg(x86_desktop)]
   FORGET_MEDIA: locate::image::ForgetMedia = "image::forget_media", EARLY,
      |ix| locate::image::forget_media(ix, &APP_BORROW.get(ix)?);
   GUILD_AFK: locate::call_idle::ServerAfk = "call_idle::server_call_idle", EARLY,
      |ix| locate::call_idle::server_call_idle(ix);
   CAMERA_PICTURE: usize = "camera::picture_decoder", EARLY,
      |ix| locate::camera::picture_decoder(ix);
   STREAM_QUALITY: locate::stream::QualityGates = "stream::stream_quality", EARLY,
      |ix| locate::stream::stream_quality(ix);
   STREAM_SHAPE: locate::stream_picture::StreamShape = "stream_picture::shape", EARLY,
      |ix| locate::stream_picture::shape(ix);
   STREAM_UPSCALE: locate::stream_picture::StreamUpscale = "stream_picture::upscale", EARLY,
      |ix| locate::stream_picture::upscale(ix);
}
