use std::{
   collections::HashSet,
   sync::Arc,
};

use phoenix_runtime::{
   PluginFacts,
   PluginSystems,
   repos::{
      self,
      Fetch,
      PluginRepo,
      Sources,
   },
   update::{
      self,
      Catalog,
      CatalogPlugin,
   },
};

use super::{
   actions::{
      click,
      click_apart,
   },
   chrome::{
      Button,
      Card,
      Choice,
      Hsla,
      Ui,
   },
   commands,
   page::field_above,
   plugins::{
      Search,
      frame,
      grid,
      more_button,
      shown_of,
   },
   raw::{
      BareBox,
      gpui_px,
   },
   style::Style,
   view,
   words,
};
use crate::modal::FieldOnPage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Support {
   Full,
   Partial,
   Missing,
}

impl Support {
   const GROUPS: [(Option<Self>, &str); 4] = [
      (None, "All"),
      (Some(Self::Full), "Works on desktop"),
      (Some(Self::Partial), "Partly works on desktop"),
      (Some(Self::Missing), "Not for desktop"),
   ];

   pub(super) fn of(name: &str, platform: &PluginSystems) -> Self {
      const PARTIAL: [&str; 2] = ["hide-composer-buttons", "reviewdb"];
      if !platform.supported() {
         Self::Missing
      } else if matches!(platform, PluginSystems::All) && PARTIAL.contains(&name) {
         Self::Partial
      } else {
         Self::Full
      }
   }

   pub(super) fn badge(self, ui: &Ui) -> Option<BareBox> {
      const PARTIAL: [Hsla; 2] = [[0.11, 0.92, 0.72, 1.0], [0.10, 0.85, 0.52, 0.14]];
      const MISSING: [Hsla; 2] = [[0.76, 0.86, 0.82, 1.0], [0.76, 0.72, 0.62, 0.18]];
      let (label, [text, background]) = match self {
         Self::Full => return None,
         Self::Partial => ("Partly works on desktop", PARTIAL),
         Self::Missing => ("Not available on desktop", MISSING),
      };
      ui.badge(label, text, background)
   }
}

pub(super) fn draw(
   ui: &Ui,
   root: BareBox,
   all: &[PluginFacts],
   search: Option<FieldOnPage>,
) -> BareBox {
   let group = view::now().group;
   let (bar, query) = tools(ui, search, group);
   repos::load_each(false);
   let added = repos::list();
   let repositories = (!added.is_empty()).then(|| repositories(ui, &added));
   let (official, message) = official(ui);
   let root = root.with(bar).with_all(repositories).with_all(message);

   let from_repos = added.iter().filter_map(|repo| {
      match &repo.state {
         Fetch::Loaded(items) => Some(items),
         Fetch::Unasked | Fetch::Loading | Fetch::Failed(_) => None,
      }
   });
   let mut items: Vec<&CatalogPlugin> = official.iter().chain(from_repos.flatten()).collect();
   if items.is_empty() {
      return root;
   }
   let search = Search::new(query);
   items.retain(|item| {
      let wanted = group.is_none_or(|group| Support::of(&item.name, &item.platform) == group);
      wanted && search.finds_plugin(&item.name, Some(&item.description))
   });
   items.sort_by_key(|item| !search.finds_plugin(&item.name, None));
   let number = group.map_or(0, |group| group as u8 + 1);
   let most = shown_of(format!("catalog|{number}|{}", search.words()));
   let installed = Installed {
      names:   all.iter().map(|plugin| plugin.name.as_str()).collect(),
      sources: repos::sources(),
   };
   let cards = items
      .iter()
      .take(most)
      .map(|item| card(ui, item, installed.has(item)))
      .collect();
   let empty = "Nothing matches your search or filter.";
   root
      .with(grid(ui, "Plugin catalog", items.len(), cards, empty))
      .with_all(more_button(ui, items.len().saturating_sub(most)))
}

struct Installed<'a> {
   names:   HashSet<&'a str>,
   sources: Sources,
}

impl Installed<'_> {
   fn has(&self, item: &CatalogPlugin) -> bool {
      self.names.contains(item.name.as_str()) && self.sources.get(&item.name) == item.repo.as_ref()
   }
}

fn tools(ui: &Ui, search: Option<FieldOnPage>, group: Option<Support>) -> (BareBox, String) {
   const WIDE: f32 = 190.0;
   let choice = Choice {
      id:      "velacord-catalog-filter",
      options: Support::GROUPS
         .iter()
         .map(|&(group, name)| (name, click(move || view::select_group(group))))
         .collect(),
      chosen:  Support::GROUPS.iter().position(|(one, _)| *one == group),
      none:    "",
   };
   let buttons = ui.buttons(ui.row(6.0), [
      Button::small(
         "velacord-catalog-add-repo",
         "Add repository",
         click(commands::ask_for_repository),
      ),
      Button::small(
         "velacord-catalog-refresh",
         "Refresh",
         click(commands::refresh_catalog),
      ),
   ]);
   let own = || {
      let wide = |s: &Style| s.wide(gpui_px(WIDE));
      let (picker, menu) = ui.own_choice(&choice);
      (picker.styled(wide), menu.map(|menu| menu.styled(wide)))
   };
   let native = ui.native_choice(&choice, gpui_px(WIDE));
   let (picker, menu) = native.map_or_else(own, |picker| (picker, None));
   let (bar, query) = field_above(ui, search);
   let row = ui.spread_row(10.0).with(picker).with(buttons);
   (bar.with(row).with_all(menu), query)
}

const fn message_card(line: f32) -> Card {
   Card {
      gap: 8.0,
      pad: 14.0,
      round: 8.0,
      line,
   }
}

fn official(ui: &Ui) -> (Vec<CatalogPlugin>, Option<BareBox>) {
   let catalog = update::catalog();
   let message = match catalog {
      Catalog::Loaded(items) => return (items, None),
      Catalog::Unasked | Catalog::Loading => {
         if matches!(catalog, Catalog::Unasked) {
            update::bring_catalog();
         }
         ui.card(&message_card(0.18)).with(ui.kit.block_of_text(
            "Fetching all plugins...",
            "Everything official lives on assets.velacord.dev.",
         ))
      },
      Catalog::Failed(err) => {
         let reason = words::with_reason(
            "No catalog came back",
            &err,
            "Check your internet connection and try again.",
         );
         let again = Button::small(
            "velacord-catalog-retry",
            "Try again",
            click(commands::refresh_catalog),
         );
         ui.card(&message_card(0.22)).with(ui.row_with_action(
            "The plugin catalog can't be reached",
            &reason,
            again.primary(),
         ))
      },
   };
   (Vec::new(), Some(message))
}

fn repositories(ui: &Ui, added: &[PluginRepo]) -> BareBox {
   let card = ui.card(&Card {
      gap:   10.0,
      pad:   14.0,
      round: 8.0,
      line:  0.22,
   });
   let about = ui.kit.block_of_text(
      "Plugin repositories",
      "Nobody at Velacord checks plugins from here. Only install from people you trust.",
   );
   let rows = added
      .iter()
      .enumerate()
      .map(|(number, repo)| repository(ui, number, repo));
   card.with(about).with_all(rows)
}

fn repository(ui: &Ui, number: usize, repo: &PluginRepo) -> BareBox {
   let (status, color) = match &repo.state {
      Fetch::Unasked | Fetch::Loading => ("Loading...".to_owned(), ui.colors.muted),
      Fetch::Loaded(items) => {
         (
            words::plural(items.len(), "plugin", "plugins"),
            ui.colors.muted,
         )
      },
      Fetch::Failed(err) => {
         let lead = "This repository can't be loaded";
         (
            words::with_reason(lead, err, "Try again later."),
            ui.colors.bad,
         )
      },
   };
   let text = ui
      .titled((&repo.label(), 14.0), (&status, color, 13.0), 2.0)
      .styled(Style::shrinks_to_nothing);
   let id = format!("velacord-repo-remove-{number}");
   let url = repo.url.clone();
   let remove = Button::small(
      &id,
      "Remove",
      click(move || commands::remove_repository(&url)),
   );
   ui.buttons(ui.spread_row(12.0).with(text), [remove.critical()])
}

fn card(ui: &Ui, item: &CatalogPlugin, installed: bool) -> BareBox {
   let notes: Vec<_> = [&item.risk, &item.warning]
      .into_iter()
      .flatten()
      .map(String::as_str)
      .filter(|note| !note.is_empty())
      .collect();
   let mut about = item.description.clone();
   if !notes.is_empty() {
      about.extend([" · Note: ", &notes.join(" ")]);
   }
   let mut badges = Vec::new();
   let unofficial = item
      .repo
      .as_ref()
      .map(|repo| format!("From a list outside Velacord: {}", repos::label(repo)));
   let risky = item.risk.as_ref().map(|_| words::OWN_RISK.to_owned());
   for label in [unofficial, risky].into_iter().flatten() {
      match ui.chip(&label, ui.colors.bad, 0.16) {
         Some(chip) => badges.push(chip),
         None => about = format!("{label} · {about}"),
      }
   }
   badges.extend(Support::of(&item.name, &item.platform).badge(ui));
   let badges = (!badges.is_empty()).then(|| ui.wrapping_row(6.0).with_all(badges));
   let name = phoenix_runtime::display::display_name(&item.name);
   let text = ui
      .titled((&name, 15.0), (&about, ui.colors.muted, 13.0), 6.0)
      .with_all(badges);
   let controls = ui.row(8.0);
   if !item.platform.supported() {
      return frame(ui, text, controls);
   }
   let (repo, name) = (item.repo.clone(), Arc::<str>::from(item.name.as_str()));
   let install = click_apart(move || {
      match &repo {
         Some(repo) => commands::install_from(repo, &name),
         None => commands::install_by_name(&name),
      }
   });
   let id = format!("velacord-cat-{}", item.name);
   let label = if installed { "Reinstall" } else { "Install" };
   let button = Button::small(&id, label, install).primary_if(!installed);
   frame(ui, text, ui.buttons(controls, [button]))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_same_name_from_another_place_is_not_installed() {
      let item = |repo: Option<&str>| {
         CatalogPlugin {
            name: "one".to_owned(),
            repo: repo.map(str::to_owned),
            ..serde_json::from_str(r#"{"name":"one","description":""}"#).expect("a listed plugin")
         }
      };
      let installed = |source: Option<&str>| {
         Installed {
            names:   HashSet::from(["one"]),
            sources: source
               .map(|source| ("one".to_owned(), source.to_owned()))
               .into_iter()
               .collect(),
         }
      };
      assert!(installed(None).has(&item(None)));
      assert!(!installed(None).has(&item(Some("a"))));
      assert!(!installed(Some("a")).has(&item(None)));
      assert!(installed(Some("a")).has(&item(Some("a"))));
   }

   #[test]
   fn only_known_plugins_partly_work() {
      let everywhere = PluginSystems::All;
      assert_eq!(Support::of("reviewdb", &everywhere), Support::Partial);
      assert_eq!(Support::of("message-logger", &everywhere), Support::Full);
   }
}
