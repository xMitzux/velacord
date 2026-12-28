use phoenix_hook::image::Format;

use super::{
   ACCESS_GATE,
   EMOJI_CHECK,
   Locator,
   MEDIA_FETCH,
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
      Index,
      Isa,
   },
   locate::{
      autocomplete,
      blob_mask,
      blur,
      build_expiry,
      calls,
      camera,
      chat,
      clickable,
      clipboard,
      commands,
      composer,
      counts,
      dismiss_stack,
      favorite_media,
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
      media_viewer,
      mention_color,
      menu,
      message,
      message_fade,
      modal,
      own_buttons,
      own_drawing,
      post_bar,
      profile_card,
      profile_roles,
      rail,
      rail_entries,
      rail_folders,
      rail_pill,
      reaction_pill,
      reactions,
      ready,
      resend,
      resolve_font,
      role_menu,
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
      user_link,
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

const fn is_x86(ix: &Index<'_>) -> bool {
   matches!(ix.isa, Isa::X86_64 { .. })
}

fn is(ix: &Index<'_>, format: Format) -> bool {
   ix.image.format == format
}

fn on_x86(ix: &Index<'_>, run: impl FnOnce() -> Found<String>) -> Found<String> {
   only(is_x86(ix), "x86-64 only", run)
}

fn on_linux_x86(
   ix: &Index<'_>,
   otherwise: &str,
   run: impl FnOnce() -> Found<String>,
) -> Found<String> {
   only(is_x86(ix) && is(ix, Format::Elf), otherwise, run)
}

fn not_yet_on_arm(ix: &Index<'_>, run: impl FnOnce() -> Found<String>) -> Found<String> {
   only(is_x86(ix), "arm64 not supported yet", run)
}

fn where_redrawn(
   ix: &Index<'_>,
   on_mac: bool,
   run: impl FnOnce() -> Found<String>,
) -> Found<String> {
   let fits = is_x86(ix) || on_mac && is(ix, Format::MachO);
   only(fits, "unsupported desktop target", run)
}

pub const LOCATORS: &[Locator] = &[
   ACCESS_GATE,
   find("build expiry", |ix| shown(build_expiry::state(ix))),
   find("installed build", |ix| {
      shown(installed_build::only_newer(ix))
   }),
   MEDIA_FETCH,
   SPOTIFY_PAUSE,
   SPOTIFY_IDLE,
   find("gpui builders", details::gpui_builders),
   find("gpui text styles", details::text_styles),
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   find("composer buttons", details::composer_buttons),
   find("composer insertion", |ix| {
      shown(gpui::composer_input::locate(ix))
   }),
   find("rich text focus", |ix| {
      shown(gpui::composer_input::focus(ix))
   }),
   find("message header", |ix| shown(header::message_header(ix))),
   find("header name color", |ix| {
      shown(header::name_color(ix, &header::message_header(ix)?))
   }),
   find("header text", |ix| {
      where_redrawn(ix, true, || {
         shown(header::node_text(ix, &header::message_header(ix)?))
      })
   }),
   find("header image", |ix| {
      where_redrawn(ix, false, || {
         shown(header::node_image(ix, &header::message_header(ix)?))
      })
   }),
   find("header tooltip", |ix| {
      where_redrawn(ix, false, || {
         shown(header::node_tooltip(ix, &header::message_header(ix)?))
      })
   }),
   find("composer gift", |ix| shown(composer::composer_gift(ix))),
   find("native text fields", details::text_fields),
   find("dismiss stack", |ix| {
      shown(dismiss_stack::dismiss_stack(ix))
   }),
   find("radio group", |ix| {
      Ok(hosted::shown(hosted::radio::radio(ix)?.as_ref()))
   }),
   find("segmented control", |ix| {
      Ok(hosted::shown(hosted::segmented::segmented(ix)?.as_ref()))
   }),
   find("progress bar", |ix| {
      Ok(hosted::shown(hosted::progress::progress(ix)?.as_ref()))
   }),
   find("slider", |ix| {
      Ok(hosted::shown(hosted::slider::slider(ix)?.as_ref()))
   }),
   find("checkbox", |ix| {
      Ok(hosted::shown(hosted::checkbox::checkbox(ix)?.as_ref()))
   }),
   find("text badge", |ix| {
      Ok(hosted::shown(hosted::badge::text_badge(ix)?.as_ref()))
   }),
   find("mana select", |ix| shown(select::select(ix))),
   find("svg builders", |ix| shown(svg::svg_builders(ix))),
   find("asset loader", |ix| hex(svg::asset_load(ix))),
   find("emoji sheet lookup", |ix| hex(svg::emoji_sheet_url(ix))),
   find("gif picker", |ix| shown(gif_picker::gif_picker(ix))),
   find("gif send", |ix| hookable(ix, gif_picker::gif_send(ix)?)),
   find("voice join", details::voice_join),
   find("stay after forward", |ix| {
      shown(forward::stay_after_forward(ix))
   }),
   find("unloaded user check", |ix| {
      shown(user_link::open_unloaded_users(ix))
   }),
   find("quick reaction take", |ix| {
      hex(reactions::quick_reaction_take(ix))
   }),
   find("reaction polls", details::reaction_polls),
   find("burst entry", details::burst_entry),
   find("call buttons", |ix| shown(calls::call_buttons(ix))),
   find("sticker send", |ix| {
      hookable(ix, sticker::sticker_send(ix)?)
   }),
   find("sticker queue", |ix| {
      hookable(ix, sticker::sticker_queue(ix)?)
   }),
   find("sticker gates", |ix| shown(sticker::locked_gates(ix))),
   find("sticker picker close", |ix| {
      shown(sticker::picker_close(ix))
   }),
   find("sticker lock badges", |ix| shown(sticker::lock_badges(ix))),
   find("sticker picker upsells", |ix| {
      shown(sticker::picker_upsells(ix))
   }),
   find("sticker server icons", details::sticker_server_icons),
   find("stream quality", details::stream_quality),
   find("stream shape", details::stream_shape),
   find("stream menus", |ix| {
      not_yet_on_arm(ix, || details::stream_menus(ix))
   }),
   find("folder menu", |ix| {
      not_yet_on_arm(ix, || details::folder_menu(ix))
   }),
   find("camera picture", |ix| {
      hookable(ix, camera::picture_decoder(ix)?)
   }),
   find("stream upscaler", details::stream_upscaler),
   find("go live", |ix| shown(go_live::go_live(ix))),
   find("voice codecs", |ix| shown(stream_codec::codec_writer(ix))),
   find("state resend", |ix| shown(resend::resend(ix))),
   find("message context menu", |ix| {
      shown(menu::message_context_menu(ix))
   }),
   find("target context menus", |ix| {
      not_yet_on_arm(ix, || details::target_menus(ix))
   }),
   SUBMENU,
   find("pane commands", |ix| shown(chat::pane_commands(ix))),
   find("hover delete", |ix| {
      not_yet_on_arm(ix, || shown(hover_delete::hover_delete(ix)))
   }),
   find("delete ask", |ix| {
      not_yet_on_arm(ix, || shown(hover_delete::delete_ask(ix)))
   }),
   find("reply start", |ix| {
      not_yet_on_arm(ix, || hex(chat::reply_start(ix)))
   }),
   find("clickable", |ix| shown(clickable::clickable(ix))),
   find("commands", |ix| shown(commands::commands(ix))),
   find("built-in commands", details::builtin_commands),
   find("built-in command lists", details::builtin_lists),
   find("client new", |ix| hex(commands::client_new(ix))),
   STAFF_FLAG,
   EMOJI_CHECK,
   find("profile roles", |ix| shown(profile_roles::expand_roles(ix))),
   find("video fallbacks", |ix| {
      only(is(ix, Format::Elf), "not a Linux build", || {
         shown(video::video_fallbacks(ix))
      })
   }),
   find("video HTTP source check", |ix| {
      on_linux_x86(ix, "not a Linux x86-64 build", || {
         shown(video::http_source_check(ix))
      })
   }),
   find("member row", |ix| shown(rows::member_row(ix))),
   find("member node row", details::member_node_row),
   find("dm row", |ix| shown(rows::dm_row(ix))),
   find("message row", |ix| shown(message::message_row(ix))),
   find("message to_value", |ix| {
      only(is_x86(ix), "arm64 serializes through the writer", || {
         details::message_json(ix)
      })
   }),
   find("scroll handle", |ix| {
      not_yet_on_arm(ix, || shown(scroll::scroll_handle(ix)))
   }),
   find("wheel line height", |ix| {
      only(is(ix, Format::Elf), wheel::LINUX_ONLY, || {
         only(is_x86(ix), wheel::X86_ONLY, || shown(wheel::wheel(ix)))
      })
   }),
   find("window decorations", details::window_decorations),
   find("message fade", |ix| {
      not_yet_on_arm(ix, || shown(message_fade::message_fade(ix)))
   }),
   find("post bar", |ix| {
      not_yet_on_arm(ix, || shown(post_bar::post_bar(ix)))
   }),
   find("post bar fill", |ix| {
      not_yet_on_arm(ix, || shown(post_bar::post_fill(ix)))
   }),
   find("own drawing", |ix| {
      not_yet_on_arm(ix, || {
         let drawn = post_bar::post_fill(ix)?.drawn;
         let child_node = header::message_header(ix)?.add_child;
         shown(own_drawing::own_drawing(ix, drawn, child_node))
      })
   }),
   find("render blur", |ix| {
      not_yet_on_arm(ix, || shown(blur::blur(ix)))
   }),
   find("mouse move", |ix| {
      not_yet_on_arm(ix, || shown(scroll::mouse_move(ix)))
   }),
   find("selectable text", |ix| {
      not_yet_on_arm(ix, || shown(selectable::selectable(ix)))
   }),
   find("selection copy", |ix| {
      not_yet_on_arm(ix, || hex(selectable::copy_selection(ix)))
   }),
   find("GPUI shortcuts", |ix| {
      let fits = is_x86(ix) || is(ix, Format::MachO);
      only(fits, "legacy shortcuts on this platform", || {
         details::shortcuts(ix)
      })
   }),
   find("window validation", |ix| {
      only(is(ix, Format::Pe), "not a Windows build", || {
         details::window_validation(ix)
      })
   }),
   find("message body", |ix| {
      shown(message::message_body(ix, message::message_row(ix)?.draw))
   }),
   find("settings label", details::settings_label),
   find("settings visibility", details::settings_visibility),
   find("settings section", details::settings_section),
   find("settings sidebar rows", details::sidebar_rows),
   find("settings sidebar group", |ix| {
      let page = settings::settings_section(ix)?.page_at;
      let rows = settings::settings_sidebar_rows(ix, page)?;
      shown(settings::settings_sidebar_group(ix, &rows))
   }),
   find("settings title", details::settings_title),
   find("settings page changed", |ix| {
      let page = settings::settings_section(ix)?.page_at;
      hookable(ix, settings::settings_page_changed(ix, page)?)
   }),
   find("settings page select", details::settings_page_select),
   find("settings layer", |ix| hex(settings::settings_layer(ix))),
   find("animation frame", |ix| hex(modal::animation_frame(ix))),
   find("GPUI view notify", |ix| {
      where_redrawn(ix, true, || shown(gpui::view_notify(ix)))
   }),
   find("GPUI app borrow", |ix| {
      where_redrawn(ix, true, || shown(gpui::app_borrow(ix)))
   }),
   find("GPUI linux loop", |ix| {
      on_linux_x86(ix, "Linux x86-64 only", || {
         shown(gpui::linux_event_loop(ix))
      })
   }),
   find("GPUI linux clipboard", |ix| {
      on_linux_x86(ix, "Linux x86-64 only", || shown(clipboard::clipboard(ix)))
   }),
   find("mana theme", details::mana_theme),
   find("scene draw", details::scene_draw),
   find("window frames", |ix| {
      let fits = is_x86(ix) && !is(ix, Format::MachO);
      only(fits, "Windows and Linux x86-64 only", || {
         details::window_frames(ix)
      })
   }),
   find("optimistic delete", details::optimistic_delete),
   find("pending delete", details::pending_delete),
   find("views", |ix| not_yet_on_arm(ix, || details::views(ix))),
   find("user panel", details::user_panel),
   find("front session", details::front_session),
   find("user panel slot", |ix| {
      where_redrawn(ix, false, || details::user_panel_slot(ix))
   }),
   find("sound volume", |ix| {
      Ok(format!("play {}", hookable(ix, sounds::play(ix)?)?))
   }),
   find("mention colors", details::mention_colors),
   find("composer mention", |ix| {
      shown(mention_color::composer_mention(ix))
   }),
   find("member header", |ix| {
      let colors = mention_color::composer_mention(ix)?.colors;
      shown(mention_color::member_group(ix, colors))
   }),
   find("mention avatar", |ix| {
      shown(mention_color::mention_avatar(ix))
   }),
   find("voice name", details::voice_name),
   find("image viewer", |ix| shown(media_viewer::image_viewer(ix))),
   find("reaction pill", |ix| {
      shown(reaction_pill::reaction_pill(ix))
   }),
   find("list row", |ix| shown(rows::list_row(ix))),
   find("role menu", |ix| shown(role_menu::role_menu(ix))),
   find("dispatch observers", |ix| {
      shown(gateway::dispatch_observers(ix))
   }),
   find("gateway sink", |ix| shown(gateway::send(ix))),
   find("plugin requests", details::plugin_requests),
   find("own activity buttons", |ix| {
      let fits = is_x86(ix) && is(ix, Format::Pe);
      only(fits, "Windows x86-64 only", || {
         shown(own_buttons::own_buttons(ix))
      })
   }),
   find("profile card", |ix| shown(profile_card::profile_card(ix))),
   find("voice join request", |ix| {
      let fits = matches!(ix.isa, Isa::X86_64 { win64: true });
      only(fits, "Windows only", || details::voice_join_request(ix))
   }),
   find("user volume", |ix| shown(voice_volume::sites(ix))),
   find("call idle", details::call_idle),
   find("pending counts", details::pending_counts),
   find("home count", |ix| {
      let counts = counts::pending_counts(ix)?;
      hookable(ix, counts::home_count(ix, &counts)?.func)
   }),
   find("home badge", |ix| {
      let counts = counts::pending_counts(ix)?;
      hookable(ix, counts::home_badge(ix, &counts)?.func)
   }),
   find("relationship counts", |ix| {
      details::entries(ix, counts::relationship_counts(ix)?)
   }),
   find("favorite media", |ix| {
      on_x86(ix, || details::favorite_media(ix))
   }),
   find("favorite poster", |ix| {
      on_x86(ix, || {
         shown(favorite_media::poster(
            ix,
            &favorite_media::favorite_media(ix)?,
         ))
      })
   }),
   find("gif menu", |ix| {
      on_x86(ix, || {
         details::with_entry(ix, gif_menu::gif_menu(ix)?, |found| found.build)
      })
   }),
   find("emoji menu", |ix| on_x86(ix, || details::emoji_menu(ix))),
   find("emoji picker menu", |ix| {
      on_x86(ix, || details::emoji_picker_menu(ix))
   }),
   find("emoji shape", |ix| on_x86(ix, || details::emoji_shape(ix))),
   find("gif item", |ix| {
      on_x86(ix, || {
         details::with_entry(ix, gif_menu::gif_item(ix)?, |found| found.copy)
      })
   }),
   find("autocomplete", |ix| {
      on_x86(ix, || {
         details::with_entry(ix, autocomplete::autocomplete(ix)?, |found| found.build)
      })
   }),
   find("avatar viewer", details::avatar_viewer),
   find("dm list rows", details::dm_list_rows),
   find("server list entry", |ix| hookable(ix, rail::item(ix)?)),
   find("server list entries", |ix| {
      shown(rail_entries::entries(ix, rail::item(ix)?))
   }),
   find("server folders", |ix| {
      shown(rail_folders::folders(ix, rail::item(ix)?))
   }),
   find("server list rows", |ix| {
      let item = rail::item(ix)?;
      let open = rail_folders::folders(ix, item)?.open;
      shown(rail_folders::rows(ix, item, open))
   }),
   find("server list names", |ix| shown(rail::tips(ix))),
   find("server list drop zones", |ix| hex(rail::drop_zone(ix))),
   find("server icon shape", |ix| shown(blob_mask::blob_mask(ix))),
   find("server list unread mark", |ix| shown(rail_pill::pill(ix))),
   find("picture fit", details::picture_fit),
   find("deferred element", |ix| shown(modal::deferred(ix))),
   find("loaded pictures", |ix| {
      shown(image::forget_media(ix, &gpui::app_borrow(ix)?))
   }),
   find("server folder grid", details::folder_grid),
   find("server list heights", details::server_list_heights),
   find("server tooltip", details::server_tooltip),
   find("side panel", |ix| {
      shown(side_panel::side_panel(ix, gpui::gpui(ix)?.div.make))
   }),
   find("page", |ix| {
      hookable(ix, side_panel::page(ix, gpui::gpui(ix)?.div.make)?)
   }),
   find("text end", |ix| shown(text_end::text_end(ix))),
   find("body layout", details::body_layout),
   find("channel sidebar", details::channel_sidebar),
   find("channel row", details::channel_row),
   find("channel line", details::channel_line),
   find("channel buttons", |ix| {
      where_redrawn(ix, false, || details::channel_buttons(ix))
   }),
   find("channel row start slot", |ix| {
      let fits = matches!(ix.isa, Isa::X86_64 { win64: true });
      only(fits, "unsupported desktop target", || {
         details::channel_row_start(ix)
      })
   }),
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   find("channel toolbar", details::channel_toolbar),
   find("ready text", |ix| {
      hookable(ix, details::ready_source(ix)?.text)
   }),
   find("ready source", details::ready),
   find("ready supplemental", |ix| {
      let handler = details::gateway_handler(ix, "READY_SUPPLEMENTAL")?;
      hookable(ix, ready::supplemental_parse(ix, handler)?)
   }),
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   find("resolve font", |ix| hookable(ix, resolve_font(ix)?.start)),
];
