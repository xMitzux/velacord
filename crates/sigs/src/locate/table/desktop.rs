use phoenix_hook::image::Format;

use super::{
   EMOJI_CHECK,
   FETCH_OF_MEDIA,
   GATE_OF_ACCESS,
   Locator,
   SPOTIFY_IDLE,
   SPOTIFY_PAUSE,
   STAFF_FLAG,
   SUBMENU,
   details,
   find,
   hex,
   shown,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
   },
   locate::{
      autocomplete,
      blob_mask,
      blur,
      build_age,
      calls,
      camera,
      chat,
      clickable,
      clipboard,
      commands,
      composer,
      counts,
      dismiss_stack,
      fade_times,
      favorite_media,
      find_font,
      forward,
      gateway,
      gif_menu,
      gif_picker,
      go_live,
      gpui,
      header,
      hookable,
      hosted,
      hover_delete,
      image,
      installed_build,
      link_to_person,
      media_viewer,
      mention_color,
      menu,
      message,
      modal,
      own_buttons,
      own_drawing,
      picker_frame,
      post_bar,
      profile_card,
      rail,
      rail_entries,
      rail_folders,
      rail_pill,
      reaction_pill,
      reactions,
      ready,
      resend,
      role_menu,
      roles_in_profile,
      rows,
      scroll,
      select,
      selectable,
      settings,
      side_panel,
      sounds,
      sticker,
      stream_codec,
      svg,
      text_end,
      video,
      voice_volume,
      wheel,
   },
};

fn only(fits: bool, otherwise: &str, run: impl FnOnce() -> Found<String>) -> Found<String> {
   if fits {
      run()
   } else {
      Ok(otherwise.to_owned())
   }
}

const fn is_x86(ix: &CodeMap<'_>) -> bool {
   matches!(ix.isa, Isa::X86_64 { .. })
}

fn is(ix: &CodeMap<'_>, format: Format) -> bool {
   ix.image.format == format
}

fn on_x86(ix: &CodeMap<'_>, run: impl FnOnce() -> Found<String>) -> Found<String> {
   only(is_x86(ix), "x86-64 only", run)
}

fn on_linux_x86(
   ix: &CodeMap<'_>,
   otherwise: &str,
   run: impl FnOnce() -> Found<String>,
) -> Found<String> {
   only(is_x86(ix) && is(ix, Format::Elf), otherwise, run)
}

fn not_yet_on_arm(ix: &CodeMap<'_>, run: impl FnOnce() -> Found<String>) -> Found<String> {
   only(is_x86(ix), "this isn't looked up on arm64 so far", run)
}

fn where_redrawn(
   ix: &CodeMap<'_>,
   on_mac: bool,
   run: impl FnOnce() -> Found<String>,
) -> Found<String> {
   let fits = is_x86(ix) || on_mac && is(ix, Format::MachO);
   only(fits, "Velacord doesn't run on this kind of desktop", run)
}

pub const LOCATORS: &[Locator] = &[
   GATE_OF_ACCESS,
   find("start: age of the build", |ix| shown(build_age::state(ix))),
   find("start: installed build", |ix| {
      shown(installed_build::only_newer(ix))
   }),
   FETCH_OF_MEDIA,
   SPOTIFY_PAUSE,
   SPOTIFY_IDLE,
   find("gpui: divs and texts", details::gpui_builders),
   find("gpui: text styles", details::text_styles),
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   find("message box: buttons", details::buttons_of_composer),
   find("message box: inserting", |ix| {
      shown(gpui::field_of_composer::locate(ix))
   }),
   find("message box: focus", |ix| {
      shown(gpui::field_of_composer::focus(ix))
   }),
   find("header: drawing", |ix| shown(header::header_of_message(ix))),
   find("header: color of the name", |ix| {
      shown(header::color_for_name(ix, &header::header_of_message(ix)?))
   }),
   find("header: text after the name", |ix| {
      where_redrawn(ix, true, || {
         shown(header::text_in_node(ix, &header::header_of_message(ix)?))
      })
   }),
   find("header: picture after the name", |ix| {
      where_redrawn(ix, false, || {
         shown(header::node_image(ix, &header::header_of_message(ix)?))
      })
   }),
   find("header: tooltip", |ix| {
      where_redrawn(ix, false, || {
         shown(header::node_tooltip(ix, &header::header_of_message(ix)?))
      })
   }),
   find("message box: gift button", |ix| {
      shown(composer::gift_button(ix))
   }),
   find("page: text fields", details::fields_with_text),
   find("page: closing with escape", |ix| {
      shown(dismiss_stack::dismiss_stack(ix))
   }),
   find("page: radios", |ix| {
      Ok(hosted::shown(hosted::radio::radio(ix)?.as_ref()))
   }),
   find("page: segments", |ix| {
      Ok(hosted::shown(hosted::segmented::segmented(ix)?.as_ref()))
   }),
   find("page: progress", |ix| {
      Ok(hosted::shown(hosted::progress::progress(ix)?.as_ref()))
   }),
   find("page: slider", |ix| {
      Ok(hosted::shown(hosted::slider::slider(ix)?.as_ref()))
   }),
   find("page: checkbox", |ix| {
      Ok(hosted::shown(hosted::checkbox::checkbox(ix)?.as_ref()))
   }),
   find("page: badge", |ix| {
      Ok(hosted::shown(hosted::badge::badge_with_text(ix)?.as_ref()))
   }),
   find("page: select", |ix| shown(select::select(ix))),
   find("icons: svg nodes", |ix| shown(svg::builders_of_svg(ix))),
   find("icons: files", |ix| hex(svg::loads_asset(ix))),
   find("emoji: place in the sheet", |ix| {
      hex(svg::emoji_sheet_url(ix))
   }),
   find("gifs: picker", |ix| shown(gif_picker::gif_picker(ix))),
   find("gifs: frame of the picker", |ix| {
      let found = picker_frame::picker_frame(ix)?;
      details::entries(ix, [found.render, found.trap])?;
      shown(Ok(found))
   }),
   find("gifs: sending", |ix| {
      hookable(ix, gif_picker::sends_gif(ix)?)
   }),
   find("calls: joining", details::join_calls),
   find("messages: staying after forwarding", |ix| {
      shown(forward::keep_place(ix))
   }),
   find("people: not loaded yet", |ix| {
      shown(link_to_person::opens_unknown_people(ix))
   }),
   find("reactions: quick one", |ix| {
      hex(reactions::takes_quick_reaction(ix))
   }),
   find("reactions: polls", details::reaction_checks),
   find("reactions: bursts", details::super_entry),
   find("calls: buttons", |ix| shown(calls::call_bar(ix))),
   find("stickers: sending", |ix| {
      hookable(ix, sticker::sends_sticker(ix)?)
   }),
   find("stickers: queue", |ix| {
      hookable(ix, sticker::sticker_queue(ix)?)
   }),
   find("stickers: what is locked", |ix| {
      shown(sticker::gates_that_lock(ix))
   }),
   find("stickers: closing the picker", |ix| {
      shown(sticker::picker_close(ix))
   }),
   find("stickers: locks", |ix| shown(sticker::lock_badges(ix))),
   find("stickers: ads", |ix| shown(sticker::picker_upsells(ix))),
   find("stickers: icons of servers", details::sticker_server_icons),
   find("streams: quality", details::stream_quality),
   find("streams: shape", details::stream_shape),
   find("streams: menus", |ix| {
      not_yet_on_arm(ix, || details::stream_menus(ix))
   }),
   find("servers: menu of a folder", |ix| {
      not_yet_on_arm(ix, || details::folder_menu(ix))
   }),
   find("calls: camera picture", |ix| {
      hookable(ix, camera::picture_decoder(ix)?)
   }),
   find("streams: upscaler", details::stream_upscaler),
   find("streams: start", |ix| shown(go_live::go_live(ix))),
   find("calls: codecs", |ix| shown(stream_codec::codec_writer(ix))),
   find("calls: sending the state again", |ix| {
      shown(resend::resend(ix))
   }),
   find("menu: messages", |ix| shown(menu::menu_for_message(ix))),
   find("menu: people and places", |ix| details::menus_on_target(ix)),
   SUBMENU,
   find("commands: of a pane", |ix| {
      shown(chat::commands_of_pane(ix))
   }),
   find("messages: delete on hover", |ix| {
      not_yet_on_arm(ix, || shown(hover_delete::hover_delete(ix)))
   }),
   find("messages: question before deleting", |ix| {
      not_yet_on_arm(ix, || shown(hover_delete::delete_ask(ix)))
   }),
   find("messages: reply", |ix| {
      not_yet_on_arm(ix, || hex(chat::reply_start(ix)))
   }),
   find("gpui: clicks", |ix| shown(clickable::clickable(ix))),
   find("commands: running one", |ix| shown(commands::commands(ix))),
   find("commands: discord's own", details::builtin_commands),
   find("commands: discord's own lists", details::builtin_lists),
   find("requests: client", |ix| hex(commands::make_client(ix))),
   STAFF_FLAG,
   EMOJI_CHECK,
   find("profile: roles", |ix| {
      shown(roles_in_profile::shows_all_roles(ix))
   }),
   find("video: fallbacks", |ix| {
      only(is(ix, Format::Elf), "this only exists on Linux", || {
         shown(video::other_ways_to_play(ix))
      })
   }),
   find("video: over http", |ix| {
      on_linux_x86(ix, "this only exists on Linux with x86-64", || {
         shown(video::checks_http_source(ix))
      })
   }),
   find("members: row", |ix| shown(rows::row_of_member(ix))),
   find("members: row from nodes", details::member_node_row),
   find("dms: row", |ix| shown(rows::row_of_direct(ix))),
   find("messages: row", |ix| shown(message::row_of_message(ix))),
   find("messages: to json", |ix| {
      only(is_x86(ix), "arm64 serializes through the writer", || {
         details::json_of_message(ix)
      })
   }),
   find("gpui: scrolling", |ix| {
      not_yet_on_arm(ix, || shown(scroll::handle_of_scroll(ix)))
   }),
   find("mouse: one wheel step", |ix| {
      only(is(ix, Format::Elf), wheel::ONLY_LINUX, || {
         only(is_x86(ix), wheel::ONLY_INTEL, || shown(wheel::wheel(ix)))
      })
   }),
   find("window: borders", details::window_decorations),
   find("messages: fading in", |ix| {
      not_yet_on_arm(ix, || shown(fade_times::fade_times(ix)))
   }),
   find("messages: bar above", |ix| {
      not_yet_on_arm(ix, || shown(post_bar::post_bar(ix)))
   }),
   find("messages: filling the bar above", |ix| {
      not_yet_on_arm(ix, || shown(post_bar::post_fill(ix)))
   }),
   find("gpui: free drawing", |ix| {
      not_yet_on_arm(ix, || {
         let drawn = post_bar::post_fill(ix)?.drawn;
         let child_node = header::header_of_message(ix)?.add_child;
         shown(own_drawing::own_drawing(ix, drawn, child_node))
      })
   }),
   find("gpui: blur", |ix| {
      not_yet_on_arm(ix, || shown(blur::blur(ix)))
   }),
   find("mouse: moved", |ix| {
      not_yet_on_arm(ix, || shown(scroll::move_of_mouse(ix)))
   }),
   find("gpui: text to select", |ix| {
      not_yet_on_arm(ix, || shown(selectable::selectable(ix)))
   }),
   find("gpui: copying a selection", |ix| {
      not_yet_on_arm(ix, || hex(selectable::copies_selection(ix)))
   }),
   find("keys: shortcuts", |ix| {
      let fits = is_x86(ix) || is(ix, Format::MachO);
      only(fits, "here the shortcuts are the old ones", || {
         details::shortcuts(ix)
      })
   }),
   find("window: still there", |ix| {
      only(is(ix, Format::Pe), "this only exists on Windows", || {
         details::window_validation(ix)
      })
   }),
   find("messages: text", |ix| {
      shown(message::body_of_message(
         ix,
         message::row_of_message(ix)?.draw,
      ))
   }),
   find("settings: label", details::label_in_settings),
   find("settings: what shows", details::sight_in_settings),
   find("settings: a section", details::section_in_settings),
   find("settings: rows at the side", details::rows_of_sidebar),
   find("settings: groups at the side", |ix| {
      let page = settings::section_in_settings(ix)?.page_at;
      let rows = settings::rows_in_sidebar(ix, page)?;
      shown(settings::group_in_settings_sidebar(ix, &rows))
   }),
   find("settings: title", details::title_in_settings),
   find("settings: page changed", |ix| {
      let page = settings::section_in_settings(ix)?.page_at;
      hookable(ix, settings::page_switched(ix, page)?)
   }),
   find("settings: picking a page", details::select_on_page),
   find("settings: layer", |ix| hex(settings::layer_of_settings(ix))),
   find("gpui: next frame", |ix| hex(modal::frame_of_animation(ix))),
   find("gpui: telling a view", |ix| {
      where_redrawn(ix, true, || shown(gpui::notice_to_view(ix)))
   }),
   find("gpui: borrowing the app", |ix| {
      where_redrawn(ix, true, || shown(gpui::borrow_of_app(ix)))
   }),
   find("gpui: loop on linux", |ix| {
      on_linux_x86(ix, "only on Linux with x86-64", || {
         shown(gpui::loop_on_linux(ix))
      })
   }),
   find("gpui: clipboard on linux", |ix| {
      on_linux_x86(ix, "only on Linux with x86-64", || {
         shown(clipboard::clipboard(ix))
      })
   }),
   find("colors: theme", details::mana_theme),
   find("gpui: drawing a scene", details::draws_scene),
   find("messages: gone before the answer", details::early_delete),
   find("messages: waiting to go", details::pending_delete),
   find("gpui: views", |ix| {
      not_yet_on_arm(ix, || details::views(ix))
   }),
   find("user panel: drawing", details::user_panel),
   find("people: account in front", details::session_in_front),
   find("user panel: slot", |ix| {
      where_redrawn(ix, false, || details::user_panel_slot(ix))
   }),
   find("sounds: volume", |ix| {
      Ok(format!("play {}", hookable(ix, sounds::play(ix)?)?))
   }),
   find("mentions: colors", details::mention_colors),
   find("mentions: in the message box", |ix| {
      shown(mention_color::mention_in_composer(ix))
   }),
   find("members: header", |ix| {
      let colors = mention_color::mention_in_composer(ix)?.colors;
      shown(mention_color::group_of_member(ix, colors))
   }),
   find("mentions: avatar", |ix| {
      shown(mention_color::mention_avatar(ix))
   }),
   find("calls: names", details::name_in_voice),
   find("pictures: viewer", |ix| {
      shown(media_viewer::image_viewer(ix))
   }),
   find("reactions: pill", |ix| {
      shown(reaction_pill::reaction_pill(ix))
   }),
   find("gpui: row of a list", |ix| shown(rows::line_in_list(ix))),
   find("menu: roles", |ix| shown(role_menu::role_menu(ix))),
   find("gateway: watchers", |ix| shown(gateway::dispatch_watch(ix))),
   find("gateway: end of the way out", |ix| shown(gateway::send(ix))),
   find("requests: sent for plugins", details::requests_by_plugins),
   find("people: buttons on your activity", |ix| {
      let fits = is_x86(ix) && is(ix, Format::Pe);
      only(fits, "this only exists on Windows with x86-64", || {
         shown(own_buttons::own_buttons(ix))
      })
   }),
   find("profile: small card", |ix| {
      shown(profile_card::profile_card(ix))
   }),
   find("calls: asking to join", |ix| {
      let fits = matches!(ix.isa, Isa::X86_64 { win64: true });
      only(fits, "this only exists on Windows", || {
         details::voice_join_request(ix)
      })
   }),
   find("calls: volume of someone", |ix| {
      shown(voice_volume::sites(ix))
   }),
   find("calls: left alone", details::call_idle),
   find("badges: waiting", details::open_tallies),
   find("badges: number on home", |ix| {
      let counts = counts::open_tallies(ix)?;
      hookable(ix, counts::count_at_home(ix, &counts)?.func)
   }),
   find("badges: home", |ix| {
      let counts = counts::open_tallies(ix)?;
      hookable(ix, counts::badge_at_home(ix, &counts)?.func)
   }),
   find("badges: friends", |ix| {
      details::entries(ix, counts::friend_tallies(ix)?)
   }),
   find("favorites: media", |ix| {
      on_x86(ix, || details::favorite_media(ix))
   }),
   find("favorites: poster", |ix| {
      on_x86(ix, || {
         shown(favorite_media::poster(
            ix,
            &favorite_media::favorite_media(ix)?,
         ))
      })
   }),
   find("menu: gifs", |ix| {
      on_x86(ix, || {
         details::with_entry(ix, gif_menu::gif_menu(ix)?, |found| found.build)
      })
   }),
   find("menu: emoji", |ix| on_x86(ix, || details::emoji_menu(ix))),
   find("menu: emoji in the picker", |ix| {
      on_x86(ix, || details::emoji_picker_menu(ix))
   }),
   find("emoji: shape", |ix| on_x86(ix, || details::emoji_shape(ix))),
   find("gifs: one item", |ix| {
      on_x86(ix, || {
         details::with_entry(ix, gif_menu::item_of_gif(ix)?, |found| found.copy)
      })
   }),
   find("message box: suggestions", |ix| {
      on_x86(ix, || {
         details::with_entry(ix, autocomplete::autocomplete(ix)?, |found| found.build)
      })
   }),
   find("pictures: avatars", details::picture_viewer),
   find("dms: rows of the list", details::dm_list_rows),
   find("servers: one entry", |ix| hookable(ix, rail::item(ix)?)),
   find("servers: all entries", |ix| {
      shown(rail_entries::entries(ix, rail::item(ix)?))
   }),
   find("servers: folders", |ix| {
      shown(rail_folders::folders(ix, rail::item(ix)?))
   }),
   find("servers: rows", |ix| {
      let item = rail::item(ix)?;
      let open = rail_folders::folders(ix, item)?.open;
      shown(rail_folders::rows(ix, item, open))
   }),
   find("servers: unread out of sight", |ix| {
      let open = rail_folders::folders(ix, rail::item(ix)?)?.open;
      hex(rail_folders::unread(ix, rail::list(ix)?.render, open))
   }),
   find("servers: names", |ix| shown(rail::tips(ix))),
   find("servers: dropping", |ix| hex(rail::drop_zone(ix))),
   find("servers: dropped on the list", |ix| {
      shown(rail::drops(ix, rail::list(ix)?.render))
   }),
   find("servers: shape of icons", |ix| {
      shown(blob_mask::blob_mask(ix))
   }),
   find("servers: unread mark", |ix| shown(rail_pill::pill(ix))),
   find("pictures: fit", details::picture_fit),
   find("gpui: drawn later", |ix| shown(modal::deferred(ix))),
   find("pictures: loaded", |ix| {
      shown(image::forget_media(ix, &gpui::borrow_of_app(ix)?))
   }),
   find("servers: grid of a folder", details::grid_of_folder),
   find("servers: heights", details::server_list_heights),
   find("servers: tooltip", details::server_tooltip),
   find("page: side panel", |ix| {
      shown(side_panel::side_panel(ix, gpui::gpui(ix)?.div.make))
   }),
   find("page: drawing", |ix| {
      hookable(ix, side_panel::page(ix, gpui::gpui(ix)?.div.make)?)
   }),
   find("gpui: end of a text", |ix| shown(text_end::text_end(ix))),
   find("window: layout", details::body_layout),
   find("channels: sidebar", details::channel_column),
   find("channels: row", details::channel_row),
   find("channels: line", details::channel_line),
   find("channels: buttons", |ix| {
      where_redrawn(ix, false, || details::channel_buttons(ix))
   }),
   find("channels: space before a row", |ix| {
      let fits = matches!(ix.isa, Isa::X86_64 { win64: true });
      only(fits, "Velacord doesn't run on this kind of desktop", || {
         details::start_of_channel_row(ix)
      })
   }),
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   find("channels: toolbar", details::toolbar_of_channel),
   find("ready: text", |ix| {
      hookable(ix, details::source_of_ready(ix)?.text)
   }),
   find("ready: source", details::ready),
   find("ready: second part", |ix| {
      let handler = details::event_handler(ix, "READY_SUPPLEMENTAL")?;
      hookable(ix, ready::parses_supplement(ix, handler)?)
   }),
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   find("gpui: fonts", |ix| hookable(ix, find_font(ix)?.start)),
];
