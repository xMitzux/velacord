use std::fmt::Debug;

use phoenix_hook::image::Format;

use super::{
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
      body_layout,
      call_idle as idle,
      channel,
      channel_line as line,
      commands,
      composer,
      counts,
      dm_list,
      emoji_menu as emoji,
      favorite_media as media,
      fields,
      folder_icon,
      folder_menu as folder,
      frames,
      front_account,
      gif_menu,
      gpui,
      gpui_layout::{
         self,
         GpuiLayout,
      },
      hookable,
      http,
      image,
      mana_theme as theme,
      media_viewer,
      mention_color,
      menu,
      message,
      modal,
      pending,
      rail,
      reactions,
      ready::{
         self as ready_event,
         ReadySource,
      },
      rows,
      scale_fade,
      server_tooltip as tooltip,
      settings,
      sticker,
      stream,
      stream_menu,
      stream_picture,
      titlebar,
      user_panel as panel,
      views as named_views,
      voice_join as join,
      voice_name as voice,
      voice_request,
      voice_slot,
   },
};

pub(super) fn entries(ix: &Index<'_>, funcs: impl IntoIterator<Item = usize>) -> Found<String> {
   let entries = funcs.into_iter().map(|func| hookable(ix, func));
   Ok(entries.collect::<Found<Vec<_>>>()?.join(", "))
}

pub(super) fn with_entry<T: Debug>(
   ix: &Index<'_>,
   found: T,
   entry: impl Fn(&T) -> usize,
) -> Found<String> {
   hookable(ix, entry(&found))?;
   shown(Ok(found))
}

fn layouts(ix: &Index<'_>) -> Found<GpuiLayout> {
   gpui_layout::gpui_layouts(ix, &gpui::gpui(ix)?)
}

pub(super) fn gateway_handler(ix: &Index<'_>, event: &str) -> Found<usize> {
   let events = ix.registry()?;
   let id = events
      .id(event)
      .ok_or_else(|| format!("the registry has no {event}"))?;
   Ok(events.entry(id).handler)
}

pub(super) fn ready_source(ix: &Index<'_>) -> Found<ReadySource> {
   ready_event::source(ix, gateway_handler(ix, "READY")?)
}

pub(super) fn ready(ix: &Index<'_>) -> Found<String> {
   let source = ready_source(ix)?;
   let [handler, text] = [source.handler, source.text].map(|func| hookable(ix, func));
   Ok(format!("{} (text {})", handler?, text?))
}

pub(super) fn gpui_builders(ix: &Index<'_>) -> Found<String> {
   let found = gpui::gpui(ix)?;
   if found.div.push.is_some() && found.text.finish.is_some() {
      return shown(Ok(found));
   }
   Err(format!("a builder is missing from {found:x?}"))
}

pub(super) fn text_styles(ix: &Index<'_>) -> Found<String> {
   let style = layouts(ix)?.style;
   let (Some(weight), Some(slant)) = (style.text.weight, style.text.slant) else {
      return Err(format!("no weight or slant in {style:x?}"));
   };
   let (Some(underline), Some(strike)) = (style.text.underline, style.text.strike) else {
      return Err(format!("no underline or strikethrough in {style:x?}"));
   };
   let family = style.text.family;
   Ok(format!(
      "family +{family:#x}, weight +{weight:#x}, style +{slant:#x}, underline {underline:x?}, \
       strikethrough {strike:x?}"
   ))
}

#[cfg(any(target_arch = "x86_64", target_os = "macos"))]
pub(super) fn composer_buttons(ix: &Index<'_>) -> Found<String> {
   let bar = composer::composer_buttons(ix)?;
   let emoji = composer::composer_emoji(ix, bar)?;
   let emoji = emoji.map(|emoji| format!(", emoji button {emoji:#x}"));
   Ok(format!("{bar:#x}{}", emoji.unwrap_or_default()))
}

pub(super) fn text_fields(ix: &Index<'_>) -> Found<String> {
   let found = fields::text_fields(ix)?;
   let addresses = [
      ("single", found.line.state),
      ("multi", found.area.state),
      ("ti", found.line.make),
      ("ta", found.area.make),
      ("get", found.state.read),
      ("set", found.write.set),
   ];
   let addresses = addresses.map(|(name, func)| format!("{name}={func:#x}"));
   let value = match found.write.takes {
      fields::ValueArg::Borrowed => "",
      fields::ValueArg::Promoted => " (data, len)",
      fields::ValueArg::Windowless => " (no window)",
   };
   let places = [found.state.waiting, found.state.entities, found.weak.at];
   Ok(format!(
      "{}{value}, rows {:x?}, hint {:x?}, waiting, entities and weak at {places:x?}",
      addresses.join(", "),
      found.rows,
      found.hint
   ))
}

pub(super) fn voice_join(ix: &Index<'_>) -> Found<String> {
   let found = join::voice_join(ix)?;
   entries(ix, found.joins.iter().copied())?;
   shown(Ok(found))
}

pub(super) fn reaction_polls(ix: &Index<'_>) -> Found<String> {
   let polls = reactions::reaction_polls(ix)?;
   let polls = polls
      .iter()
      .map(|found| Ok(format!("{} {found:x?}", hookable(ix, found.poll)?)));
   Ok(polls.collect::<Found<Vec<_>>>()?.join(", "))
}

pub(super) fn burst_entry(ix: &Index<'_>) -> Found<String> {
   let found = reactions::burst_entry(ix, &reactions::reaction_polls(ix)?)?;
   let entry = hookable(ix, found.entry)?;
   Ok(format!(
      "entry {entry}, has reacted {}",
      hookable(ix, found.has_reacted)?
   ))
}

pub(super) fn sticker_server_icons(ix: &Index<'_>) -> Found<String> {
   let found = sticker::server_icons(ix)?;
   let (rail, header) = (hookable(ix, found.rail)?, hookable(ix, found.header)?);
   Ok(format!(
      "rail {rail}, header {header}, from_str {:#x}",
      found.from_str
   ))
}

pub(super) fn stream_quality(ix: &Index<'_>) -> Found<String> {
   let found = stream::stream_quality(ix)?;
   let (kind, gate) = match found.hd {
      stream::HdGate::Check(func) => ("check", func),
      stream::HdGate::Feature(func) => ("feature", func),
   };
   let (gate, perks) = (hookable(ix, gate)?, hookable(ix, found.perks)?);
   Ok(format!(
      "hd {kind} {gate}, perks={perks}, mid=+{:#x}, high=+{:#x}",
      found.stream_mid, found.stream_high
   ))
}

pub(super) fn stream_shape(ix: &Index<'_>) -> Found<String> {
   let found = stream_picture::shape(ix)?;
   Ok(format!(
      "{}, stream=+{:#x}",
      hookable(ix, found.settle)?,
      found.is_stream
   ))
}

pub(super) fn stream_menus(ix: &Index<'_>) -> Found<String> {
   let menu = menu::message_context_menu(ix)?;
   let found = stream_menu::stream_menus(ix, menu.item.bytes, menu.calls.make)?;
   let (quality, camera, start) = (found.quality?, found.camera?, found.start?);
   entries(ix, [quality.rows, camera.rows, start.boxed])?;
   Ok(format!(
      "{quality:x?}, {start:x?}, watched={:#x}, camera={camera:x?}",
      found.watched?
   ))
}

fn server_menu(ix: &Index<'_>) -> Found<(usize, menu::ItemMenu)> {
   let item = menu::message_context_menu(ix)?.item.bytes;
   let server = menu::target_menus(ix, item)?.guild?;
   let items = server.plain.ok_or("the server menu has no item rows")?;
   Ok((server.build, items))
}

pub(super) fn folder_menu(ix: &Index<'_>) -> Found<String> {
   let (build, items) = server_menu(ix)?;
   shown(folder::folder_menu(ix, build, items))
}

pub(super) fn stream_upscaler(ix: &Index<'_>) -> Found<String> {
   let found = stream_picture::upscale(ix)?;
   let mode = hookable(ix, found.mode)?;
   Ok(format!(
      "{mode}, renew={:#x}, platform={:#x}",
      found.refresh, found.platform
   ))
}

pub(super) fn target_menus(ix: &Index<'_>) -> Found<String> {
   let item = menu::message_context_menu(ix)?.item.bytes;
   let menus = menu::target_menus(ix, item)?;
   let refusals = [
      ("person", menus.user.as_ref().err()),
      ("channel", menus.channel.as_ref().err()),
      ("server", menus.guild.as_ref().err()),
   ];
   for (target, refusal) in refusals {
      if let Some(err) = refusal {
         return Err(format!("{target} menu: {err}"));
      }
   }
   shown(Ok(menus))
}

pub(super) fn builtin_commands(ix: &Index<'_>) -> Found<String> {
   let table = commands::builtin_table(ix)?;
   let code = commands::builtin_code(ix, &table)?;
   let run = commands::builtin_run(ix, &code)?;
   let submit = commands::submit(ix)?;
   let lookup = commands::builtin_lookup(ix, &table, &run, submit)?;
   let used = commands::builtin_analytics(ix, &lookup)?;
   let names = table.names.join(" ");
   Ok(format!(
      "{names} {code:x?} {run:x?} {submit:x?} {lookup:x?} {used:x?}"
   ))
}

pub(super) fn builtin_lists(ix: &Index<'_>) -> Found<String> {
   let table = commands::builtin_table(ix)?;
   let code = commands::builtin_code(ix, &table)?;
   let choices = commands::builtin_choices(ix, &code)?;
   let options = commands::builtin_option_layout(ix, &choices)?;
   let sections = commands::builtin_sections(ix, &table, &code)?;
   Ok(format!("{choices:x?} {options:x?} {sections:x?}"))
}

pub(super) fn member_node_row(ix: &Index<'_>) -> Found<String> {
   let row = rows::member_row(ix)?;
   match row.name {
      rows::MemberName::Calls { .. } => shown(rows::node_row(ix, row.func)),
      rows::MemberName::Builder { .. } => Ok("rows are nodes".to_owned()),
      rows::MemberName::Closure { .. } => Ok("not located on arm64".to_owned()),
   }
}

pub(super) fn message_json(ix: &Index<'_>) -> Found<String> {
   let value = match message::message_json(ix) {
      Ok(found) => return shown(Ok(found)),
      Err(err) => err,
   };
   match message::message_writer(ix) {
      Ok(found) => Ok(format!("writer {found:x?}")),
      Err(writer) => Err(format!("{value}; {writer}")),
   }
}

pub(super) fn window_decorations(ix: &Index<'_>) -> Found<String> {
   if ix.image.format != Format::Elf {
      return Ok(titlebar::LINUX_ONLY.to_owned());
   }
   let found = titlebar::decorations(ix)?;
   let wayland = hookable(ix, found.wayland)?;
   Ok(format!(
      "wayland {wayland}, x11 {}",
      hookable(ix, found.x11)?
   ))
}

pub(super) fn shortcuts(ix: &Index<'_>) -> Found<String> {
   let found = gpui::keystroke_dispatch(ix)?;
   Ok(format!(
      "dispatch {:#x}, drop {:#x}",
      found.handler, found.drop_event
   ))
}

pub(super) fn window_validation(ix: &Index<'_>) -> Found<String> {
   let found = gpui::window_validation(ix)?;
   Ok(format!(
      "+{:#x}, forced by {:#x}",
      found.offset, found.message
   ))
}

pub(super) fn settings_label(ix: &Index<'_>) -> Found<String> {
   let found = settings::settings_label(ix)?;
   Ok(format!(
      "{:#x} (id {:#x}, suffix {:#x})",
      found.name, found.id.whole, found.id.brand
   ))
}

pub(super) fn settings_visibility(ix: &Index<'_>) -> Found<String> {
   let guards = settings::settings_visibility(ix)?;
   let guards = guards.iter().map(|guard| {
      let (byte, page) = (guard.imm8(), guard.page());
      format!("{:#x} (imm8 {byte:#x}, page {page})", guard.cmp)
   });
   Ok(guards.collect::<Vec<_>>().join(", "))
}

pub(super) fn settings_section(ix: &Index<'_>) -> Found<String> {
   let found = settings::settings_section(ix)?;
   let captured = match found.args {
      settings::SectionArgs::Captured => ", captured arguments",
      settings::SectionArgs::Direct => "",
   };
   Ok(format!(
      "{:#x} (page +{:#x}{captured})",
      found.draw, found.page_at
   ))
}

pub(super) fn sidebar_rows(ix: &Index<'_>) -> Found<String> {
   let page = settings::settings_section(ix)?.page_at;
   let rows = settings::settings_sidebar_rows(ix, page)?;
   let sidebar = hookable(ix, rows.draw)?;
   let selected = match (hookable(ix, rows.selected.map), rows.selected.slot, ix.isa) {
      (Ok(selected), ..) => selected,
      (_, Some(slot), _) => format!("through {slot:#x}"),
      (_, _, Isa::Aarch64) => format!("call {:#x} rewritten", rows.selected.call),
      (Err(err), ..) => return Err(err),
   };
   let push = match rows.push {
      settings::Push::Inline { .. } => "rows put in by hand".to_owned(),
      settings::Push::Call(push) => hookable(ix, push)?,
   };
   Ok(format!("{rows:x?}, hooks {sidebar}, {selected}, {push}"))
}

pub(super) fn settings_title(ix: &Index<'_>) -> Found<String> {
   let page = settings::settings_section(ix)?.page_at;
   let found = settings::settings_title(ix, page)?;
   let header = hookable(ix, found.header.draw)?;
   let takes = if found.header.page.is_page {
      "page"
   } else {
      "state"
   };
   Ok(format!(
      "name {:#x}, translate {:#x}, header {header}, call {:#x}, {takes} arg {}",
      found.name.func, found.name.translate, found.name.call, found.header.page.argument
   ))
}

pub(super) fn settings_page_select(ix: &Index<'_>) -> Found<String> {
   let page = settings::settings_section(ix)?.page_at;
   let changed = settings::settings_page_changed(ix, page)?;
   let found = settings::settings_page_select(ix, page, changed)?;
   Ok(format!(
      "setter {:#x}, select {}",
      found.set_page,
      hookable(ix, found.click_row)?
   ))
}

pub(super) fn mana_theme(ix: &Index<'_>) -> Found<String> {
   let found = theme::mana_theme(ix)?;
   let set_global = hookable(ix, found.set.global)?;
   let pool_set = found
      .set
      .window
      .map(|func| hookable(ix, func))
      .transpose()?;
   let pool_set = pool_set.unwrap_or_else(|| "none".to_owned());
   Ok(format!(
      "set_global {set_global}, pool {:#x}, pool_set {pool_set}, sync {:#x}, drop {:#x}, size \
       {:#x}, get_mut {:#x}, colors {:#x} of {:#x}, {:x?}",
      found.sync.pool,
      found.sync.theme,
      found.theme.drop,
      found.theme.size,
      found.colors.get_mut,
      found.colors.size,
      found.colors.table_size,
      found.layout
   ))
}

pub(super) fn scene_draw(ix: &Index<'_>) -> Found<String> {
   let found = theme::scene_draw(ix)?;
   let entry = if found.entry == found.draw {
      None
   } else {
      Some(hookable(ix, found.entry)?)
   };
   let entry = entry.unwrap_or_else(|| "draw".to_owned());
   let draw = hookable(ix, found.draw)?;
   let lists = [
      found.shadows,
      found.clips,
      found.layers.map(|layers| layers.list),
   ];
   let [shadows, clips, layers] = lists.map(|list| {
      let list = list.map(|list| format!("+{list:#x}"));
      list.unwrap_or_else(|| "off".to_owned())
   });
   Ok(format!(
      "draw {draw}, entry {entry}, quads +{:#x}, shadows {shadows}, clips {clips}, layers {layers}",
      found.quads
   ))
}

pub(super) fn window_frames(ix: &Index<'_>) -> Found<String> {
   let found = frames::window_frames(ix)?;
   let present = hookable(ix, found.present)?;
   Ok(format!(
      "present {present}, needs_present +{:#x}, damage_switch {:#x}",
      found.needs_present, found.damage_switch
   ))
}

pub(super) fn optimistic_delete(ix: &Index<'_>) -> Found<String> {
   let found = settings::optimistic_delete_of(ix)?;
   let deletes = found.remover.funcs.iter().map(|func| format!("{func:#x}"));
   let deletes = deletes.collect::<Vec<_>>().join(", ");
   let [own, other] = [found.remover.drops_local, found.sibling.drops_local]
      .map(|dismisses| if dismisses { " ephemeral" } else { "" });
   Ok(format!(
      "{deletes} {:?}{own} (sibling {:#x} {:?}{other})",
      found.remover.ids, found.sibling.funcs[0], found.sibling.ids
   ))
}

pub(super) fn pending_delete(ix: &Index<'_>) -> Found<String> {
   let found = pending::pending_delete(ix)?;
   let remove = found.remove.map(|remove| format!("remove {remove:#x}"));
   let remove = remove.unwrap_or_else(|| "no replay removal".to_owned());
   let copy = found.announced.map(|copy| {
      format!(
         ", copy {:#x} announcing {:#x} through {:#x}",
         copy.remove, copy.event, copy.notify
      )
   });
   let copy = copy.unwrap_or_default();
   Ok(format!("record {:#x}, {remove}{copy}", found.record))
}

pub(super) fn views(ix: &Index<'_>) -> Found<String> {
   const KNOWN: [&str; 2] = ["user_panel_view::PanelView", "pane::ChatPaneView"];
   let found = named_views::views(ix)?;
   let known = KNOWN.iter().filter_map(|name| {
      let mut entries = found.named.iter();
      let view = entries.find(|entry| entry.name.ends_with(name))?;
      Some(hookable(ix, view.render).map(|render| format!("{name} {render}")))
   });
   let known = known.collect::<Found<Vec<_>>>()?.join(", ");
   let entities = found.named.iter().filter(|entry| entry.entity).count();
   Ok(format!(
      "{} named ({entities} entities, {} checked), {} unnamed of {} calls, cached {:#x}, \
       placeholder {:#x}, update {:#x}; {known}",
      found.named.len(),
      found.checked,
      found.unnamed.len(),
      found.helper.calls,
      found.helper.func,
      found.helper.placeholder,
      found.helper.update
   ))
}

fn user_panels(ix: &Index<'_>) -> Found<panel::UserPanel> {
   panel::user_panels(ix, modal::div_id(ix)?)
}

pub(super) fn user_panel(ix: &Index<'_>) -> Found<String> {
   let found = user_panels(ix)?;
   let render = hookable(ix, found.render)?;
   let pair = if found.account_pair {
      "in a Div"
   } else {
      "elsewhere, own row"
   };
   Ok(format!(
      "render {render} ({} args), wrap call {:#x} to {:#x}, anchor {}, account pair {pair}",
      found.args, found.wrap, found.wrapper, found.anchor
   ))
}

pub(super) fn front_session(ix: &Index<'_>) -> Found<String> {
   let panel = user_panels(ix)?;
   let found = front_account::front_session(ix, panel.render, panel.args)?;
   Ok(format!(
      "accessor {:#x} (window field {:#x}, args {} and {}), reads {:?}",
      found.accessor, found.field, found.window, found.app, found.reads
   ))
}

pub(super) fn user_panel_slot(ix: &Index<'_>) -> Found<String> {
   let found = voice_slot::voice_slot(ix, user_panels(ix)?.render)?;
   let gate = if found.gate.is_none() {
      "needs"
   } else {
      "opened without"
   };
   Ok(format!("{:#x}, {gate} a call", found.slot))
}

pub(super) fn mention_colors(ix: &Index<'_>) -> Found<String> {
   let found = mention_color::mention_color(ix)?;
   if found.span_at.is_none() && found.run.is_none() {
      return Err("mentions keep their color, their span lookup is inlined".to_owned());
   }
   shown(Ok(found))
}

pub(super) fn voice_name(ix: &Index<'_>) -> Found<String> {
   let found = voice::voice_name(ix)?;
   if found.model.is_none() {
      return Err("the names in voice have no known style".to_owned());
   }
   shown(Ok(found))
}

pub(super) fn plugin_requests(ix: &Index<'_>) -> Found<String> {
   shown(http::plugin_requests(ix, &http::http_transport(ix)?))
}

pub(super) fn voice_join_request(ix: &Index<'_>) -> Found<String> {
   with_entry(ix, voice_request::voice_request(ix)?, |found| found.session)
}

pub(super) fn call_idle(ix: &Index<'_>) -> Found<String> {
   let (dm, afk) = (idle::dm_idle(ix)?, idle::guild_afk(ix)?);
   let polls = [dm, afk.move_poll, afk.disconnect_poll].map(|poll| hookable(ix, poll));
   let [dm, moves, disconnects] = polls;
   Ok(format!(
      "dm {}, afk move {}, afk disconnect {}",
      dm?, moves?, disconnects?
   ))
}

pub(super) fn pending_counts(ix: &Index<'_>) -> Found<String> {
   let found = counts::pending_counts(ix)?;
   let badges = entries(ix, found.badges.funcs())?;
   let friends = hookable(ix, found.counters.friends)?;
   Ok(format!(
      "badges {badges}, friend requests {friends}, message requests {:#x}",
      found.counters.requests
   ))
}

pub(super) fn favorite_media(ix: &Index<'_>) -> Found<String> {
   let found = media::favorite_media(ix)?;
   let video = found.video.iter().map(|video| video.draw);
   let funcs = [
      found.build,
      found.draw.func,
      found.click.func,
      found.star.make,
   ];
   entries(ix, funcs.into_iter().chain(video))?;
   shown(Ok(found))
}

pub(super) fn emoji_menu(ix: &Index<'_>) -> Found<String> {
   let found = emoji::emoji_menu(ix, &gif_menu::gif_menu(ix)?)?;
   with_entry(ix, found, |found| found.build)
}

pub(super) fn emoji_picker_menu(ix: &Index<'_>) -> Found<String> {
   let (_, items) = server_menu(ix)?;
   let found = emoji::picker_menu(ix, items.make, items.bytes)?;
   entries(ix, [found.rows, found.emoji_picked, found.sticker_picked])?;
   shown(Ok(found))
}

pub(super) fn emoji_shape(ix: &Index<'_>) -> Found<String> {
   with_entry(ix, emoji::emoji_shape(ix)?, |found| found.build)
}

pub(super) fn avatar_viewer(ix: &Index<'_>) -> Found<String> {
   let found = media_viewer::avatar_viewer(ix)?;
   let fields = [
      ("items", found.items),
      ("hide options", found.hide_options),
      ("copy", found.copy),
      ("save", found.save),
   ];
   let fields = fields
      .map(|(name, at)| format!("{name} +{at:#x}"))
      .join(", ");
   Ok(format!("build {}, {fields}", hookable(ix, found.build)?))
}

pub(super) fn dm_list_rows(ix: &Index<'_>) -> Found<String> {
   let found = dm_list::dm_list(ix)?;
   let row = hookable(ix, found.row)?;
   Ok(format!(
      "row {row}, lookup {:#x}, channels {:#x}",
      found.lookup, found.channels
   ))
}

pub(super) fn picture_fit(ix: &Index<'_>) -> Found<String> {
   let builders = image::img_builders(ix, layouts(ix)?.div.interactivity.bytes)?;
   hex(
      builders
         .fit
         .ok_or_else(|| "pictures have no fit".to_owned()),
   )
}

pub(super) fn folder_grid(ix: &Index<'_>) -> Found<String> {
   let found = folder_icon::folder_grid(ix)?;
   let fade = found.check(ix.isa, || Ok(scale_fade::scale_fade(ix)?.layout))?;
   let grid = hookable(ix, found.draw)?;
   let folder = found.make_id.map(|at| format!("{at:#x}"));
   let folder = folder.unwrap_or_else(|| "kept as is".to_owned());
   Ok(format!(
      "grid {grid} (args {:?}), folder id {folder}, {fade:x?}",
      found.arity
   ))
}

pub(super) fn server_list_heights(ix: &Index<'_>) -> Found<String> {
   let found = rail::list(ix)?;
   let render = hookable(ix, found.render)?;
   Ok(format!(
      "render {render}, list at self+{:#x} (borrow +{:#x}), remeasure {:#x}",
      found.field, found.borrow, found.remeasure
   ))
}

pub(super) fn server_tooltip(ix: &Index<'_>) -> Found<String> {
   let found = tooltip::tooltip(ix)?;
   let render = hookable(ix, found.render)?;
   Ok(format!(
      "render {render}, server id at self+{:#x}",
      found.guild
   ))
}

pub(super) fn body_layout(ix: &Index<'_>) -> Found<String> {
   let sidebar = channel::channel_sidebar(ix)?;
   let found = body_layout::body_layout(ix, &sidebar, &layouts(ix)?.style)?;
   Ok(format!("{} {found:x?}", hookable(ix, found.func)?))
}

pub(super) fn channel_sidebar(ix: &Index<'_>) -> Found<String> {
   let found = channel::channel_sidebar(ix)?;
   let gate = match found.gate {
      channel::HandleGate::Field(patch) => {
         let code = &patch.patched[..patch.len];
         format!("covered flag {:#x} -> {code:x?}", patch.site)
      },
      channel::HandleGate::Call { covered, site } => {
         format!("covered {} (call {site:#x})", hookable(ix, covered)?)
      },
   };
   let inline = found
      .workspace_site
      .map(|site| format!(" and inline at {site:#x}"));
   let inline = inline.unwrap_or_default();
   let hooks = [found.width, found.column, found.publish].map(|func| hookable(ix, func));
   let [width, column, publish] = hooks;
   Ok(format!(
      "width {}, column {} (call {:#x}), publish {}{inline}, {gate}, rail {:#x}",
      width?, column?, found.column_site, publish?, found.rail
   ))
}

pub(super) fn channel_row(ix: &Index<'_>) -> Found<String> {
   let found = channel::channel_row(ix)?;
   let (mut frame, mut entry) = (found.state.frame.to_string(), String::new());
   if ix.isa == Isa::Aarch64 {
      "sp".clone_into(&mut frame);
      entry = format!(
         ", setter {}, name [sp+{:#x}]",
         hookable(ix, found.naming.func)?,
         found.name
      );
   }
   let args = found
      .state
      .args
      .map(|args| format!("window +{:#x}, app +{:#x}", args.window, args.app));
   let args = args.unwrap_or_else(|| "no window".to_owned());
   Ok(format!(
      "{} (label call {:#x}, channel [{frame}+{:#x}], label +{:#x}, {args}{entry})",
      hookable(ix, found.draw)?,
      found.naming.call,
      found.state.channel,
      found.label
   ))
}

pub(super) fn channel_line(ix: &Index<'_>) -> Found<String> {
   let found = line::channel_line(ix)?;
   let (func, name) = (hookable(ix, found.func)?, hookable(ix, found.name)?);
   let [first, second] = found.buttons;
   Ok(format!(
      "{func}, name {name}, channel +{:#x}, type +{:#x}, muted +{:#x}, buttons +{first:#x} \
       +{second:#x}",
      found.channel, found.kind, found.muted
   ))
}

pub(super) fn channel_buttons(ix: &Index<'_>) -> Found<String> {
   let found = line::channel_buttons(ix)?;
   let func = hookable(ix, found.func)?;
   Ok(format!(
      "{func}, shown +{:#x}, channel +{:#x}, filled +{:#x}, badge +{:#x} ({} bytes)",
      found.shown, found.channel, found.filled, found.badge, found.size
   ))
}

pub(super) fn channel_row_start(ix: &Index<'_>) -> Found<String> {
   let found = channel::channel_row_start(ix)?;
   Ok(format!("call {:#x}, slot +{:#x}", found.call, found.slot))
}

#[cfg(any(target_arch = "x86_64", target_os = "macos"))]
pub(super) fn channel_toolbar(ix: &Index<'_>) -> Found<String> {
   let found = channel::channel_toolbar(ix)?;
   let (button, append) = (hookable(ix, found.button.make)?, hookable(ix, found.add)?);
   let flag = if found.button.takes_flag {
      "with flag"
   } else {
      "no flag"
   };
   Ok(format!(
      "button {button}, append {append}, id {:#x}, sizes {:#x}/{:#x}, click +{:#x}, {flag}",
      found.members, found.button.bytes, found.bytes, found.button.click
   ))
}
