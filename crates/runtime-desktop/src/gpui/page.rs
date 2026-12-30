use phoenix_runtime::{
   PluginFacts,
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
      BareBox,
      FULL_WIDTH,
      RawElement,
      argb_as_hsla,
      gpui_px,
   },
   style::{
      CENTERED_ITEMS,
      END_PACKED,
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
      FieldOnPage,
   },
   safe_mode,
   settings,
   whats_new,
};

const WIDTH_FOR_CONTENT: f32 = 920.0;

pub(super) fn render(ui: &Ui, all: &[PluginFacts], place: *mut RawElement, at: Click) {
   let context = Context::gather(all);
   let mut column = ui
      .stack(14.0)
      .styled(|s| {
         s.wide(FULL_WIDTH);
         s.length(s.at.max_size[0], gpui_px(WIDTH_FOR_CONTENT));
      })
      .with(hero(ui, all, &context));
   if !settings::has_own_pages() {
      column = column.with(tabs(ui)).with(ui.divider());
   }
   let search = || modal::field_to_search(at.app, at.window);
   let column = match view::now().tab {
      Tab::General => general::draw(ui, column),
      Tab::Plugins => plugins::draw(ui, column, all, search(), &context),
      Tab::Themes => themes::draw(ui, column),
      Tab::Catalog => catalog::draw(ui, column, all, search()),
      Tab::Updater => column.with(general::updates(ui)),
   };
   let page = ui.stack(0.0).styled(|s| {
      s.wide(FULL_WIDTH);
      s.set(s.at.flex.align, CENTERED_ITEMS);
   });
   unsafe { ui.kit.finish(page.with(column), place) };
}

fn tabs(ui: &Ui) -> BareBox {
   let current = view::now().tab;
   let tabs = Tab::all().filter(|tab| tab.shown());
   let buttons = tabs.map(|tab| {
      Button::small(tab.id(), tab.title(), click(move || view::choose_tab(tab)))
         .primary_if(tab == current)
   });
   ui.buttons(ui.row(8.0), buttons)
}

fn logo(ui: &Ui, size: f32) -> BareBox {
   crate::brand::mark(size).unwrap_or_else(|| drawn_logo(ui, size))
}

fn drawn_logo(ui: &Ui, size: f32) -> BareBox {
   const EDGE: u32 = 0xFF7C_5CF6;
   const TILE: u32 = 0xFF1C_1936;
   const LETTER: u32 = 0xFFB7_9CFF;
   let tile = ui.row(0.0).styled(|s| {
      s.size([gpui_px(size); 2]);
      s.round(size * 0.27);
      s.lengths(&s.at.border.widths, gpui_px(1.5));
      s.hsla(s.at.border.color, argb_as_hsla(EDGE));
      s.set(s.at.flex.justify, END_PACKED);
      s.plain_ground(argb_as_hsla(TILE));
   });
   tile.with_all(ui.line("V", argb_as_hsla(LETTER), size * 0.55, Some(800.0)))
}

fn hero(ui: &Ui, all: &[PluginFacts], context: &Context) -> BareBox {
   let brand = ui.row(14.0).with(logo(ui, 48.0)).with(ui.titled(
      ("Velacord", 24.0),
      (&summary(all), ui.colors.muted, 14.0),
      4.0,
   ));
   let buttons = ui.buttons(ui.row(8.0), [
      Button::medium(
         "velacord-header-reload",
         "Reload all",
         click(phoenix_runtime::load_all_again),
      ),
      Button::medium(
         "velacord-header-devtools",
         "DevTools",
         click(phoenix_ui_desktop::bring_up_devtools),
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

fn summary(all: &[PluginFacts]) -> String {
   let build = update::VERSION.get(..10).unwrap_or(update::VERSION);
   let plugins = match all.len() {
      0 => "You have no plugins yet".to_owned(),
      total => {
         let on = all.iter().filter(|plugin| plugin.state.is_on()).count();
         format!("{on} plugins on, {total} in all")
      },
   };
   format!("v{RELEASE} Beta · Build {build} · {plugins}")
}

struct News {
   text:   String,
   color:  Hsla,
   alpha:  f32,
   button: Option<Button<'static>>,
}

impl News {
   fn new(text: impl Into<String>, color: Hsla, alpha: f32) -> Self {
      Self {
         text: text.into(),
         color,
         alpha,
         button: None,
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
   let text = match health::snapshot().broken_features().len() {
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
   let restart = click_apart(commands::restart_discord);
   let restart = Button::small("velacord-header-restart", "Restart now", restart).primary();
   Some(News {
      button: Some(restart),
      ..News::loud(text, ui.colors.accent)
   })
}

fn paused(ui: &Ui) -> Option<News> {
   safe_mode::reason()?;
   let text = if safe_mode::features_off() {
      "Paused: Discord crashed twice"
   } else {
      "Plugins are off in safe mode"
   };
   Some(News::loud(text, ui.colors.bad))
}

fn waiting_update(ui: &Ui) -> Option<News> {
   let found = update::found().filter(|_| !update::test_build())?;
   let text = if crate::waits_for_restart(&found) {
      "Needs a restart"
   } else {
      "Update available"
   };
   Some(News::loud(text, ui.colors.good))
}

fn applied_update(ui: &Ui) -> Option<News> {
   if !whats_new::is_unread() {
      return None;
   }
   let open = click_apart(whats_new::open);
   Some(News {
      button: Some(Button::small(
         "velacord-header-whats-new",
         "What's new",
         open,
      )),
      ..News::loud(format!("Updated to {RELEASE}"), ui.colors.good)
   })
}

fn news(ui: &Ui, context: &Context) -> Option<BareBox> {
   let all = [
      applied_update(ui),
      missing_extras(ui),
      new_plugins(ui, context.new.len()),
      waiting_plugins(ui, context.awaiting_restart()),
      paused(ui),
      waiting_update(ui),
   ];
   let mut row = None;
   for news in all.into_iter().flatten() {
      let Some(chip) = ui.chip(&news.text, news.color, news.alpha) else {
         continue;
      };
      let drawn = row.unwrap_or_else(|| ui.wrapping_row(8.0)).with(chip);
      row = Some(ui.buttons(drawn, news.button));
   }
   row
}

pub(super) fn field_above(ui: &Ui, field: Option<FieldOnPage>) -> (BareBox, String) {
   let bar = ui.card(&Card {
      gap:   10.0,
      pad:   12.0,
      round: 10.0,
      line:  0.22,
   });
   let Some(FieldOnPage { element, text }) = field else {
      return (bar, String::new());
   };
   match ui.kit.div().styled(|s| s.wide(FULL_WIDTH)).holding(element) {
      Some(field) => (bar.with(field), text),
      None => (bar, String::new()),
   }
}
