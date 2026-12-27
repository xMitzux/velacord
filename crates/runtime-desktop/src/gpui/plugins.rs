use std::{
   collections::{
      BTreeSet,
      HashSet,
   },
   sync::{
      Mutex,
      PoisonError,
   },
};

use phoenix_runtime::{
   PluginInfo,
   update::{
      self,
      Catalog,
   },
};

use super::{
   Action,
   BtnSize,
   BtnVariant,
   Builder,
   DesktopCompat,
   PluginFilter,
   RawDiv,
   SELECT_FN_VTBL,
   UiState,
   W_FULL,
   chain,
   chrome::Theme,
   fraction,
   gpui_px,
   matches_query,
   register_action,
   words,
};

pub(super) const GEAR_SVG: &str =
   "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path fill-rule=\"evenodd\" \
    d=\"M19.90 9.81 L22.64 10.17 L22.64 13.83 L19.90 14.19 L19.13 16.04 L20.82 18.23 L18.23 20.82 \
    L16.04 19.13 L14.19 19.90 L13.83 22.64 L10.17 22.64 L9.81 19.90 L7.96 19.13 L5.77 20.82 L3.18 \
    18.23 L4.87 16.04 L4.10 14.19 L1.36 13.83 L1.36 10.17 L4.10 9.81 L4.87 7.96 L3.18 5.77 L5.77 \
    3.18 L7.96 4.87 L9.81 4.10 L10.17 1.36 L13.83 1.36 L14.19 4.10 L16.04 4.87 L18.23 3.18 L20.82 \
    5.77 L19.13 7.96Z M12 8.6 A3.4 3.4 0 1 0 12 15.4 A3.4 3.4 0 1 0 12 8.6Z\"/></svg>";

const INFO_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path \
                        fill-rule=\"evenodd\" d=\"M12 2 A10 10 0 1 0 12 22 A10 10 0 1 0 12 2Z M12 \
                        3.8 A8.2 8.2 0 1 1 12 20.2 A8.2 8.2 0 1 1 12 3.8Z M10.9 10.5 H13.1 V17 \
                        H10.9Z M12 6.4 A1.35 1.35 0 1 0 12 9.1 A1.35 1.35 0 1 0 12 6.4Z\"/></svg>";

const PAGE: usize = 40;

static SHOWN: Mutex<(String, usize)> = Mutex::new((String::new(), PAGE));

pub(super) fn shown_for(key: String) -> usize {
   let mut shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
   if shown.0 != key {
      *shown = (key, PAGE);
   }
   shown.1
}

pub(super) fn show_more() {
   SHOWN.lock().unwrap_or_else(PoisonError::into_inner).1 += PAGE;
   crate::modal::force_redraw();
}

pub(super) fn more_button(b: &Builder, left: usize) -> RawDiv {
   let mut row = b.h_row(0.0, false);
   b.style_div(&mut row, |s| s.length(s.at.size[0], W_FULL));
   let label = format!("Show {} more ({left} left)", left.min(PAGE));
   b.push_button(
      row,
      "velacord-show-more",
      &label,
      BtnVariant::Secondary,
      BtnSize::Small,
      Action::ShowMore,
   )
}

pub(super) struct Facts {
   pub(super) new:     bool,
   pub(super) yours:   bool,
   pub(super) problem: Option<String>,
   pub(super) restart: bool,
}

const SHIPPED_MANIFEST: &str = include_str!("../../../../plugins/Cargo.toml");

fn shipped_with_velacord(name: &str) -> bool {
   static NAMES: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
   NAMES
      .get_or_init(|| {
         let Some(start) = SHIPPED_MANIFEST.find("members") else {
            return HashSet::new();
         };
         let list = &SHIPPED_MANIFEST[start..];
         let list = &list[..list.find(']').unwrap_or(list.len())];
         list
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|member| !member.is_empty() && *member != "example" && *member != "canary")
            .map(str::to_owned)
            .collect()
      })
      .contains(name)
}

pub(super) struct Context {
   pub(super) new: BTreeSet<String>,
   official:       Option<HashSet<String>>,
   sources:        phoenix_runtime::repos::Sources,
   restart:        Vec<String>,
}

impl Context {
   pub(super) fn gather(all: &[PluginInfo]) -> Self {
      let official = match update::catalog() {
         Catalog::Loaded(items) => {
            Some(
               items
                  .into_iter()
                  .filter(|item| item.repo.is_none())
                  .map(|item| item.name)
                  .collect(),
            )
         },
         Catalog::Unfetched => {
            update::fetch_catalog();
            None
         },
         Catalog::Loading | Catalog::Failed(_) => None,
      };
      Self {
         new: super::seen::new_plugins(all),
         official,
         sources: phoenix_runtime::repos::sources(),
         restart: phoenix_runtime::restart_pending(),
      }
   }

   pub(super) fn restart_pending(&self) -> usize {
      self.restart.len()
   }

   pub(super) fn facts(&self, plugin: &PluginInfo) -> Facts {
      let from_repo = self.sources.contains_key(&plugin.name);
      let official = !from_repo
         && (shipped_with_velacord(&plugin.name)
            || self
               .official
               .as_ref()
               .is_some_and(|official| official.contains(&plugin.name)));
      Facts {
         new:     self.new.contains(&plugin.name),
         yours:   !phoenix_runtime::ships(&plugin.name) && !official,
         problem: problem(plugin),
         restart: self.restart.iter().any(|name| *name == plugin.name),
      }
   }
}

pub(super) fn problem(plugin: &PluginInfo) -> Option<String> {
   if !plugin.state.supported() {
      return Some("Not available on this platform".to_owned());
   }
   if plugin.state.is_on() {
      let missing = crate::holds::missing(&plugin.name);
      if !missing.is_empty() {
         return Some(words::missing_sentence(&missing));
      }
   }
   plugin.state.error().map(words::error_sentence)
}

const FILTERS: [PluginFilter; 6] = [
   PluginFilter::All,
   PluginFilter::Enabled,
   PluginFilter::Disabled,
   PluginFilter::Unavailable,
   PluginFilter::New,
   PluginFilter::Yours,
];

pub(super) fn render_tab(
   b: &Builder,
   root: RawDiv,
   plugins: &[PluginInfo],
   ui: &UiState,
   search: Option<crate::modal::PageField>,
   ctx: &Context,
) -> RawDiv {
   let facts: Vec<Facts> = plugins.iter().map(|plugin| ctx.facts(plugin)).collect();
   let counts: Vec<usize> = FILTERS
      .iter()
      .map(|filter| {
         plugins
            .iter()
            .zip(&facts)
            .filter(|(plugin, facts)| filter.keeps(plugin, facts))
            .count()
      })
      .collect();
   let shown: Vec<(PluginFilter, usize)> = FILTERS
      .into_iter()
      .zip(counts)
      .filter(|&(filter, count)| {
         count > 0
            || filter == ui.filter
            || matches!(
               filter,
               PluginFilter::All
                  | PluginFilter::Enabled
                  | PluginFilter::Disabled
                  | PluginFilter::Yours
            )
      })
      .collect();

   let mut bar = b.card(10.0, 12.0, 10.0, 0.22);
   let mut query = String::new();
   if let Some(mut field) = search {
      let mut wrap = b.raw_div();
      b.style_div(&mut wrap, |s| s.length(s.at.size[0], W_FULL));
      if b.push_any(&mut wrap, &mut field.element) {
         bar = b.push_div(bar, wrap);
         query = field.text;
      }
   }
   bar = b.push_div(bar, filter_row(b, ui.filter, &shown));
   bar = b.push_div(bar, toolbar_actions(b));
   let root = b.push_div(root, bar);

   let wanted = |plugin: &PluginInfo, facts: &Facts| {
      ui.filter.keeps(plugin, facts)
         && (matches_query(&plugin.name, plugin.header.description.as_deref(), &query)
            || matches_query(
               &phoenix_runtime::display::display_name(&plugin.name),
               None,
               &query,
            )
            || plugin
               .header
               .author
               .as_deref()
               .is_some_and(|author| matches_query(author, None, &query)))
   };
   let matching: Vec<(&PluginInfo, &Facts)> = plugins
      .iter()
      .zip(&facts)
      .filter(|(plugin, facts)| wanted(plugin, facts))
      .collect();
   let yours_total = matching.iter().filter(|(_, facts)| facts.yours).count();
   let ours_total = matching.len() - yours_total;
   let limit = shown_for(format!("plugins|{}|{}", ui.filter.label(), query.trim()));
   let left = matching.len().saturating_sub(limit);
   let mut yours = Vec::new();
   let mut ours = Vec::new();
   let ordered = matching
      .iter()
      .filter(|(_, facts)| facts.yours)
      .chain(matching.iter().filter(|(_, facts)| !facts.yours));
   for (plugin, facts) in ordered.take(limit) {
      let drawn = card(b, plugin, facts);
      if facts.yours {
         yours.push(drawn);
      } else {
         ours.push(drawn);
      }
   }
   let more = |root: RawDiv| {
      if left > 0 {
         b.push_div(root, more_button(b, left))
      } else {
         root
      }
   };

   let searching = !query.trim().is_empty();
   if ui.filter == PluginFilter::Yours {
      if yours.is_empty() && !searching {
         return b.push_div(root, yours_empty(b));
      }
      return more(b.push_div(
         root,
         grid_counted(
            b,
            "Your plugins",
            yours_total,
            yours,
            "None of your plugins match your search.",
         ),
      ));
   }
   let empty = if plugins.is_empty() {
      "Open the plugin catalog to add some."
   } else if searching {
      "Nothing matches your search. Try fewer or different words."
   } else {
      "No plugins fit this filter right now."
   };
   if yours_total == 0 {
      return more(b.push_div(root, grid_counted(b, "Plugins", ours_total, ours, empty)));
   }
   let root = b.push_div(
      root,
      grid_counted(b, "Your plugins", yours_total, yours, empty),
   );
   if ours.is_empty() {
      return more(root);
   }
   more(b.push_div(
      root,
      grid_counted(
         b,
         "Plugins that come with Velacord",
         ours_total,
         ours,
         empty,
      ),
   ))
}

fn filter_row(b: &Builder, chosen: PluginFilter, shown: &[(PluginFilter, usize)]) -> RawDiv {
   let labels: Vec<String> = shown
      .iter()
      .map(|(filter, count)| format!("{} {count}", filter.label()).replace(' ', "\u{a0}"))
      .collect();
   let mut row = b.wrap_row(8.0);
   if b.sym.div_push_any.is_some() && super::hosted::has_segmented() {
      let names: Vec<&str> = labels.iter().map(String::as_str).collect();
      let picked = shown.iter().position(|(filter, _)| *filter == chosen);
      let choose = register_action(Action::Choose(
         shown
            .iter()
            .map(|(filter, _)| Action::SetFilter(*filter))
            .collect(),
      ));
      if let Some(mut control) = super::hosted::segmented(
         "velacord-plugin-filters",
         &names,
         picked,
         &raw const SELECT_FN_VTBL,
         choose,
      ) && b.push_any(&mut row, &mut control)
      {
         return row;
      }
   }
   for ((filter, _), label) in shown.iter().zip(&labels) {
      row = b.push_button(
         row,
         &format!("velacord-plugin-filter-{}", filter.label()),
         label,
         if *filter == chosen {
            BtnVariant::Primary
         } else {
            BtnVariant::Secondary
         },
         BtnSize::Small,
         Action::SetFilter(*filter),
      );
   }
   row
}

fn yours_empty(b: &Builder) -> RawDiv {
   let mut body = b.v_stack(10.0);
   if let Some(label) = b.text_line_weighted("Your plugins", b.theme.text, 16.0, Some(600.0)) {
      body = b.push_div(body, label);
   }
   let mut message = b.card(8.0, 18.0, 10.0, 0.22);
   let lines = [
      (
         "You have not added any plugins of your own yet.",
         b.theme.text,
         15.0,
         Some(600.0),
      ),
      (
         "Anyone can write a Velacord plugin. Install one from a link or a file, or drop it into \
          your plugins folder.",
         b.theme.muted,
         13.0,
         None,
      ),
      (
         "Your own plugins stay on this computer. They are never shipped with Velacord.",
         b.theme.muted,
         13.0,
         None,
      ),
   ];
   for (text, color, size, weight) in lines {
      if let Some(line) = b.text_line_weighted(text, color, size, weight) {
         message = b.push_div(message, line);
      }
   }
   let mut actions = b.h_row(8.0, false);
   actions = b.push_button(
      actions,
      "velacord-yours-install-url",
      "Install from link",
      BtnVariant::Primary,
      BtnSize::Small,
      Action::OpenInstallUrl,
   );
   actions = b.push_button(
      actions,
      "velacord-yours-install-file",
      "Install from file",
      BtnVariant::Secondary,
      BtnSize::Small,
      Action::InstallFromFile,
   );
   actions = b.push_button(
      actions,
      "velacord-yours-folder",
      "Open plugins folder",
      BtnVariant::Secondary,
      BtnSize::Small,
      Action::OpenPluginsFolder,
   );
   message = b.push_div(message, actions);
   b.push_div(body, message)
}

pub(super) fn open_folder() {
   let Some(dir) = phoenix_runtime::state().map(phoenix_runtime::State::plugins_dir) else {
      return;
   };
   std::thread::spawn(move || crate::gpui_theme::open_dir(&dir));
}

fn toolbar_actions(b: &Builder) -> RawDiv {
   let mut actions = b.wrap_row(6.0);
   let buttons = [
      (
         "velacord-toolbar-install-url",
         "Install from link",
         "Paste a link to a plugin file and install it",
         BtnVariant::Primary,
         Action::OpenInstallUrl,
      ),
      (
         "velacord-toolbar-install-file",
         "Install from file",
         "Pick a .wasm plugin file from your computer",
         BtnVariant::Secondary,
         Action::InstallFromFile,
      ),
      (
         "velacord-plugins-folder",
         "Open plugins folder",
         "Your own plugins live here, only on this computer",
         BtnVariant::Secondary,
         Action::OpenPluginsFolder,
      ),
      (
         "velacord-bulk-enable",
         "Turn all on",
         "Turn on every plugin that works here",
         BtnVariant::Secondary,
         Action::SetAllPlugins(true),
      ),
      (
         "velacord-bulk-disable",
         "Turn all off",
         "Turn off every plugin",
         BtnVariant::Secondary,
         Action::SetAllPlugins(false),
      ),
   ];
   for (id, label, tip, variant, action) in buttons {
      actions = b.push_tip_button(actions, id, label, tip, variant, BtnSize::Small, action);
   }
   actions
}

const BROKEN: [f32; 4] = [0.0, 0.85, 0.68, 1.0];
const FRESH: [f32; 4] = [0.0, 0.84, 0.62, 1.0];

fn card(b: &Builder, plugin: &PluginInfo, facts: &Facts) -> RawDiv {
   let mut text = b.v_stack(6.0);
   let mut title = b.h_row(8.0, false);
   if let Some(name) = b.text_line_weighted(
      &phoenix_runtime::display::display_name(&plugin.name),
      b.theme.text,
      15.0,
      Some(600.0),
   ) {
      title = b.push_div(title, name);
   }
   if facts.new
      && let Some(chip) = b.chip("New", FRESH, 0.16)
   {
      title = b.push_div(title, chip);
   }
   text = b.push_div(text, title);

   let mut byline = Vec::new();
   if let Some(version) = plugin
      .header
      .version
      .as_deref()
      .filter(|version| !version.is_empty())
   {
      byline.push(format!("v{version}"));
   }
   byline.push(author_line(plugin.header.author.as_deref()));
   if let Some(line) = b.text_line(&byline.join(" · "), b.theme.muted, 12.0) {
      text = b.push_div(text, line);
   }
   let desc = plugin
      .header
      .description
      .as_deref()
      .filter(|desc| !desc.is_empty())
      .unwrap_or("No description yet.");
   if let Some(line) = b.text_line(desc, b.theme.muted, 13.0) {
      text = b.push_div(text, line);
   }

   let mut badges = b.wrap_row(6.0);
   let mut any = false;
   let mut push = |badges: RawDiv, chip: Option<RawDiv>| {
      match chip {
         Some(chip) => {
            any = true;
            b.push_div(badges, chip)
         },
         None => badges,
      }
   };
   if let Some(problem) = &facts.problem {
      badges = push(badges, b.chip(problem, BROKEN, 0.14));
   } else {
      badges = push(
         badges,
         b.compat_badge(DesktopCompat::of(&plugin.name, &plugin.header.platform)),
      );
   }
   if facts.restart {
      badges = push(badges, b.chip("Restart to apply", b.theme.accent, 0.16));
   } else if plugin.header.restart {
      badges = push(badges, b.chip("Needs a restart", b.theme.muted, 0.12));
   }
   if plugin.header.default_off {
      badges = push(badges, b.chip("Off by default", b.theme.muted, 0.12));
   }
   if facts.yours {
      badges = push(badges, b.chip("Your plugin", b.theme.accent, 0.12));
   }
   if any {
      text = b.push_div(text, badges);
   }

   let mut controls = b.h_row(8.0, false);
   let (svg, fallback) = if plugin.settings.is_empty() {
      (INFO_SVG, "i")
   } else {
      (GEAR_SVG, "\u{2699}")
   };
   if let Some(icon) = b.icon_button(svg, fallback, Action::OpenPlugin(plugin.name.clone())) {
      controls = b.push_div(controls, icon);
   }
   if plugin.state.supported() {
      controls = b.push_div(
         controls,
         b.switch_row(
            &format!("velacord-plugin-{}", plugin.name),
            "",
            None,
            plugin.state.is_on(),
            Action::TogglePlugin(plugin.name.clone()),
         ),
      );
   }
   frame(b, text, controls)
}

pub(super) fn author_line(author: Option<&str>) -> String {
   if super::people::by_team(author) {
      format!("By the {}", super::people::TEAM_NAME)
   } else {
      format!("By {}", author.unwrap_or_default().trim())
   }
}

pub(super) fn card_text(b: &Builder, name: &str, desc: &str, badge: Option<RawDiv>) -> RawDiv {
   let mut text = b.v_stack(6.0);
   match (
      b.text_line_weighted(
         &phoenix_runtime::display::display_name(name),
         b.theme.text,
         15.0,
         Some(600.0),
      ),
      b.text_line(desc, b.theme.muted, 13.0),
   ) {
      (Some(title), Some(line)) => {
         text = b.push_div(text, title);
         text = b.push_div(text, line);
      },
      _ => {
         text = b.push_div(
            text,
            b.text_block(&phoenix_runtime::display::display_name(name), desc),
         )
      },
   }
   match badge {
      Some(badge) => b.push_div(text, badge),
      None => text,
   }
}

pub(super) fn grid(b: &Builder, title: &str, cards: Vec<RawDiv>, empty: &str) -> RawDiv {
   let total = cards.len();
   grid_counted(b, title, total, cards, empty)
}

pub(super) fn grid_counted(
   b: &Builder,
   title: &str,
   total: usize,
   cards: Vec<RawDiv>,
   empty: &str,
) -> RawDiv {
   const ALIGN_STRETCH: u8 = 6;
   let mut body = b.v_stack(10.0);
   if let Some(label) = b.text_line_weighted(
      &format!("{title} ({total})"),
      b.theme.text,
      16.0,
      Some(600.0),
   ) {
      body = b.push_div(body, label);
   }
   if cards.is_empty() {
      let mut message = b.card(8.0, 16.0, 8.0, 0.18);
      message = b.push_div(message, b.text_block("Nothing here", empty));
      return b.push_div(body, message);
   }
   let mut rows = b.v_stack(12.0);
   let mut cards = cards.into_iter();
   while let Some(first) = cards.next() {
      let mut row = b.h_row(12.0, false);
      b.style_div(&mut row, |s| s.set(s.at.align_items, ALIGN_STRETCH));
      row = b.push_div(row, first);
      if let Some(second) = cards.next() {
         row = b.push_div(row, second);
      } else {
         let mut spacer = b.raw_div();
         b.style_div(&mut spacer, |s| {
            s.length(s.at.size[0], fraction(0.5));
            s.float(s.at.flex_shrink, 0.0);
         });
         row = b.push_div(row, spacer);
      }
      rows = b.push_div(rows, row);
   }
   b.push_div(body, rows)
}

pub(super) fn frame(b: &Builder, body: RawDiv, controls: RawDiv) -> RawDiv {
   const ALIGN_START: u8 = 2;
   const JUSTIFY_SPACE_BETWEEN: u8 = 6;
   let mut card = chain(b.sym.div_flex, b.raw_div());
   b.style_div(&mut card, |s| {
      s.lengths(&s.at.gap, gpui_px(12.0));
      s.set(s.at.align_items, ALIGN_START);
      s.set(s.at.justify_content, JUSTIFY_SPACE_BETWEEN);
      s.lengths(&s.at.border_widths, gpui_px(1.0));
      s.lengths(&s.at.corner_radii, gpui_px(10.0));
      s.lengths(&s.at.padding, gpui_px(14.0));
      s.hsla(s.at.border_color, Theme::alpha(b.theme.border, 0.24));
      s.solid_background(Theme::alpha(b.theme.text, 0.03));
      s.length(s.at.size[0], fraction(0.5));
      s.length(s.at.min_size[0], gpui_px(0.0));
   });
   let mut body = body;
   b.style_div(&mut body, |s| {
      s.length(s.at.min_size[0], gpui_px(0.0));
      s.float(s.at.flex_shrink, 1.0);
   });
   card = b.push_div(card, body);
   let mut controls = controls;
   b.style_div(&mut controls, |s| s.float(s.at.flex_shrink, 0.0));
   b.push_div(card, controls)
}
