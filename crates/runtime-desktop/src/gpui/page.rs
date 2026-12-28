use phoenix_runtime::{
   PluginInfo,
   update,
};

use super::{
   RELEASE,
   actions::{
      Click,
      click,
      click_apart,
   },
   catalog,
   chrome::{
      Button,
      Card,
      Hsla,
      Ui,
   },
   commands,
   general,
   plugins::{
      self,
      Context,
   },
   raw::{
      RawAnyElement,
      RawDiv,
      W_FULL,
      argb_to_hsla,
      gpui_px,
   },
   style::{
      ALIGN_CENTER,
      JUSTIFY_END,
   },
   themes,
   view::{
      self,
      Tab,
   },
   words,
};
use crate::{
   health,
   modal::{
      self,
      PageField,
   },
   safe_mode,
   settings,
};

const CONTENT_WIDTH: f32 = 920.0;

pub(super) fn render(ui: &Ui, all: &[PluginInfo], place: *mut RawAnyElement, at: Click) {
   let context = Context::gather(all);
   let mut column = ui
      .stack(14.0)
      .styled(|s| {
         s.wide(W_FULL);
         s.length(s.at.max_size[0], gpui_px(CONTENT_WIDTH));
      })
      .with(hero(ui, all, &context));
   if !settings::has_sidebar_pages() {
      column = column.with(tabs(ui)).with(ui.divider());
   }
   let search = || modal::search_field(at.app, at.window);
   let column = match view::now().tab {
      Tab::General => general::draw(ui, column),
      Tab::Plugins => plugins::draw(ui, column, all, search(), &context),
      Tab::Themes => themes::draw(ui, column),
      Tab::Catalog => catalog::draw(ui, column, all, search()),
      Tab::Updater => column.with(general::updates(ui)),
   };
   let page = ui.stack(0.0).styled(|s| {
      s.wide(W_FULL);
      s.set(s.at.flex.align, ALIGN_CENTER);
   });
   unsafe { ui.kit.finish(page.with(column), place) };
}

fn tabs(ui: &Ui) -> RawDiv {
   let current = view::now().tab;
   let tabs = Tab::ALL.into_iter().filter(|tab| tab.shown());
   let buttons = tabs.map(|tab| {
      Button::small(tab.id(), tab.title(), click(move || view::select_tab(tab)))
         .primary_if(tab == current)
   });
   ui.buttons(ui.row(8.0), buttons)
}

fn logo(ui: &Ui, size: f32) -> RawDiv {
   crate::brand::mark(size).unwrap_or_else(|| drawn_logo(ui, size))
}

fn drawn_logo(ui: &Ui, size: f32) -> RawDiv {
   const EDGE: u32 = 0xFF7C_5CF6;
   const TILE: u32 = 0xFF1C_1936;
   const LETTER: u32 = 0xFFB7_9CFF;
   let tile = ui.row(0.0).styled(|s| {
      s.size([gpui_px(size); 2]);
      s.round(size * 0.27);
      s.lengths(&s.at.border.widths, gpui_px(1.5));
      s.hsla(s.at.border.color, argb_to_hsla(EDGE));
      s.set(s.at.flex.justify, JUSTIFY_END);
      s.solid_background(argb_to_hsla(TILE));
   });
   tile.with_all(ui.line("V", argb_to_hsla(LETTER), size * 0.55, Some(800.0)))
}

fn hero(ui: &Ui, all: &[PluginInfo], context: &Context) -> RawDiv {
   let brand = ui.row(14.0).with(logo(ui, 48.0)).with(ui.titled(
      ("Velacord", 24.0),
      (&summary(all), ui.colors.muted, 14.0),
      4.0,
   ));
   let buttons = ui.buttons(ui.row(8.0), [
      Button::medium(
         "velacord-header-reload",
         "Reload all",
         click(phoenix_runtime::reload_all),
      ),
      Button::medium(
         "velacord-header-devtools",
         "DevTools",
         click(phoenix_ui_desktop::open_devtools),
      ),
   ]);
   let hero = ui
      .card(&Card {
         gap:   10.0,
         pad:   18.0,
         round: 12.0,
         line:  0.24,
      })
      .with(ui.spread_row(16.0).with(brand).with(buttons));
   hero.with_all(news(ui, context))
}

fn summary(all: &[PluginInfo]) -> String {
   let build = update::VERSION.get(..10).unwrap_or(update::VERSION);
   let plugins = match all.len() {
      0 => "No plugins installed yet".to_owned(),
      total => {
         let on = all.iter().filter(|plugin| plugin.state.is_on()).count();
         format!("{on} of {total} plugins on")
      },
   };
   format!("v{RELEASE} Beta · Build {build} · {plugins}")
}

struct News {
   text:    String,
   color:   Hsla,
   alpha:   f32,
   restart: bool,
}

impl News {
   fn new(text: impl Into<String>, color: Hsla, alpha: f32) -> Self {
      Self {
         text: text.into(),
         color,
         alpha,
         restart: false,
      }
   }

   fn loud(text: impl Into<String>, color: Hsla) -> Self {
      Self::new(text, color, 0.16)
   }

   fn quiet(ui: &Ui, text: impl Into<String>) -> Self {
      Self::new(text, ui.colors.muted, 0.12)
   }
}

fn missing_extras(ui: &Ui) -> Option<News> {
   let text = match health::snapshot().feature_failures().len() {
      0 => return None,
      1 => "1 extra not available in this Discord version".to_owned(),
      many => format!("{many} extras not available in this Discord version"),
   };
   Some(News::quiet(ui, text))
}

fn new_plugins(ui: &Ui, count: usize) -> Option<News> {
   let new = || words::plural(count, "new plugin", "new plugins");
   (count > 0).then(|| News::loud(format!("{} since your last visit", new()), ui.colors.good))
}

fn waiting_plugins(ui: &Ui, count: usize) -> Option<News> {
   if count == 0 {
      return None;
   }
   if update::busy() {
      let text = "Updating plugins, restart when it's done";
      return Some(News::quiet(ui, text));
   }
   let plugins = words::plural(count, "plugin", "plugins");
   let text = format!("Restart Discord to finish changes to {plugins}");
   Some(News {
      restart: true,
      ..News::loud(text, ui.colors.accent)
   })
}

fn paused(ui: &Ui) -> Option<News> {
   safe_mode::reason()?;
   let text = if safe_mode::features_off() {
      "Paused: Discord crashed twice"
   } else {
      "Safe mode: plugins off"
   };
   Some(News::loud(text, ui.colors.bad))
}

fn waiting_update(ui: &Ui) -> Option<News> {
   let found = update::found().filter(|_| !update::test_build())?;
   let text = if crate::update_is_staged(&found) {
      "Restart to apply"
   } else {
      "Update available"
   };
   Some(News::loud(text, ui.colors.good))
}

fn news(ui: &Ui, context: &Context) -> Option<RawDiv> {
   let all = [
      missing_extras(ui),
      new_plugins(ui, context.new.len()),
      waiting_plugins(ui, context.restart_pending()),
      paused(ui),
      waiting_update(ui),
   ];
   let mut row = None;
   for news in all.into_iter().flatten() {
      let Some(chip) = ui.chip(&news.text, news.color, news.alpha) else {
         continue;
      };
      let drawn = row.unwrap_or_else(|| ui.wrapping_row(8.0)).with(chip);
      let restart = news.restart.then(|| {
         let run = click_apart(commands::restart_discord);
         Button::small("velacord-header-restart", "Restart now", run).primary()
      });
      row = Some(ui.buttons(drawn, restart));
   }
   row
}

pub(super) fn search_bar(ui: &Ui, field: Option<PageField>) -> (RawDiv, String) {
   let bar = ui.card(&Card {
      gap:   10.0,
      pad:   12.0,
      round: 10.0,
      line:  0.22,
   });
   let Some(PageField { element, text }) = field else {
      return (bar, String::new());
   };
   match ui.kit.div().styled(|s| s.wide(W_FULL)).holding(element) {
      Some(field) => (bar.with(field), text),
      None => (bar, String::new()),
   }
}
