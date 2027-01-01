use std::fmt::Debug;

use phoenix_hook::image::Format;

use super::{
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
      account_in_front,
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
      gif_menu,
      gpui,
      gpui_layout::{
         self,
         GpuiLayout,
      },
      hookable,
      http,
      image,
      join_calls as join,
      mana_theme as theme,
      media_viewer,
      mention_color,
      menu,
      message,
      modal,
      name_in_voice as voice,
      pending,
      rail,
      reactions,
      ready::{
         self as ready_event,
         SourceOfReady,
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
      voice_request,
      voice_slot,
      wheel,
   },
};

pub(super) fn entries(ix: &CodeMap<'_>, funcs: impl IntoIterator<Item = usize>) -> Found<String> {
   let entries = funcs.into_iter().map(|func| hookable(ix, func));
   Ok(entries.collect::<Found<Vec<_>>>()?.join(", "))
}

pub(super) fn with_entry<T: Debug>(
   ix: &CodeMap<'_>,
   found: T,
   entry: impl Fn(&T) -> usize,
) -> Found<String> {
   hookable(ix, entry(&found))?;
   shown(Ok(found))
}

fn layouts(ix: &CodeMap<'_>) -> Found<GpuiLayout> {
   gpui_layout::all_shapes(ix, &gpui::gpui(ix)?)
}

pub(super) fn event_handler(ix: &CodeMap<'_>, event: &str) -> Found<usize> {
   let events = ix.registry()?;
   let id = events
      .id(event)
      .ok_or_else(|| format!("{event} isn't in the registry"))?;
   Ok(events.entry(id).handler)
}

pub(super) fn source_of_ready(ix: &CodeMap<'_>) -> Found<SourceOfReady> {
   ready_event::source(ix, event_handler(ix, "READY")?)
}

pub(super) fn ready(ix: &CodeMap<'_>) -> Found<String> {
   let source = source_of_ready(ix)?;
   let [handler, text] = [source.handler, source.text].map(|func| hookable(ix, func));
   Ok(format!("{} (text {})", handler?, text?))
}

pub(super) fn gpui_builders(ix: &CodeMap<'_>) -> Found<String> {
   let found = gpui::gpui(ix)?;
   if found.div.push.is_some() && found.text.finish.is_some() {
      return shown(Ok(found));
   }
   Err(format!("a builder is missing from {found:x?}"))
}

pub(super) fn text_styles(ix: &CodeMap<'_>) -> Found<String> {
   let style = layouts(ix)?.style;
   let (Some(weight), Some(slant)) = (style.text.weight, style.text.slant) else {
      return Err(format!("no weight or slant in {style:x?}"));
   };
   let (Some(underline), Some(strike)) = (style.text.underline, style.text.strike) else {
      return Err(format!("no underline or strikethrough in {style:x?}"));
   };
   let family = style.text.family;
   Ok(format!(
      "font: family +{family:#x}, weight +{weight:#x}, slant +{slant:#x}, under {underline:x?}, \
       through {strike:x?}"
   ))
}

#[cfg(any(target_arch = "x86_64", target_os = "macos"))]
pub(super) fn buttons_of_composer(ix: &CodeMap<'_>) -> Found<String> {
   let bar = composer::buttons_of_composer(ix)?;
   let emoji = composer::emoji_button(ix, bar)?;
   let emoji = emoji.map(|emoji| format!(", the button for emojis {emoji:#x}"));
   Ok(format!("{bar:#x}{}", emoji.unwrap_or_default()))
}

pub(super) fn fields_with_text(ix: &CodeMap<'_>) -> Found<String> {
   let found = fields::fields_with_text(ix)?;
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
      fields::ArgumentForValue::Borrowed => "",
      fields::ArgumentForValue::Promoted => " as data and len",
      fields::ArgumentForValue::Windowless => " and no window",
   };
   let places = [found.state.waiting, found.state.entities, found.weak.at];
   Ok(format!(
      "{}{value}, rows {:x?}, hint {:x?}, waiting, entities and weak at {places:x?}",
      addresses.join(", "),
      found.rows,
      found.hint
   ))
}

pub(super) fn join_calls(ix: &CodeMap<'_>) -> Found<String> {
   let found = join::join_calls(ix)?;
   entries(ix, found.joins.iter().copied())?;
   shown(Ok(found))
}

pub(super) fn reaction_checks(ix: &CodeMap<'_>) -> Found<String> {
   let polls = reactions::reaction_checks(ix)?;
   let polls = polls
      .iter()
      .map(|found| Ok(format!("{} {found:x?}", hookable(ix, found.poll)?)));
   Ok(polls.collect::<Found<Vec<_>>>()?.join(", "))
}

pub(super) fn super_entry(ix: &CodeMap<'_>) -> Found<String> {
   let found = reactions::super_entry(ix, &reactions::reaction_checks(ix)?)?;
   let entry = hookable(ix, found.entry)?;
   Ok(format!(
      "entry at {entry}, own reaction at {}",
      hookable(ix, found.has_reacted)?
   ))
}

pub(super) fn sticker_server_icons(ix: &CodeMap<'_>) -> Found<String> {
   let found = sticker::server_icons(ix)?;
   let (rail, header) = (hookable(ix, found.rail)?, hookable(ix, found.header)?);
   Ok(format!(
      "rail {rail}, header {header}, from_str {:#x}",
      found.from_str
   ))
}

pub(super) fn stream_quality(ix: &CodeMap<'_>) -> Found<String> {
   let found = stream::stream_quality(ix)?;
   let (kind, gate) = match found.hd {
      stream::HdCheck::Check(func) => ("check", func),
      stream::HdCheck::Feature(func) => ("feature", func),
   };
   let (gate, perks) = (hookable(ix, gate)?, hookable(ix, found.perks)?);
   Ok(format!(
      "hd {kind} {gate}, perks={perks}, mid=+{:#x}, high=+{:#x}",
      found.stream_mid, found.stream_high
   ))
}

pub(super) fn stream_shape(ix: &CodeMap<'_>) -> Found<String> {
   let found = stream_picture::shape(ix)?;
   Ok(format!(
      "{}, stream=+{:#x}",
      hookable(ix, found.settle)?,
      found.is_stream
   ))
}

pub(super) fn stream_menus(ix: &CodeMap<'_>) -> Found<String> {
   let menu = menu::menu_for_message(ix)?;
   let found = stream_menu::stream_menus(ix, menu.item.bytes, menu.calls.make)?;
   let (quality, camera, start) = (found.quality?, found.camera?, found.start?);
   entries(ix, [quality.rows, camera.rows, start.boxed])?;
   Ok(format!(
      "{quality:x?}, {start:x?}, watched={:#x}, camera={camera:x?}",
      found.watched?
   ))
}

fn server_menu(ix: &CodeMap<'_>) -> Found<(usize, menu::ItemMenu)> {
   let item = menu::menu_for_message(ix)?.item.bytes;
   let server = menu::menus_on_target(ix, item)?.guild?;
   let items = server.plain.ok_or("no rows in the server menu")?;
   Ok((server.build, items))
}

pub(super) fn folder_menu(ix: &CodeMap<'_>) -> Found<String> {
   let (build, items) = server_menu(ix)?;
   shown(folder::folder_menu(ix, build, items))
}

pub(super) fn stream_upscaler(ix: &CodeMap<'_>) -> Found<String> {
   let found = stream_picture::upscale(ix)?;
   let mode = hookable(ix, found.mode)?;
   Ok(format!(
      "{mode}, renew={:#x}, platform={:#x}",
      found.refresh, found.platform
   ))
}

pub(super) fn menus_on_target(ix: &CodeMap<'_>) -> Found<String> {
   let item = menu::menu_for_message(ix)?.item.bytes;
   let menus = menu::menus_on_target(ix, item)?;
   let refusals = [
      ("person", menus.user.as_ref().err()),
      ("channel", menus.channel.as_ref().err()),
      ("server", menus.guild.as_ref().err()),
      ("group", menus.group.as_ref().err()),
   ];
   let refusals = refusals.iter();
   let refusals = refusals.filter_map(|(target, err)| Some(format!("{target} menu: {}", (*err)?)));
   let refusals = refusals.collect::<Vec<_>>();
   if !refusals.is_empty() {
      return Err(refusals.join("; "));
   }
   shown(Ok(menus))
}

pub(super) fn builtin_commands(ix: &CodeMap<'_>) -> Found<String> {
   let table = commands::command_table(ix)?;
   let code = commands::command_code(ix, &table)?;
   let run = commands::command_runner(ix, &code)?;
   let submit = commands::submit(ix)?;
   let lookup = commands::command_lookup(ix, &table, &run, submit)?;
   let used = commands::command_analytics(ix, &lookup)?;
   let names = table.names.join(" ");
   Ok(format!(
      "{names} {code:x?} {run:x?} {submit:x?} {lookup:x?} {used:x?}"
   ))
}

pub(super) fn builtin_lists(ix: &CodeMap<'_>) -> Found<String> {
   let table = commands::command_table(ix)?;
   let code = commands::command_code(ix, &table)?;
   let choices = commands::command_choices(ix, &code)?;
   let options = commands::command_option_layout(ix, &choices)?;
   let sections = commands::command_sections(ix, &table, &code)?;
   Ok(format!("{choices:x?} {options:x?} {sections:x?}"))
}

pub(super) fn member_node_row(ix: &CodeMap<'_>) -> Found<String> {
   let row = rows::row_of_member(ix)?;
   match row.name {
      rows::NameSpot::Calls { .. } => shown(rows::row_as_node(ix, row.func)),
      rows::NameSpot::Builder { .. } => Ok("this build makes rows out of nodes".to_owned()),
      rows::NameSpot::Closure { .. } => Ok("nobody looked this up on arm64".to_owned()),
   }
}

pub(super) fn json_of_message(ix: &CodeMap<'_>) -> Found<String> {
   let value = match message::json_of_message(ix) {
      Ok(found) => return shown(Ok(found)),
      Err(err) => err,
   };
   match message::writer_to_message(ix) {
      Ok(found) => Ok(format!("writer {found:x?}")),
      Err(writer) => Err(format!("{value}; {writer}")),
   }
}

pub(super) fn window_decorations(ix: &CodeMap<'_>) -> Found<String> {
   if ix.image.format != Format::Elf {
      return Ok(wheel::ONLY_LINUX.to_owned());
   }
   let found = titlebar::decorations(ix)?;
   let wayland = hookable(ix, found.wayland)?;
   Ok(format!(
      "wayland {wayland}, x11 {}",
      hookable(ix, found.x11)?
   ))
}

pub(super) fn shortcuts(ix: &CodeMap<'_>) -> Found<String> {
   let found = gpui::dispatch_of_keys(ix)?;
   Ok(format!(
      "dispatches at {:#x}, drops at {:#x}",
      found.handler, found.drop_event
   ))
}

pub(super) fn window_validation(ix: &CodeMap<'_>) -> Found<String> {
   let found = gpui::window_validation(ix)?;
   Ok(format!(
      "+{:#x}, forced by {:#x}",
      found.disp, found.message
   ))
}

pub(super) fn label_in_settings(ix: &CodeMap<'_>) -> Found<String> {
   let found = settings::label_in_settings(ix)?;
   Ok(format!(
      "{:#x}, id at {:#x}, suffix at {:#x}",
      found.name, found.id.whole, found.id.brand
   ))
}

pub(super) fn sight_in_settings(ix: &CodeMap<'_>) -> Found<String> {
   let guards = settings::sight_in_settings(ix)?;
   let guards = guards.iter().map(|guard| {
      let (byte, page) = (guard.imm8(), guard.page());
      format!("{:#x} (imm8 {byte:#x}, page {page})", guard.cmp)
   });
   Ok(guards.collect::<Vec<_>>().join(", "))
}

pub(super) fn section_in_settings(ix: &CodeMap<'_>) -> Found<String> {
   let found = settings::section_in_settings(ix)?;
   let captured = match found.args {
      settings::ArgsOfSection::Captured => ", captured arguments",
      settings::ArgsOfSection::Direct => "",
   };
   Ok(format!(
      "{:#x} (page +{:#x}{captured})",
      found.draw, found.page_at
   ))
}

pub(super) fn rows_of_sidebar(ix: &CodeMap<'_>) -> Found<String> {
   let page = settings::section_in_settings(ix)?.page_at;
   let rows = settings::rows_in_sidebar(ix, page)?;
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

pub(super) fn title_in_settings(ix: &CodeMap<'_>) -> Found<String> {
   let page = settings::section_in_settings(ix)?.page_at;
   let found = settings::title_in_settings(ix, page)?;
   let header = hookable(ix, found.header.draw)?;
   let takes = if found.header.page.shows_page {
      "page"
   } else {
      "state"
   };
   Ok(format!(
      "name at {:#x}, translate at {:#x}, header at {header}, its call at {:#x} with {takes}, \
       argument {}",
      found.name.func, found.name.translate, found.name.call, found.header.page.argument
   ))
}

pub(super) fn select_on_page(ix: &CodeMap<'_>) -> Found<String> {
   let page = settings::section_in_settings(ix)?.page_at;
   let changed = settings::page_switched(ix, page)?;
   let found = settings::select_on_page(ix, page, changed)?;
   Ok(format!(
      "sets at {:#x}, selects {}",
      found.set_page,
      hookable(ix, found.click_row)?
   ))
}

pub(super) fn mana_theme(ix: &CodeMap<'_>) -> Found<String> {
   let found = theme::mana_theme(ix)?;
   let set_global = hookable(ix, found.set.global)?;
   let pool_set = found
      .set
      .window
      .map(|func| hookable(ix, func))
      .transpose()?;
   let pool_set = pool_set.unwrap_or_else(|| "none".to_owned());
   Ok(format!(
      "set_global at {set_global}, pool at {:#x}, pool_set at {pool_set}, sync at {:#x}, drop at \
       {:#x}, {:#x} bytes, get_mut at {:#x}, {:#x} colors from {:#x}, {:x?}",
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

pub(super) fn draws_scene(ix: &CodeMap<'_>) -> Found<String> {
   let found = theme::draws_scene(ix)?;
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
   let kept = found.kept.map(|kept| {
      format!(
         "forgotten at {:#x} (+{:#x}, +{:#x})",
         kept.forget, kept.frame, kept.is_stale
      )
   });
   let kept = kept.unwrap_or_else(|| "never forgotten".to_owned());
   Ok(format!(
      "drawn at {draw}, entered at {entry}, quads from +{:#x}, shadows {shadows}, clips {clips}, \
       layers {layers}, kept frame {kept}",
      found.quads
   ))
}

pub(super) fn early_delete(ix: &CodeMap<'_>) -> Found<String> {
   let found = settings::early_delete_in(ix)?;
   let deletes = found.remover.funcs.iter().map(|func| format!("{func:#x}"));
   let deletes = deletes.collect::<Vec<_>>().join(", ");
   let [own, other] = [found.remover.drops_local, found.sibling.drops_local]
      .map(|dismisses| if dismisses { " ephemeral" } else { "" });
   Ok(format!(
      "{deletes} {:?}{own} (sibling {:#x} {:?}{other})",
      found.remover.ids, found.sibling.funcs[0], found.sibling.ids
   ))
}

pub(super) fn pending_delete(ix: &CodeMap<'_>) -> Found<String> {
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

pub(super) fn views(ix: &CodeMap<'_>) -> Found<String> {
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
      "{} have a name ({entities} entities, {} looked at), {} of {} calls have none, cached at \
       {:#x}, placeholder at {:#x}, update at {:#x}; {known}",
      found.named.len(),
      found.checked,
      found.unnamed.len(),
      found.helper.calls,
      found.helper.func,
      found.helper.placeholder,
      found.helper.update
   ))
}

fn panels_by_user(ix: &CodeMap<'_>) -> Found<panel::UserPanel> {
   panel::panels_by_user(ix, modal::box_name_call(ix)?)
}

pub(super) fn user_panel(ix: &CodeMap<'_>) -> Found<String> {
   let found = panels_by_user(ix)?;
   let render = hookable(ix, found.render)?;
   let pair = if found.account_pair {
      "in a Div"
   } else {
      "elsewhere, own row"
   };
   Ok(format!(
      "drawn at {render} with {} args, wrapped at {:#x} by {:#x}, anchor {}, pair of accounts \
       {pair}",
      found.args, found.wrap, found.wrapper, found.anchor
   ))
}

pub(super) fn session_in_front(ix: &CodeMap<'_>) -> Found<String> {
   let panel = panels_by_user(ix)?;
   let found = account_in_front::session_in_front(ix, panel.render, panel.args)?;
   Ok(format!(
      "accessor {:#x} (window field {:#x}, args {} and {}), reads {:?}",
      found.accessor, found.field, found.window, found.app, found.reads
   ))
}

pub(super) fn user_panel_slot(ix: &CodeMap<'_>) -> Found<String> {
   let found = voice_slot::voice_slot(ix, panels_by_user(ix)?.render)?;
   let gate = if found.gate.is_none() {
      "needs"
   } else {
      "opened without"
   };
   Ok(format!("{:#x}, {gate} a call", found.slot))
}

pub(super) fn mention_colors(ix: &CodeMap<'_>) -> Found<String> {
   let found = mention_color::mention_color(ix)?;
   if found.span_at.is_none() && found.run.is_none() {
      return Err("mentions keep their color, their span lookup is inlined".to_owned());
   }
   shown(Ok(found))
}

pub(super) fn name_in_voice(ix: &CodeMap<'_>) -> Found<String> {
   let found = voice::name_in_voice(ix)?;
   if found.model.is_none() {
      return Err("the names in voice have no known style".to_owned());
   }
   shown(Ok(found))
}

pub(super) fn requests_by_plugins(ix: &CodeMap<'_>) -> Found<String> {
   shown(http::requests_by_plugins(
      ix,
      &http::transport_for_http(ix)?,
   ))
}

pub(super) fn voice_join_request(ix: &CodeMap<'_>) -> Found<String> {
   with_entry(ix, voice_request::voice_request(ix)?, |found| found.session)
}

pub(super) fn call_idle(ix: &CodeMap<'_>) -> Found<String> {
   let (dm, afk) = (idle::direct_call_idle(ix)?, idle::server_call_idle(ix)?);
   let polls = [dm, afk.move_check, afk.leave_check].map(|poll| hookable(ix, poll));
   let [dm, moves, disconnects] = polls;
   Ok(format!(
      "in DMs {}, moved when away {}, hung up when away {}",
      dm?, moves?, disconnects?
   ))
}

pub(super) fn open_tallies(ix: &CodeMap<'_>) -> Found<String> {
   let found = counts::open_tallies(ix)?;
   let badges = entries(ix, found.badges.funcs())?;
   let friends = hookable(ix, found.counters.friends)?;
   Ok(format!(
      "badges at {badges}, friends asking at {friends}, messages asking at {:#x}",
      found.counters.requests
   ))
}

pub(super) fn favorite_media(ix: &CodeMap<'_>) -> Found<String> {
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

pub(super) fn emoji_menu(ix: &CodeMap<'_>) -> Found<String> {
   let found = emoji::emoji_menu(ix, &gif_menu::gif_menu(ix)?)?;
   with_entry(ix, found, |found| found.build)
}

pub(super) fn emoji_picker_menu(ix: &CodeMap<'_>) -> Found<String> {
   let (_, items) = server_menu(ix)?;
   let found = emoji::picker_menu(ix, items.make, items.bytes)?;
   entries(ix, [found.rows, found.took_emoji, found.took_sticker])?;
   shown(Ok(found))
}

pub(super) fn emoji_shape(ix: &CodeMap<'_>) -> Found<String> {
   with_entry(ix, emoji::emoji_shape(ix)?, |found| found.build)
}

pub(super) fn picture_viewer(ix: &CodeMap<'_>) -> Found<String> {
   let found = media_viewer::picture_viewer(ix)?;
   let fields = [
      ("items", found.items),
      ("hide options", found.without_menu),
      ("copy", found.copy),
      ("save", found.save),
   ];
   let fields = fields
      .map(|(name, at)| format!("{name} +{at:#x}"))
      .join(", ");
   Ok(format!("build {}, {fields}", hookable(ix, found.build)?))
}

pub(super) fn dm_list_rows(ix: &CodeMap<'_>) -> Found<String> {
   let found = dm_list::dm_list(ix)?;
   let row = hookable(ix, found.row)?;
   Ok(format!(
      "row {row}, lookup {:#x}, channels {:#x}",
      found.lookup, found.channels
   ))
}

pub(super) fn picture_fit(ix: &CodeMap<'_>) -> Found<String> {
   let builders = image::img_parts(ix, layouts(ix)?.div.interactivity.bytes)?;
   hex(
      builders
         .fit
         .ok_or_else(|| "pictures have no fit".to_owned()),
   )
}

pub(super) fn grid_of_folder(ix: &CodeMap<'_>) -> Found<String> {
   let found = folder_icon::grid_of_folder(ix)?;
   let fade = found.check(ix.isa, || Ok(scale_fade::scale_fade(ix)?.layout))?;
   let grid = hookable(ix, found.draw)?;
   let folder = found.make_id.map(|at| format!("{at:#x}"));
   let folder = folder.unwrap_or_else(|| "kept as is".to_owned());
   Ok(format!(
      "grid {grid} (args {:?}), folder id {folder}, {fade:x?}",
      found.arity
   ))
}

pub(super) fn server_list_heights(ix: &CodeMap<'_>) -> Found<String> {
   let found = rail::list(ix)?;
   let render = hookable(ix, found.render)?;
   Ok(format!(
      "drawn at {render}, its list +{:#x} (borrowed +{:#x}), measured at {:#x}",
      found.field, found.borrow, found.measure_anew
   ))
}

pub(super) fn server_tooltip(ix: &CodeMap<'_>) -> Found<String> {
   let found = tooltip::tooltip(ix)?;
   let render = hookable(ix, found.render)?;
   Ok(format!(
      "drawn at {render}, the server's id is +{:#x}",
      found.guild
   ))
}

pub(super) fn body_layout(ix: &CodeMap<'_>) -> Found<String> {
   let sidebar = channel::channel_column(ix)?;
   let found = body_layout::body_layout(ix, &sidebar, &layouts(ix)?.style)?;
   Ok(format!("{} {found:x?}", hookable(ix, found.func)?))
}

pub(super) fn channel_column(ix: &CodeMap<'_>) -> Found<String> {
   let found = channel::channel_column(ix)?;
   let gate = match found.gate {
      channel::ResizeGate::Field(patch) => {
         let code = &patch.patched[..patch.len];
         format!("covered: {:#x} turns into {code:x?}", patch.site)
      },
      channel::ResizeGate::Call { covered, site } => {
         format!("covered: {}, called at {site:#x}", hookable(ix, covered)?)
      },
   };
   let inline = found
      .workspace_site
      .map(|site| format!(" and inline at {site:#x}"));
   let inline = inline.unwrap_or_default();
   let hooks = [found.width, found.column, found.publish].map(|func| hookable(ix, func));
   let [width, column, publish] = hooks;
   Ok(format!(
      "width at {}, column at {} (called at {:#x}), told at {}{inline}, {gate}, rail at {:#x}",
      width?, column?, found.column_at, publish?, found.rail
   ))
}

pub(super) fn channel_row(ix: &CodeMap<'_>) -> Found<String> {
   let found = channel::channel_row(ix)?;
   let (mut frame, mut entry) = (found.state.frame.to_string(), String::new());
   if ix.isa == Isa::Aarch64 {
      "sp".clone_into(&mut frame);
      entry = format!(
         ", sets at {}, its name is at sp+{:#x}",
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
      "{} (label at {:#x}, channel in [{frame}+{:#x}], label from +{:#x}, {args}{entry})",
      hookable(ix, found.draw)?,
      found.naming.call,
      found.state.channel,
      found.label
   ))
}

pub(super) fn channel_line(ix: &CodeMap<'_>) -> Found<String> {
   let found = line::channel_line(ix)?;
   let (func, name) = (hookable(ix, found.func)?, hookable(ix, found.name)?);
   let [first, second] = found.buttons;
   Ok(format!(
      "{func}, name {name}, channel +{:#x}, type +{:#x}, muted +{:#x}, buttons +{first:#x} \
       +{second:#x}",
      found.channel, found.kind, found.muted
   ))
}

pub(super) fn channel_buttons(ix: &CodeMap<'_>) -> Found<String> {
   let found = line::channel_buttons(ix)?;
   let func = hookable(ix, found.func)?;
   Ok(format!(
      "{func}, shown +{:#x}, channel +{:#x}, filled +{:#x}, badge +{:#x} ({} bytes)",
      found.shown, found.channel, found.filled, found.badge, found.size
   ))
}

pub(super) fn start_of_channel_row(ix: &CodeMap<'_>) -> Found<String> {
   let found = channel::start_of_channel_row(ix)?;
   Ok(format!("call {:#x}, slot +{:#x}", found.call, found.slot))
}

#[cfg(any(target_arch = "x86_64", target_os = "macos"))]
pub(super) fn toolbar_of_channel(ix: &CodeMap<'_>) -> Found<String> {
   let found = channel::toolbar_of_channel(ix)?;
   let (button, append) = (hookable(ix, found.button.make)?, hookable(ix, found.add)?);
   let flag = if found.button.takes_flag {
      "with flag"
   } else {
      "no flag"
   };
   Ok(format!(
      "button at {button}, added at {append}, its id at {:#x}, bytes {:#x}/{:#x}, click from \
       +{:#x}, {flag}",
      found.members, found.button.bytes, found.bytes, found.button.click
   ))
}
