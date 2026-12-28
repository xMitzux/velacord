use std::{
   collections::{
      BTreeSet,
      HashSet,
   },
   sync::{
      Arc,
      LazyLock,
      Mutex,
   },
};

use phoenix_runtime::{
   PluginInfo,
   display::display_name,
   repos::{
      self,
      Sources,
   },
   update::{
      self,
      Catalog,
   },
};

use super::{
   actions::{
      OnClick,
      click,
      click_apart,
   },
   catalog::Support,
   chrome::{
      Button,
      Card,
      Choice,
      Hsla,
      Ui,
      faded,
   },
   commands,
   hosted,
   page::search_bar,
   people,
   plugin_page,
   raw::{
      RawDiv,
      W_FULL,
      fraction,
      gpui_px,
   },
   seen,
   style::{
      ALIGN_START,
      ALIGN_STRETCH,
      JUSTIFY_BETWEEN,
   },
   view,
   words,
};
use crate::{
   modal::{
      self,
      PageField,
   },
   switches::locked,
};

pub(super) const GEAR: (&str, &str) = (
   "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path fill-rule=\"evenodd\" \
    d=\"M19.90 9.81 L22.64 10.17 L22.64 13.83 L19.90 14.19 L19.13 16.04 L20.82 18.23 L18.23 20.82 \
    L16.04 19.13 L14.19 19.90 L13.83 22.64 L10.17 22.64 L9.81 19.90 L7.96 19.13 L5.77 20.82 L3.18 \
    18.23 L4.87 16.04 L4.10 14.19 L1.36 13.83 L1.36 10.17 L4.10 9.81 L4.87 7.96 L3.18 5.77 L5.77 \
    3.18 L7.96 4.87 L9.81 4.10 L10.17 1.36 L13.83 1.36 L14.19 4.10 L16.04 4.87 L18.23 3.18 L20.82 \
    5.77 L19.13 7.96Z M12 8.6 A3.4 3.4 0 1 0 12 15.4 A3.4 3.4 0 1 0 12 8.6Z\"/></svg>",
   "\u{2699}",
);

const INFO: (&str, &str) = (
   "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path fill-rule=\"evenodd\" \
    d=\"M12 2 A10 10 0 1 0 12 22 A10 10 0 1 0 12 2Z M12 3.8 A8.2 8.2 0 1 1 12 20.2 A8.2 8.2 0 1 1 \
    12 3.8Z M10.9 10.5 H13.1 V17 H10.9Z M12 6.4 A1.35 1.35 0 1 0 12 9.1 A1.35 1.35 0 1 0 12 \
    6.4Z\"/></svg>",
   "i",
);

const PER_STEP: usize = 40;
const BROKEN: Hsla = [0.0, 0.85, 0.68, 1.0];
const FRESH: Hsla = [0.0, 0.84, 0.62, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PluginFilter {
   All,
   Enabled,
   Disabled,
   Unavailable,
   New,
   Yours,
}

impl PluginFilter {
   const ALL: [Self; 6] = [
      Self::All,
      Self::Enabled,
      Self::Disabled,
      Self::Unavailable,
      Self::New,
      Self::Yours,
   ];

   const fn label(self) -> &'static str {
      match self {
         Self::All => "All",
         Self::Enabled => "On",
         Self::Disabled => "Off",
         Self::Unavailable => "Can't run",
         Self::New => "New",
         Self::Yours => "Mine",
      }
   }

   const fn stays_when_empty(self) -> bool {
      !matches!(self, Self::Unavailable | Self::New)
   }

   const fn keeps(self, plugin: &PluginInfo, facts: &Facts) -> bool {
      match self {
         Self::All => true,
         Self::Enabled => plugin.state.is_on(),
         Self::Disabled => !plugin.state.is_on(),
         Self::Unavailable => facts.problem.is_some(),
         Self::New => facts.new,
         Self::Yours => facts.yours,
      }
   }
}

pub(super) struct Facts {
   pub(super) new:     bool,
   pub(super) yours:   bool,
   pub(super) problem: Option<String>,
   pub(super) restart: bool,
}

fn ships_with_velacord(name: &str) -> bool {
   const MANIFEST: &str = include_str!("../../../../plugins/Cargo.toml");
   const NOT_SHIPPED: [&str; 2] = ["example", "canary"];
   static SHIPPED: LazyLock<HashSet<&str>> = LazyLock::new(|| {
      let members = MANIFEST
         .split_once("members")
         .map_or("", |(_, members)| members);
      let members = members.split(']').next().unwrap_or_default();
      members
         .split('"')
         .skip(1)
         .step_by(2)
         .filter(|member| !member.is_empty() && !NOT_SHIPPED.contains(member))
         .collect()
   });
   SHIPPED.contains(name)
}

pub(super) struct Context {
   pub(super) new: BTreeSet<String>,
   official:       HashSet<String>,
   sources:        Sources,
   restart:        Vec<String>,
}

impl Context {
   pub(super) fn gather(all: &[PluginInfo]) -> Self {
      let listed = match update::catalog() {
         Catalog::Loaded(listed) => listed,
         Catalog::Loading | Catalog::Failed(_) => Vec::new(),
         Catalog::Unfetched => {
            update::fetch_catalog();
            Vec::new()
         },
      };
      let official = listed.into_iter().filter(|item| item.repo.is_none());
      Self {
         new:      seen::new_plugins(all),
         official: official.map(|item| item.name).collect(),
         sources:  repos::sources(),
         restart:  phoenix_runtime::restart_pending(),
      }
   }

   pub(super) const fn restart_pending(&self) -> usize {
      self.restart.len()
   }

   pub(super) fn facts(&self, plugin: &PluginInfo) -> Facts {
      let name = &plugin.name;
      let known = self.official.contains(name) || ships_with_velacord(name);
      let official = known && !self.sources.contains_key(name);
      Facts {
         new:     self.new.contains(name),
         yours:   !official && !phoenix_runtime::ships(name),
         problem: problem(plugin),
         restart: self.restart.contains(name),
      }
   }
}

fn problem(plugin: &PluginInfo) -> Option<String> {
   if !plugin.state.supported() {
      return Some("Not available on this platform".to_owned());
   }
   let missing = if plugin.state.is_on() {
      crate::holds::missing(&plugin.name)
   } else {
      Vec::new()
   };
   if missing.is_empty() {
      return plugin.state.error().map(words::error_sentence);
   }
   Some(words::missing_sentence(&missing))
}

pub(super) struct Search(String);

impl Search {
   pub(super) const fn new(query: String) -> Self {
      Self(query)
   }

   pub(super) fn words(&self) -> &str {
      self.0.trim()
   }

   pub(super) fn finds(&self, name: &str, about: Option<&str>) -> bool {
      let plain = |text: &str| text.to_lowercase().replace(['-', '_'], " ");
      let name = plain(name);
      let joined = name.replace(' ', "");
      let about = about.map_or_else(String::new, plain);
      plain(&self.0).split_whitespace().all(|word| {
         [&name, &joined, &about]
            .iter()
            .any(|text| text.contains(word))
      })
   }

   pub(super) fn finds_plugin(&self, name: &str, about: Option<&str>) -> bool {
      self.finds(name, about) || self.finds(&display_name(name), None)
   }
}

struct Steps {
   of:    String,
   shown: usize,
}

static STEPS: Mutex<Steps> = Mutex::new(Steps {
   of:    String::new(),
   shown: PER_STEP,
});

pub(super) fn shown_of(list: String) -> usize {
   let mut steps = locked(&STEPS);
   if steps.of != list {
      *steps = Steps {
         of:    list,
         shown: PER_STEP,
      };
   }
   steps.shown
}

fn show_more() {
   locked(&STEPS).shown += PER_STEP;
   modal::force_redraw();
}

pub(super) fn more_button(ui: &Ui, left: usize) -> Option<RawDiv> {
   if left == 0 {
      return None;
   }
   let row = ui.row(0.0).styled(|s| s.wide(W_FULL));
   let label = format!("Show {} more ({left} left)", left.min(PER_STEP));
   let more = Button::small("velacord-show-more", &label, click(show_more));
   Some(ui.buttons(row, [more]))
}

struct Shown<'a> {
   plugin: &'a PluginInfo,
   facts:  Facts,
}

pub(super) fn draw(
   ui: &Ui,
   root: RawDiv,
   all: &[PluginInfo],
   search: Option<PageField>,
   context: &Context,
) -> RawDiv {
   let mut plugins: Vec<Shown> = all
      .iter()
      .map(|plugin| {
         Shown {
            plugin,
            facts: context.facts(plugin),
         }
      })
      .collect();
   let filter = view::now().filter;
   let (bar, query) = search_bar(ui, search);
   let bar = bar.with(filters(ui, filter, &plugins)).with(tools(ui));
   let root = root.with(bar);

   let search = Search::new(query);
   plugins.retain(|Shown { plugin, facts }| {
      let header = &plugin.header;
      let by_author = || {
         let author = header.author.as_deref();
         author.is_some_and(|author| search.finds(author, None))
      };
      filter.keeps(plugin, facts)
         && (search.finds_plugin(&plugin.name, header.description.as_deref()) || by_author())
   });
   let most = shown_of(format!("plugins|{}|{}", filter.label(), search.words()));
   let more = more_button(ui, plugins.len().saturating_sub(most));
   let (yours, ours): (Vec<_>, Vec<_>) = plugins.iter().partition(|shown| shown.facts.yours);
   let cards = |list: &[&Shown], most| {
      list
         .iter()
         .take(most)
         .map(|shown| card(ui, shown))
         .collect()
   };
   let your_cards: Vec<RawDiv> = cards(&yours, most);
   let our_cards: Vec<RawDiv> = cards(&ours, most - your_cards.len());

   let searching = !search.words().is_empty();
   if filter == PluginFilter::Yours {
      if yours.is_empty() && !searching {
         return root.with(nothing_of_yours(ui));
      }
      let empty = "None of your plugins match your search.";
      return root
         .with(grid(ui, "Your plugins", yours.len(), your_cards, empty))
         .with_all(more);
   }
   let empty = if all.is_empty() {
      "Open the plugin catalog to add some."
   } else if searching {
      "Nothing matches your search. Try fewer or different words."
   } else {
      "No plugins fit this filter right now."
   };
   let root = if yours.is_empty() {
      root.with(grid(ui, "Plugins", ours.len(), our_cards, empty))
   } else {
      let root = root.with(grid(ui, "Your plugins", yours.len(), your_cards, empty));
      if our_cards.is_empty() {
         root
      } else {
         let title = "Plugins that come with Velacord";
         root.with(grid(ui, title, ours.len(), our_cards, empty))
      }
   };
   root.with_all(more)
}

fn offered(
   current: PluginFilter,
   plugins: &[Shown],
) -> impl Iterator<Item = (PluginFilter, usize)> {
   let counted = PluginFilter::ALL.map(|filter| {
      let kept = plugins
         .iter()
         .filter(|shown| filter.keeps(shown.plugin, &shown.facts));
      (filter, kept.count())
   });
   counted
      .into_iter()
      .filter(move |&(filter, count)| count > 0 || filter == current || filter.stays_when_empty())
}

fn filters(ui: &Ui, current: PluginFilter, plugins: &[Shown]) -> RawDiv {
   let filters: Vec<(PluginFilter, String)> = offered(current, plugins)
      .map(|(filter, count)| {
         let label = format!("{} {count}", filter.label());
         (filter, label.replace(' ', "\u{a0}"))
      })
      .collect();
   let pick = |filter| click(move || view::select_filter(filter));
   let row = ui.wrapping_row(8.0);
   if hosted::has_segmented() {
      let choice = Choice {
         id:      "velacord-plugin-filters",
         options: filters
            .iter()
            .map(|(filter, label)| (label.as_str(), pick(*filter)))
            .collect(),
         chosen:  filters.iter().position(|(filter, _)| *filter == current),
         none:    "",
      };
      if let Some(mut control) = ui.segments(&choice) {
         let mut row = row;
         super::push_any(&mut row, &mut control);
         return row;
      }
   }
   filters.iter().fold(row, |row, (filter, label)| {
      let id = format!("velacord-plugin-filter-{}", filter.label());
      let button = Button::small(&id, label, pick(*filter)).primary_if(*filter == current);
      ui.buttons(row, [button])
   })
}

fn install_buttons(ids: [&str; 3]) -> [Button<'_>; 3] {
   let [link, file, folder] = ids;
   [
      Button::small(link, "Install from link", click(modal::open_install_url)).primary(),
      Button::small(
         file,
         "Install from file",
         click_apart(commands::install_from_file),
      ),
      Button::small(
         folder,
         "Open plugins folder",
         click_apart(commands::open_plugins_folder),
      ),
   ]
}

fn tools(ui: &Ui) -> RawDiv {
   let turn_all = |on| click(move || commands::turn_all_plugins(on));
   let [link, file, folder] = install_buttons([
      "velacord-toolbar-install-url",
      "velacord-toolbar-install-file",
      "velacord-plugins-folder",
   ]);
   let buttons = [
      (link, "Paste a link to a plugin file and install it"),
      (file, "Pick a .wasm plugin file from your computer"),
      (folder, "Your own plugins live here, only on this computer"),
      (
         Button::small("velacord-bulk-enable", "Turn all on", turn_all(true)),
         "Turn on every plugin that works here",
      ),
      (
         Button::small("velacord-bulk-disable", "Turn all off", turn_all(false)),
         "Turn off every plugin",
      ),
   ];
   buttons
      .into_iter()
      .fold(ui.wrapping_row(6.0), |row, (button, tip)| {
         ui.tip_button(row, button, tip)
      })
}

fn nothing_of_yours(ui: &Ui) -> RawDiv {
   const ABOUT: [&str; 2] = [
      "Anyone can write a Velacord plugin. Install one from a link or a file, or drop it into \
       your plugins folder.",
      "Your own plugins stay on this computer. They are never shipped with Velacord.",
   ];
   let message = ui.card(&Card {
      gap:   8.0,
      pad:   18.0,
      round: 10.0,
      line:  0.22,
   });
   let first = "You have not added any plugins of your own yet.";
   let message = message
      .with_all(ui.title(first, ui.colors.text, 15.0))
      .with_all(
         ABOUT
            .iter()
            .filter_map(|line| ui.text(line, ui.colors.muted, 13.0)),
      );
   let buttons = install_buttons([
      "velacord-yours-install-url",
      "velacord-yours-install-file",
      "velacord-yours-folder",
   ]);
   ui.stack(10.0)
      .with_all(ui.title("Your plugins", ui.colors.text, 16.0))
      .with(message.with(ui.buttons(ui.row(8.0), buttons)))
}

fn given(text: Option<&String>) -> Option<&str> {
   text.map(String::as_str).filter(|text| !text.is_empty())
}

fn card(ui: &Ui, Shown { plugin, facts }: &Shown) -> RawDiv {
   let header = &plugin.header;
   let new = facts.new.then(|| ui.chip("New", FRESH, 0.16));
   let title = ui
      .row(8.0)
      .with_all(ui.title(&display_name(&plugin.name), ui.colors.text, 15.0))
      .with_all(new.flatten());
   let author = author_line(header.author.as_deref());
   let byline = match given(header.version.as_ref()) {
      Some(version) => format!("v{version} · {author}"),
      None => author,
   };
   let about = given(header.description.as_ref()).unwrap_or("No description yet.");
   let mut text = ui
      .stack(6.0)
      .with(title)
      .with_all(ui.text(&byline, ui.colors.muted, 12.0))
      .with_all(ui.text(about, ui.colors.muted, 13.0));
   let badges = badges(ui, plugin, facts);
   if !badges.is_empty() {
      text = text.with(ui.wrapping_row(6.0).with_all(badges));
   }

   let name = plugin.name.clone();
   let open: OnClick = Arc::new(move |at| plugin_page::open(&name, at));
   let (icon, otherwise) = if plugin.settings.is_empty() {
      INFO
   } else {
      GEAR
   };
   let name = plugin.name.clone();
   let switch = plugin.state.supported().then(|| {
      ui.switch(
         &format!("velacord-plugin-{}", plugin.name),
         "",
         None,
         plugin.state.is_on(),
         Arc::new(move |on| phoenix_runtime::set_enabled(&name, on)),
      )
   });
   let controls = ui
      .row(8.0)
      .with_all(ui.icon_button(icon, otherwise, open))
      .with_all(switch);
   frame(ui, text, controls)
}

fn badges(ui: &Ui, plugin: &PluginInfo, facts: &Facts) -> Vec<RawDiv> {
   let quiet = |text| ui.chip(text, ui.colors.muted, 0.12);
   let state = facts.problem.as_ref().map_or_else(
      || Support::of(&plugin.name, &plugin.header.platform).badge(ui),
      |problem| ui.chip(problem, BROKEN, 0.14),
   );
   let restart = if facts.restart {
      ui.chip("Restart to apply", ui.colors.accent, 0.16)
   } else {
      let needed = plugin.header.restart;
      needed.then(|| quiet("Needs a restart")).flatten()
   };
   let off = plugin.header.default_off.then(|| quiet("Off by default"));
   let yours = facts
      .yours
      .then(|| ui.chip("Your plugin", ui.colors.accent, 0.12));
   let badges = [state, restart, off.flatten(), yours.flatten()];
   badges.into_iter().flatten().collect()
}

fn author_line(author: Option<&str>) -> String {
   if people::by_team(author) {
      return format!("By the {}", people::TEAM_NAME);
   }
   format!("By {}", author.unwrap_or_default().trim())
}

pub(super) fn grid(ui: &Ui, title: &str, total: usize, cards: Vec<RawDiv>, empty: &str) -> RawDiv {
   let title = ui.title(&format!("{title} ({total})"), ui.colors.text, 16.0);
   let body = ui.stack(10.0).with_all(title);
   if cards.is_empty() {
      let message = ui.card(&Card {
         gap:   8.0,
         pad:   16.0,
         round: 8.0,
         line:  0.18,
      });
      return body.with(message.with(ui.kit.text_block("Nothing here", empty)));
   }
   let free_half = || {
      ui.kit.div().styled(|s| {
         s.wide(fraction(0.5));
         s.shrink(0.0);
      })
   };
   let mut rows = ui.stack(12.0);
   let mut cards = cards.into_iter();
   while let Some(left) = cards.next() {
      let right = cards.next().unwrap_or_else(free_half);
      let row = ui
         .row(12.0)
         .styled(|s| s.set(s.at.flex.align, ALIGN_STRETCH));
      rows = rows.with(row.with(left).with(right));
   }
   body.with(rows)
}

pub(super) fn frame(ui: &Ui, text: RawDiv, controls: RawDiv) -> RawDiv {
   let card = ui.kit.flex(ui.kit.div()).styled(|s| {
      s.lengths(&s.at.flex.gap, gpui_px(12.0));
      s.set(s.at.flex.align, ALIGN_START);
      s.set(s.at.flex.justify, JUSTIFY_BETWEEN);
      s.outline(faded(ui.colors.line, 0.24));
      s.round(10.0);
      s.pad(14.0);
      s.solid_background(faded(ui.colors.text, 0.03));
      s.wide(fraction(0.5));
      s.length(s.at.min_size[0], gpui_px(0.0));
   });
   card
      .with(text.styled(super::style::Style::shrinks_to_nothing))
      .with(controls.styled(|s| s.shrink(0.0)))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_search_finds_every_word_in_any_order() {
      let about = Some("Keeps deleted messages and edit history");
      let finds = |query: &str| Search::new(query.to_owned()).finds("message-logger", about);
      for query in [
         "",
         "logger",
         "message logger",
         "messagelogger",
         "Message-Logger",
         "message_logger",
         "edit deleted",
         "messagelogger history",
      ] {
         assert!(finds(query), "{query}");
      }
      assert!(!finds("typing"));
      assert!(!finds("logger typing"));
   }

   #[test]
   fn a_plugin_is_also_found_by_the_name_people_see() {
      let search = |query: &str| Search::new(query.to_owned());
      assert!(search("message logger").finds_plugin("message-logger", None));
      assert!(!search("message logger").finds_plugin("typing", None));
   }

   #[test]
   fn a_new_list_starts_with_the_first_step() {
      assert_eq!(shown_of("one".to_owned()), PER_STEP);
      locked(&STEPS).shown += PER_STEP;
      assert_eq!(shown_of("one".to_owned()), 2 * PER_STEP);
      assert_eq!(shown_of("two".to_owned()), PER_STEP);
   }

   #[test]
   fn own_plugins_are_told_from_shipped_ones() {
      assert!(ships_with_velacord("message-logger"));
      for name in ["example", "canary", "", "members"] {
         assert!(!ships_with_velacord(name), "{name}");
      }
   }

   #[test]
   fn a_plugin_without_an_author_is_from_the_team() {
      assert_eq!(author_line(None), "By the Velacord team");
      assert_eq!(author_line(Some(" Someone ")), "By Someone");
   }

   #[test]
   fn an_empty_filter_goes_unless_it_is_open() {
      let labels = |current| {
         offered(current, &[])
            .map(|(filter, count)| (filter.label(), count))
            .collect::<Vec<_>>()
      };
      let usual = [("All", 0), ("On", 0), ("Off", 0), ("Mine", 0)];
      assert_eq!(labels(PluginFilter::All), usual);
      let with_new = [("All", 0), ("On", 0), ("Off", 0), ("New", 0), ("Mine", 0)];
      assert_eq!(labels(PluginFilter::New), with_new);
   }
}
