use std::collections::HashSet;

use phoenix_runtime::{
   repos::{
      self,
      Fetch,
      Repo,
   },
   update::{
      self,
      Catalog,
      Listed,
   },
};

use super::{
   Action,
   BtnSize,
   BtnVariant,
   Builder,
   CatalogGroup,
   DesktopCompat,
   RawDiv,
   UiState,
   matches_query,
};

pub(super) fn render_tab(
   b: &Builder,
   root: RawDiv,
   installed: &HashSet<String>,
   ui: &UiState,
   search: Option<crate::modal::PageField>,
) -> RawDiv {
   const GROUPS: [Option<CatalogGroup>; 4] = [
      None,
      Some(CatalogGroup::Desktop),
      Some(CatalogGroup::Partial),
      Some(CatalogGroup::Other),
   ];
   let dropdown = super::page::Dropdown {
      label:   CatalogGroup::label(ui.catalog_filter),
      open:    ui.catalog_filter_open,
      toggle:  Action::ToggleCatalogFilterMenu,
      options: GROUPS
         .into_iter()
         .map(|group| {
            (
               CatalogGroup::label(group),
               group == ui.catalog_filter,
               Action::SetCatalogFilter(group),
            )
         })
         .collect(),
   };
   let mut actions = b.h_row(6.0, false);
   actions = b.push_button(
      actions,
      "velacord-catalog-add-repo",
      "Add repository",
      BtnVariant::Secondary,
      BtnSize::Small,
      Action::AddRepository,
   );
   actions = b.push_button(
      actions,
      "velacord-catalog-refresh",
      "Refresh",
      BtnVariant::Secondary,
      BtnSize::Small,
      Action::RefreshCatalog,
   );
   let (mut root, query) = super::page::toolbar(b, root, search, &dropdown, actions);

   repos::fetch_all(false);
   let added = repos::list();
   if !added.is_empty() {
      root = b.push_div(root, repositories(b, &added));
   }

   let (root, official) = official_items(b, root);
   let listed = added.iter().flat_map(|repo| {
      match &repo.state {
         Fetch::Loaded(items) => items.as_slice(),
         Fetch::Unfetched | Fetch::Loading | Fetch::Failed(_) => &[],
      }
   });
   let mut items = official.iter().chain(listed).peekable();
   if items.peek().is_none() && official.is_empty() {
      return root;
   }

   let sources = repos::sources();
   let matching: Vec<&Listed> = items
      .filter(|item| {
         ui.catalog_filter
            .is_none_or(|group| CatalogGroup::of(item) == group)
            && (matches_query(&item.name, Some(&item.description), &query)
               || matches_query(&phoenix_runtime::display::display_name(&item.name), None, &query))
      })
      .collect();
   let limit = super::plugins::shown_for(format!(
      "catalog|{}|{}",
      ui.catalog_filter.map_or(0, |group| group as u8 + 1),
      query.trim()
   ));
   let left = matching.len().saturating_sub(limit);
   let cards = matching
      .iter()
      .take(limit)
      .map(|item| {
         let ours = installed.contains(&item.name) && sources.get(&item.name) == item.repo.as_ref();
         item_card(b, item, ours)
      })
      .collect();
   let root = b.push_div(
      root,
      super::plugins::grid_counted(
         b,
         "Plugin catalog",
         matching.len(),
         cards,
         "Nothing matches your search or filter.",
      ),
   );
   if left > 0 {
      b.push_div(root, super::plugins::more_button(b, left))
   } else {
      root
   }
}

fn official_items(b: &Builder, root: RawDiv) -> (RawDiv, Vec<Listed>) {
   let catalog = update::catalog();
   if matches!(catalog, Catalog::Unfetched) {
      update::fetch_catalog();
   }
   match catalog {
      Catalog::Unfetched | Catalog::Loading => {
         let mut message = b.card(8.0, 14.0, 8.0, 0.18);
         message = b.push_div(
            message,
            b.text_block(
               "Loading the plugin catalog...",
               "Loading official plugins from assets.velacord.dev.",
            ),
         );
         (b.push_div(root, message), Vec::new())
      },
      Catalog::Failed(err) => {
         let reason = super::words::with_reason(
            "The catalog did not load",
            &err,
            "Check your internet connection and try again.",
         );
         let mut message = b.card(8.0, 14.0, 8.0, 0.22);
         message = b.push_div(
            message,
            b.action_row(
               "velacord-catalog-retry",
               "Could not reach the plugin catalog",
               &reason,
               "Try again",
               BtnVariant::Primary,
               BtnSize::Small,
               Action::RefreshCatalog,
            ),
         );
         (b.push_div(root, message), Vec::new())
      },
      Catalog::Loaded(items) => (root, items),
   }
}

fn repositories(b: &Builder, added: &[Repo]) -> RawDiv {
   let mut card = b.card(10.0, 14.0, 8.0, 0.22);
   card = b.push_div(
      card,
      b.text_block(
         "Plugin repositories",
         "Velacord does not review plugins from these. Install only from people you trust.",
      ),
   );
   for (index, repo) in added.iter().enumerate() {
      let label = repo.label();
      let (status, color) = match &repo.state {
         Fetch::Unfetched | Fetch::Loading => ("Loading...".to_owned(), b.theme.muted),
         Fetch::Loaded(items) => {
            (
               format!(
                  "{} plugin{}",
                  items.len(),
                  if items.len() == 1 { "" } else { "s" }
               ),
               b.theme.muted,
            )
         },
         Fetch::Failed(err) => {
            (
               super::words::with_reason("Could not load this repository", err, "Try again later."),
               b.theme.danger,
            )
         },
      };
      let mut text = b.v_stack(2.0);
      match (
         b.text_line_weighted(&label, b.theme.text, 14.0, Some(600.0)),
         b.text_line(&status, color, 13.0),
      ) {
         (Some(title), Some(line)) => {
            text = b.push_div(text, title);
            text = b.push_div(text, line);
         },
         _ => text = b.push_div(text, b.text_block(&label, &status)),
      }
      b.style_div(&mut text, |s| {
         s.length(s.at.min_size[0], super::gpui_px(0.0));
         s.float(s.at.flex_shrink, 1.0);
      });
      let mut row = b.h_row(12.0, true);
      row = b.push_div(row, text);
      row = b.push_button(
         row,
         &format!("velacord-repo-remove-{index}"),
         "Remove",
         BtnVariant::Critical,
         BtnSize::Small,
         Action::RemoveRepository(repo.url.clone()),
      );
      card = b.push_div(card, row);
   }
   card
}

fn item_card(b: &Builder, item: &Listed, installed: bool) -> RawDiv {
   let mut desc = item.description.clone();
   if let Some(note) = item.warning.as_deref().filter(|note| !note.is_empty()) {
      desc.push_str(" · Note: ");
      desc.push_str(note);
   }

   let compat = b.compat_badge(DesktopCompat::of(&item.name, &item.platform));
   let unofficial = item.repo.as_deref().map(|repo| {
      let label = format!("Unofficial repository: {}", repos::label(repo));
      let chip = b.chip(&label, b.theme.danger, 0.16);
      if chip.is_none() {
         desc = format!("{label} · {desc}");
      }
      chip
   });
   let badge = match (compat, unofficial.flatten()) {
      (Some(compat), Some(chip)) => {
         let mut row = b.h_row(6.0, false);
         row = b.push_div(row, chip);
         Some(b.push_div(row, compat))
      },
      (compat, chip) => chip.or(compat),
   };
   let text = super::plugins::card_text(b, &item.name, &desc, badge);

   let variant = if installed {
      BtnVariant::Secondary
   } else {
      BtnVariant::Primary
   };
   let mut controls = b.h_row(8.0, false);
   if item.platform.supported() {
      controls = b.push_button(
         controls,
         &format!("velacord-cat-{}", item.name),
         if installed { "Reinstall" } else { "Install" },
         variant,
         BtnSize::Small,
         item.repo.as_ref().map_or_else(
            || Action::InstallCatalog(item.name.clone()),
            |repo| Action::InstallFromRepo(repo.clone(), item.name.clone()),
         ),
      );
   }
   super::plugins::frame(b, text, controls)
}
