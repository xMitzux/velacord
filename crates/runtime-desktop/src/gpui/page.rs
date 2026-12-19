use std::{
   collections::HashSet,
   ffi::c_void,
};

use phoenix_runtime::{
   PluginInfo,
   update,
};

use super::{
   Action,
   BtnSize,
   BtnVariant,
   Builder,
   RELEASE,
   RawAnyElement,
   RawDiv,
   SELECT_FN_VTBL,
   Tab,
   UiState,
   W_FULL,
   catalog,
   chrome,
   general,
   gpui_px,
   native_select,
   plugins,
   register_action,
   themes,
   words,
};
use crate::modal::PageField;

pub(super) fn render(
   b: &Builder,
   ui: &UiState,
   all: &[PluginInfo],
   sret: *mut RawAnyElement,
   window: *mut c_void,
   app: *mut c_void,
) {
   const ALIGN_CENTER: u8 = 4;
   let mut page = b.v_stack(0.0);
   b.style_div(&mut page, |s| {
      s.length(s.at.size[0], W_FULL);
      s.set(s.at.align_items, ALIGN_CENTER);
   });
   let mut column = b.v_stack(14.0);
   b.style_div(&mut column, |s| {
      s.length(s.at.size[0], W_FULL);
      s.length(s.at.max_size[0], gpui_px(chrome::CONTENT_WIDTH));
   });

   let ctx = plugins::Context::gather(all);
   column = b.push_div(column, hero(b, all, &ctx));
   if !crate::settings::has_sidebar_pages() {
      column = b.push_div(column, tabs(b, ui));
      column = b.push_div(column, b.divider());
   }

   column = match ui.tab {
      Tab::Plugins => {
         let search = crate::modal::search_field(app, window);
         plugins::render_tab(b, column, all, ui, search, &ctx)
      },
      Tab::Catalog => {
         let search = crate::modal::search_field(app, window);
         let installed: HashSet<String> = all.iter().map(|plugin| plugin.name.clone()).collect();
         catalog::render_tab(b, column, &installed, ui, search)
      },
      Tab::Themes => themes::render_tab(b, column),
      Tab::General => general::render_tab(b, column),
      Tab::Updater => b.push_div(column, general::updater_card(b)),
   };

   page = b.push_div(page, column);
   b.write_any(page, sret);
}

pub(super) fn logo(b: &Builder, size: f32) -> RawDiv {
   crate::brand::mark(size).unwrap_or_else(|| drawn_logo(b, size))
}

fn drawn_logo(b: &Builder, size: f32) -> RawDiv {
   const ALIGN_CENTER: u8 = 4;
   const JUSTIFY_CENTER: u8 = 3;
   let edge = super::argb_to_hsla(0xFF7C_5CF6);
   let tile = super::argb_to_hsla(0xFF1C_1936);
   let violet = super::argb_to_hsla(0xFFB7_9CFF);
   let mut badge = b.h_row(0.0, false);
   b.style_div(&mut badge, |s| {
      s.length(s.at.size[0], gpui_px(size));
      s.length(s.at.size[1], gpui_px(size));
      s.lengths(&s.at.corner_radii, gpui_px(size * 0.27));
      s.lengths(&s.at.border_widths, gpui_px(1.5));
      s.hsla(s.at.border_color, edge);
      s.set(s.at.align_items, ALIGN_CENTER);
      s.set(s.at.justify_content, JUSTIFY_CENTER);
      s.solid_background(tile);
   });
   if let Some(mark) = b.text_line_weighted("V", violet, size * 0.55, Some(800.0)) {
      badge = b.push_div(badge, mark);
   }
   badge
}

fn hero(b: &Builder, all: &[PluginInfo], ctx: &plugins::Context) -> RawDiv {
   let total = all.len();
   let enabled = all.iter().filter(|plugin| plugin.state.is_on()).count();
   let build = phoenix_runtime::update::VERSION.get(..10).unwrap_or(phoenix_runtime::update::VERSION);
   let counts = if total == 0 {
      format!("v{RELEASE} Beta · Build {build} · No plugins installed yet")
   } else {
      format!("v{RELEASE} Beta · Build {build} · {enabled} of {total} plugins on")
   };

   let mut hero = b.card(10.0, 18.0, 12.0, 0.24);
   let mut top = b.h_row(16.0, true);
   let mut names = b.v_stack(4.0);
   match (
      b.text_line_weighted("Velacord", b.theme.text, 24.0, Some(600.0)),
      b.text_line(&counts, b.theme.muted, 14.0),
   ) {
      (Some(title), Some(sub)) => {
         names = b.push_div(names, title);
         names = b.push_div(names, sub);
      },
      _ => names = b.push_div(names, b.text_block("Velacord", &counts)),
   }
   let mut brand = b.h_row(14.0, false);
   brand = b.push_div(brand, logo(b, 48.0));
   brand = b.push_div(brand, names);
   top = b.push_div(top, brand);

   let mut actions = b.h_row(8.0, false);
   actions = b.push_button(
      actions,
      "velacord-header-reload",
      "Reload all",
      BtnVariant::Secondary,
      BtnSize::Medium,
      Action::ReloadAll,
   );
   actions = b.push_button(
      actions,
      "velacord-header-devtools",
      "DevTools",
      BtnVariant::Secondary,
      BtnSize::Medium,
      Action::OpenDevTools,
   );
   top = b.push_div(top, actions);
   hero = b.push_div(hero, top);

   let mut chips = b.wrap_row(8.0);
   let mut shown = false;
   let failed = crate::health::snapshot().feature_failures().len();
   if failed > 0 {
      let label = if failed == 1 {
         "1 extra not available in this Discord version".to_owned()
      } else {
         format!("{failed} extras not available in this Discord version")
      };
      if let Some(chip) = b.chip(&label, b.theme.muted, 0.12) {
         chips = b.push_div(chips, chip);
         shown = true;
      }
   }
   let fresh = ctx.new.len();
   if fresh > 0
      && let Some(chip) = b.chip(
         &format!("{} since your last visit", words::plural(fresh, "new plugin", "new plugins")),
         b.theme.positive,
         0.16,
      )
   {
      chips = b.push_div(chips, chip);
      shown = true;
   }
   let waiting = ctx.restart_pending();
   if waiting > 0 && phoenix_runtime::update::busy() {
      if let Some(chip) = b.chip("Updating plugins, restart when it's done", b.theme.muted, 0.12) {
         chips = b.push_div(chips, chip);
         shown = true;
      }
   } else if waiting > 0 {
      let label = format!(
         "Restart Discord to finish changes to {}",
         words::plural(waiting, "plugin", "plugins")
      );
      if let Some(chip) = b.chip(&label, b.theme.accent, 0.16) {
         chips = b.push_div(chips, chip);
         chips = b.push_button(
            chips,
            "velacord-header-restart",
            "Restart now",
            BtnVariant::Primary,
            BtnSize::Small,
            Action::RestartDiscord,
         );
         shown = true;
      }
   }
   if crate::safe_mode::reason().is_some()
      && let Some(chip) = b.chip(
         if crate::safe_mode::features_off() {
            "Paused: Discord crashed twice"
         } else {
            "Safe mode: plugins off"
         },
         b.theme.danger,
         0.16,
      )
   {
      chips = b.push_div(chips, chip);
      shown = true;
   }
   if let Some(found) = update::found()
      && !update::test_build()
      && let Some(chip) = b.chip(
         if crate::update_is_staged(&found) {
            "Restart to apply"
         } else {
            "Update available"
         },
         b.theme.positive,
         0.16,
      )
   {
      chips = b.push_div(chips, chip);
      shown = true;
   }
   if !shown {
      return hero;
   }
   b.push_div(hero, chips)
}

fn tabs(b: &Builder, ui: &UiState) -> RawDiv {
   let mut bar = b.h_row(8.0, false);
   for tab in Tab::ALL.into_iter().filter(|tab| tab.shown()) {
      let variant = if ui.tab == tab {
         BtnVariant::Primary
      } else {
         BtnVariant::Secondary
      };
      bar = b.push_button(
         bar,
         tab.id(),
         tab.title(),
         variant,
         BtnSize::Small,
         Action::SetTab(tab),
      );
   }
   bar
}

pub(super) struct Dropdown {
   pub(super) label:   &'static str,
   pub(super) open:    bool,
   pub(super) toggle:  Action,
   pub(super) options: Vec<(&'static str, bool, Action)>,
}

pub(super) fn toolbar(
   b: &Builder,
   root: RawDiv,
   search: Option<PageField>,
   dropdown: &Dropdown,
   actions: RawDiv,
) -> (RawDiv, String) {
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

   let mut row = b.h_row(10.0, true);
   let mut native = false;
   let names: Vec<&str> = dropdown.options.iter().map(|&(label, ..)| label).collect();
   let chosen = dropdown.options.iter().position(|&(_, chosen, _)| chosen);
   let choose = register_action(Action::Choose(
      dropdown
         .options
         .iter()
         .map(|(.., action)| action.clone())
         .collect(),
   ));
   let id = match dropdown.toggle {
      Action::ToggleCatalogFilterMenu => "velacord-catalog-filter",
      _ => "velacord-plugin-filter",
   };
   if b.sym.div_push_any.is_some()
      && let Some(mut select) = native_select(id, &names, chosen, &raw const SELECT_FN_VTBL, choose)
   {
      let mut wrap = b.raw_div();
      b.style_div(&mut wrap, |s| s.length(s.at.size[0], gpui_px(190.0)));
      if b.push_any(&mut wrap, &mut select) {
         row = b.push_div(row, wrap);
         native = true;
      }
   }
   let menu = if native {
      None
   } else {
      let labels: Vec<(&str, bool)> = dropdown
         .options
         .iter()
         .map(|&(label, chosen, _)| (label, chosen))
         .collect();
      let (mut picker, picker_menu) =
         b.dropdown(dropdown.label, dropdown.open, &labels, false, |div, at| {
            let action = at.map_or_else(
               || dropdown.toggle.clone(),
               |at| dropdown.options[at].2.clone(),
            );
            b.clickable(div, action)
         });
      b.style_div(&mut picker, |s| s.length(s.at.size[0], gpui_px(190.0)));
      row = b.push_div(row, picker);
      picker_menu
   };
   row = b.push_div(row, actions);
   bar = b.push_div(bar, row);

   if let Some(mut menu) = menu {
      b.style_div(&mut menu, |s| s.length(s.at.size[0], gpui_px(190.0)));
      bar = b.push_div(bar, menu);
   }
   (b.push_div(root, bar), query)
}
