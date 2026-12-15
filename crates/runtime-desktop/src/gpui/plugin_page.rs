use std::{
   collections::BTreeMap,
   ffi::c_void,
   ptr,
   sync::{
      Arc,
      Mutex,
      PoisonError,
   },
};

use phoenix_runtime::{
   Chosen,
   Control,
   IdKind,
};

use super::{
   Action,
   DesktopCompat,
   people,
   run,
   supports_accessories,
   words,
};
use crate::modal::{
   ModalButton,
   ModalRow,
   ModalSection,
   OnPress,
   PageModalSpec,
   SettingField,
};

static PLUGIN_PAGE: Mutex<Option<(u64, String)>> = Mutex::new(None);
static OPEN_SELECT: Mutex<OpenSelect> = Mutex::new(OpenSelect {
   opened: 0,
   select: None,
});

struct OpenSelect {
   opened: u64,
   select: Option<(String, String)>,
}

pub(super) fn open(name: &str, window: *mut c_void, app: *mut c_void) {
   if !supports_accessories() {
      log::warn!("desktop plugin page: GPUI text elements unavailable, not opening {name}");
      return;
   }
   crate::modal::refill_page_fields();
   {
      let mut open = OPEN_SELECT.lock().unwrap_or_else(PoisonError::into_inner);
      open.opened += 1;
      open.select = None;
   }
   if let Some(spec) = page(name) {
      crate::modal::prime_page(&spec, app, window);
      *PLUGIN_PAGE.lock().unwrap_or_else(PoisonError::into_inner) =
         Some((crate::modal::open_page(spec), name.to_owned()));
   }
}

fn page_id(name: &str) -> Option<u64> {
   PLUGIN_PAGE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .filter(|(_, owner)| owner == name)
      .map(|(id, _)| *id)
}

pub(super) fn refresh(name: &str) {
   if let (Some(id), Some(spec)) = (page_id(name), page(name)) {
      crate::modal::replace_page(id, spec);
   }
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[
      crate::redraw::Target::Settings,
      crate::redraw::Target::Overlays,
   ]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   crate::modal::force_redraw();
}

fn page_button(
   label: &str,
   primary: bool,
   on_press: impl Fn() + Send + Sync + 'static,
) -> ModalButton {
   ModalButton {
      label: label.to_owned(),
      danger: false,
      primary,
      on_press: Arc::new(on_press),
   }
}

fn page(name: &str) -> Option<PageModalSpec> {
   let all = phoenix_runtime::plugins();
   let plugin = all.iter().find(|p| p.name == name)?.clone();
   let facts = super::plugins::Context::gather(&all).facts(&plugin);
   let mut sections = vec![ModalSection::Badges(badges(&plugin, &facts))];
   if plugin.state.supported() {
      let owned = plugin.name.clone();
      sections.push(ModalSection::Switch {
         id:          format!("velacord-page-toggle-{}", plugin.name),
         label:       "Use this plugin".to_owned(),
         description: Some(if plugin.state.is_on() {
            "It is on. Turn it off any time.".to_owned()
         } else {
            "It is off. Turn it on to use it.".to_owned()
         }),
         checked:     plugin.state.is_on(),
         on_toggle:   Arc::new(move |on| {
            phoenix_runtime::set_enabled(&owned, on);
            refresh(&owned);
         }),
      });
   }
   if let Some(desc) = plugin.header.description.as_ref().filter(|desc| !desc.is_empty()) {
      sections.push(ModalSection::Text {
         title: None,
         text:  desc.clone(),
      });
   }
   if let Some(problem) = &facts.problem {
      let mut text = problem.clone();
      if !text.ends_with('.') {
         text.push('.');
      }
      if let Some(details) = plugin.state.error().and_then(words::error_details) {
         text.push_str("\nDetails: ");
         text.push_str(&details);
      }
      sections.push(ModalSection::Notice {
         title: "This plugin is not working right now".to_owned(),
         text,
         danger: true,
      });
   }
   if facts.restart {
      sections.push(ModalSection::Notice {
         title:  "Restart needed".to_owned(),
         text:   "Your changes to this plugin apply after Discord restarts.".to_owned(),
         danger: false,
      });
      sections.push(ModalSection::Buttons {
         title:   None,
         buttons: vec![page_button("Restart now", true, || {
            run(Action::RestartDiscord, ptr::null_mut(), ptr::null_mut());
         })],
      });
   }
   sections.push(made_by(&plugin, &facts));
   if !plugin.settings.is_empty() {
      if plugin.state.is_on() {
         for setting in &plugin.settings {
            sections.extend(setting_sections(&plugin.name, setting));
         }
      } else {
         sections.push(ModalSection::Notice {
            title:  "Settings".to_owned(),
            text:   "Turn this plugin on to change its settings.".to_owned(),
            danger: false,
         });
      }
   }
   sections.push(ModalSection::Text {
      title: Some("What it can do".to_owned()),
      text:  reach(&plugin),
   });
   if let Some(peak) = phoenix_runtime::memory_peak(&plugin.name) {
      sections.push(ModalSection::Text {
         title: Some("Memory".to_owned()),
         text:  memory(peak),
      });
   }
   sections.push(ModalSection::Footer(page_actions(&plugin, &facts)));
   Some(PageModalSpec {
      title: phoenix_runtime::display::display_name(&plugin.name),
      sections,
   })
}

const GREEN: u32 = 0x23_A5_5A;
const BLUE: u32 = 0x58_65_F2;
const RED: u32 = 0xDA_37_3C;

fn badges(plugin: &phoenix_runtime::PluginInfo, facts: &super::plugins::Facts) -> Vec<(String, Option<u32>)> {
   let mut badges = Vec::new();
   if let Some(version) = plugin.header.version.as_deref().filter(|version| !version.is_empty()) {
      badges.push((format!("Version {version}"), None));
   }
   if facts.problem.is_some() {
      badges.push(("Not working".to_owned(), Some(RED)));
   } else if plugin.state.is_on() {
      badges.push(("On".to_owned(), Some(GREEN)));
   } else {
      badges.push(("Off".to_owned(), None));
   }
   if facts.new {
      badges.push(("New".to_owned(), Some(GREEN)));
   }
   if plugin.header.default_off {
      badges.push(("Off by default".to_owned(), None));
   }
   if plugin.header.restart {
      badges.push(("Needs a restart".to_owned(), None));
   }
   match DesktopCompat::of(&plugin.name, &plugin.header.platform) {
      DesktopCompat::Full | DesktopCompat::Unsupported => {},
      DesktopCompat::Partial => badges.push(("Partly works on desktop".to_owned(), None)),
   }
   if facts.yours {
      badges.push(("Your plugin".to_owned(), Some(BLUE)));
   }
   badges
}

fn made_by(plugin: &phoenix_runtime::PluginInfo, facts: &super::plugins::Facts) -> ModalSection {
   let author = plugin.header.author.as_deref().map(str::trim).filter(|author| !author.is_empty());
   if facts.yours && author.is_none() {
      return ModalSection::Rows {
         title:       Some("Made by".to_owned()),
         description: None,
         rows:        vec![ModalRow {
            title:   "Unknown author".to_owned(),
            detail:  Some("You added this plugin yourself. It only lives on this computer.".to_owned()),
            avatar:  None,
            buttons: Vec::new(),
         }],
         empty:       None,
      };
   }
   if !people::by_team(author) {
      return ModalSection::Rows {
         title:       Some("Made by".to_owned()),
         description: None,
         rows:        vec![ModalRow {
            title:   author.unwrap_or_default().to_owned(),
            detail:  Some("Made outside the Velacord team".to_owned()),
            avatar:  None,
            buttons: Vec::new(),
         }],
         empty:       None,
      };
   }
   let rows = people::TEAM
      .iter()
      .map(|member| {
         let owner = plugin.name.clone();
         let profile = people::profile(member, move || refresh(&owner));
         let detail = match &profile.handle {
            Some(handle) => format!("{} · @{handle}", member.role.label()),
            None => member.role.label().to_owned(),
         };
         let (id, shown) = (member.id.to_string(), profile.name.clone());
         ModalRow {
            title: profile.name,
            detail: Some(detail),
            avatar: Some(profile.avatar),
            buttons: vec![page_button("Copy user ID", false, move || {
               run(
                  Action::CopyText(id.clone(), format!("Copied {shown}'s user ID")),
                  ptr::null_mut(),
                  ptr::null_mut(),
               );
            })],
         }
      })
      .collect();
   ModalSection::Rows {
      title: Some("Made by".to_owned()),
      description: Some(format!("The {}", people::TEAM_NAME)),
      rows,
      empty: None,
   }
}

fn memory(peak: usize) -> String {
   let megabytes = |bytes: usize| {
      let value = f64::from(u32::try_from(bytes >> 10).unwrap_or(u32::MAX)) / 1024.0;
      if value < 10.0 {
         format!("{value:.1} MB")
      } else {
         format!("{value:.0} MB")
      }
   };
   format!(
      "Used up to {} since Discord started. If it ever needs more than {}, Velacord stops it so \
       Discord stays fast.",
      megabytes(peak),
      megabytes(phoenix_runtime::wasm::MEMORY_CAP)
   )
}

fn reach(plugin: &phoenix_runtime::PluginInfo) -> String {
   if plugin.permissions.is_empty() {
      return "Nothing special. It needs no extra access.".to_owned();
   }
   plugin
      .permissions
      .iter()
      .map(|permission| {
         let words = words::permission(*permission);
         if words::permission_is_risky(*permission) {
            format!("\u{2022} {words} (powerful, only turn on if you trust it)")
         } else {
            format!("\u{2022} {words}")
         }
      })
      .collect::<Vec<_>>()
      .join("\n")
}

fn page_actions(
   plugin: &phoenix_runtime::PluginInfo,
   facts: &super::plugins::Facts,
) -> Vec<ModalButton> {
   let mut actions = Vec::new();
   if !phoenix_runtime::runs_wasm(&plugin.name) {
      let owned = plugin.name.clone();
      actions.push(page_button("Edit code", false, move || {
         run(
            Action::EditPluginCode(owned.clone()),
            ptr::null_mut(),
            ptr::null_mut(),
         );
      }));
   }
   if plugin.state.is_on() && plugin.installed {
      let owned = plugin.name.clone();
      actions.push(page_button("Reload", false, move || {
         phoenix_runtime::reload(&owned);
         refresh(&owned);
      }));
   }
   if facts.yours {
      let owned = plugin.name.clone();
      actions.push(ModalButton {
         label:    "Uninstall".to_owned(),
         danger:   true,
         primary:  false,
         on_press: Arc::new(move || {
            run(
               Action::UninstallPlugin(owned.clone()),
               ptr::null_mut(),
               ptr::null_mut(),
            );
            if let Some(id) = page_id(&owned) {
               crate::modal::close_page(id);
            }
         }),
      });
   }
   actions
}

fn setting_sections(plugin: &str, setting: &phoenix_runtime::Setting) -> Vec<ModalSection> {
   if let (Control::Text(value), Some(kind)) = (&setting.control, setting.ids) {
      return id_list(plugin, setting, value, kind);
   }
   vec![setting_section(plugin, setting)]
}

static DRAFTS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

fn id_list(
   plugin: &str,
   setting: &phoenix_runtime::Setting,
   value: &str,
   kind: IdKind,
) -> Vec<ModalSection> {
   let ids = phoenix_runtime::split_ids(value);
   let field = format!("velacord-ids-{plugin}-{}", setting.key);
   let rows = ids
      .iter()
      .map(|id| {
         let owner = plugin.to_owned();
         let name = people::id_name(kind, id, move || refresh(&owner));
         let (title, detail) = match name {
            Some(name) => (name, format!("ID {id}")),
            None => (id.clone(), "Name not known on this computer yet".to_owned()),
         };
         let copy = id.clone();
         let (owner, key) = (plugin.to_owned(), setting.key.clone());
         let rest: Vec<String> = ids.iter().filter(|other| *other != id).cloned().collect();
         ModalRow {
            title,
            detail: Some(detail),
            avatar: None,
            buttons: vec![
               page_button("Copy ID", false, move || {
                  run(
                     Action::CopyText(copy.clone(), "Copied the ID".to_owned()),
                     ptr::null_mut(),
                     ptr::null_mut(),
                  );
               }),
               ModalButton {
                  label:    "Remove".to_owned(),
                  danger:   true,
                  primary:  false,
                  on_press: Arc::new(move || {
                     phoenix_runtime::set_setting(
                        &owner,
                        &key,
                        Chosen::Text(phoenix_runtime::join_ids(&rest)),
                     );
                     refresh(&owner);
                  }),
               },
            ],
         }
      })
      .collect();
   let (empty, placeholder) = match kind {
      IdKind::Users => ("No users added yet.", "Paste a user ID"),
      IdKind::Channels => ("No channels added yet.", "Paste a channel ID"),
      IdKind::Servers => ("No servers added yet.", "Paste a server ID"),
      IdKind::Any => ("Nothing added yet.", "Paste an ID"),
   };
   let typed = field.clone();
   let (owner, key, cleared) = (plugin.to_owned(), setting.key.clone(), field.clone());
   vec![
      ModalSection::Rows {
         title: Some(setting.title.clone()),
         description: setting.description.clone(),
         rows,
         empty: Some(empty.to_owned()),
      },
      ModalSection::AddField {
         id: field,
         placeholder,
         on_change: Arc::new(move |text| {
            DRAFTS
               .lock()
               .unwrap_or_else(PoisonError::into_inner)
               .insert(typed.clone(), text);
         }),
         add: page_button("Add", true, move || {
            let draft = DRAFTS
               .lock()
               .unwrap_or_else(PoisonError::into_inner)
               .get(&cleared)
               .cloned()
               .unwrap_or_default();
            let added = phoenix_runtime::split_ids(&draft);
            if added.is_empty() || !added.iter().all(|id| phoenix_runtime::valid_id(id)) {
               phoenix_ui_desktop::toast("That isn't a valid ID");
               return;
            }
            let Some(current) = phoenix_runtime::plugins()
               .into_iter()
               .find(|info| info.name == owner)
               .and_then(|info| info.settings.into_iter().find(|setting| setting.key == key))
               .and_then(|setting| {
                  match setting.control {
                     Control::Text(text) => Some(text),
                     _ => None,
                  }
               })
            else {
               return;
            };
            let mut ids = phoenix_runtime::split_ids(&current);
            let before = ids.len();
            for id in added {
               if !ids.contains(&id) {
                  ids.push(id);
               }
            }
            if ids.len() == before {
               phoenix_ui_desktop::toast("That ID is already in the list");
            } else {
               phoenix_runtime::set_setting(&owner, &key, Chosen::Text(phoenix_runtime::join_ids(&ids)));
            }
            DRAFTS
               .lock()
               .unwrap_or_else(PoisonError::into_inner)
               .remove(&cleared);
            crate::modal::clear_page_field(&cleared);
            refresh(&owner);
         }),
      },
   ]
}

fn setting_section(plugin: &str, setting: &phoenix_runtime::Setting) -> ModalSection {
   let title = |shown: Option<&str>| {
      let mut line = setting.title.clone();
      for part in [setting.description.as_deref(), shown]
         .into_iter()
         .flatten()
      {
         if !part.is_empty() {
            line.push_str(" · ");
            line.push_str(part);
         }
      }
      Some(line)
   };
   let (plugin, key) = (plugin.to_owned(), setting.key.clone());
   match &setting.control {
      Control::Switch(checked) => {
         ModalSection::Switch {
            id:          format!("velacord-set-{plugin}-{key}"),
            label:       setting.title.clone(),
            description: setting.description.clone(),
            checked:     *checked,
            on_toggle:   Arc::new(move |on| {
               phoenix_runtime::set_setting(&plugin, &key, Chosen::Switch(on));
               refresh(&plugin);
            }),
         }
      },
      Control::Select { options, chosen } => {
         select_section(&plugin, &key, setting, options, Picked::One(chosen))
      },
      Control::Multi { options, chosen } => {
         select_section(&plugin, &key, setting, options, Picked::Many(chosen))
      },
      Control::Button => {
         ModalSection::Buttons {
            title:   setting.description.clone(),
            buttons: vec![page_button(&setting.title, false, move || {
               phoenix_runtime::press(&plugin, &key);
            })],
         }
      },
      Control::Notice { danger } => {
         ModalSection::Notice {
            title:  setting.title.clone(),
            text:   setting.description.clone().unwrap_or_default(),
            danger: *danger,
         }
      },
      Control::Text(value) => {
         ModalSection::Field {
            id:          format!("velacord-set-{plugin}-{key}"),
            label:       setting.title.clone(),
            description: setting.description.clone(),
            initial:     value.clone(),
            multiline:   setting.multiline,
            on_change:   Arc::new(move |text| {
               phoenix_runtime::set_setting(&plugin, &key, Chosen::Text(text));
            }),
         }
      },
      Control::Number(value) => {
         ModalSection::Field {
            id:          format!("velacord-set-{plugin}-{key}"),
            label:       setting.title.clone(),
            description: setting.description.clone(),
            initial:     value.to_string(),
            multiline:   false,
            on_change:   Arc::new(move |text| {
               if let Ok(number) = text.trim().parse::<f64>()
                  && number.is_finite()
               {
                  phoenix_runtime::set_setting(&plugin, &key, Chosen::Number(number));
               }
            }),
         }
      },
      Control::Secret(value) => {
         let shown = if value.is_empty() { "not set" } else { "set" };
         let reopen = plugin.clone();
         let field = SettingField {
            plugin,
            key,
            title: setting.title.clone(),
            then: Some(Arc::new(move || refresh(&reopen))),
         };
         ModalSection::Buttons {
            title:   title(Some(shown)),
            buttons: vec![page_button("Edit", false, move || {
               crate::modal::open_setting_editor(field.clone());
            })],
         }
      },
   }
}

#[derive(Clone, Copy)]
enum Picked<'a> {
   One(&'a str),
   Many(&'a [String]),
}

impl Picked<'_> {
   fn has(self, value: &str) -> bool {
      match self {
         Self::One(chosen) => chosen == value,
         Self::Many(chosen) => chosen.iter().any(|picked| picked == value),
      }
   }
}

fn select_section(
   plugin: &str,
   key: &str,
   setting: &phoenix_runtime::Setting,
   options: &[phoenix_runtime::Choice],
   picked: Picked<'_>,
) -> ModalSection {
   let this = (plugin.to_owned(), key.to_owned());
   let (opened, open) = {
      let open = OPEN_SELECT.lock().unwrap_or_else(PoisonError::into_inner);
      (open.opened, open.select.as_ref() == Some(&this))
   };
   let labels: Vec<&str> = options
      .iter()
      .filter(|option| picked.has(&option.value))
      .map(|option| option.label.as_str())
      .collect();
   let shown = match (picked, labels.as_slice()) {
      (Picked::One(chosen), []) => chosen.to_owned(),
      (Picked::Many(_), []) => "None".to_owned(),
      (_, [one]) => (*one).to_owned(),
      (_, [first, second]) => format!("{first}, {second}"),
      (_, [first, rest @ ..]) => format!("{first} and {} more", rest.len()),
   };
   let many = matches!(picked, Picked::Many(_));
   let options = options
      .iter()
      .map(|option| {
         let (plugin, key, value) = (plugin.to_owned(), key.to_owned(), option.value.clone());
         let pick: OnPress = Arc::new(move || {
            if !many {
               let mut open = OPEN_SELECT.lock().unwrap_or_else(PoisonError::into_inner);
               if open
                  .select
                  .as_ref()
                  .is_some_and(|(owner, open_key)| *owner == plugin && *open_key == key)
               {
                  open.select = None;
               }
               drop(open);
            }
            if let Some(next) = phoenix_runtime::plugins()
               .into_iter()
               .find(|info| info.name == plugin)
               .and_then(|info| info.settings.into_iter().find(|setting| setting.key == key))
               .and_then(|setting| {
                  let (Control::Select { options, .. } | Control::Multi { options, .. }) =
                     &setting.control
                  else {
                     return None;
                  };
                  let at = options.iter().position(|choice| choice.value == value)?;
                  setting.control.pick(at)
               })
            {
               phoenix_runtime::set_setting(&plugin, &key, next);
            }
            refresh(&plugin);
         });
         (option.label.clone(), picked.has(&option.value), pick)
      })
      .collect();
   ModalSection::Select {
      id: format!("velacord-set-{plugin}-{key}"),
      label: setting.title.clone(),
      description: setting.description.clone(),
      chosen: shown,
      open,
      checks: many,
      toggle: Arc::new(move || {
         let mut open = OPEN_SELECT.lock().unwrap_or_else(PoisonError::into_inner);
         if open.opened != opened {
            return;
         }
         open.select = if open.select.as_ref() == Some(&this) {
            None
         } else {
            Some(this.clone())
         };
         drop(open);
         refresh(&this.0);
      }),
      options,
   }
}
