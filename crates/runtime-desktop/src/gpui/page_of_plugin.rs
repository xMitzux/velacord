use std::{
   collections::HashMap,
   sync::{
      Arc,
      LazyLock,
      Mutex,
   },
   thread,
};

use phoenix_runtime::{
   Choice,
   Chosen,
   Control,
   IdKind,
   PluginFacts,
   Setting,
   display::display_name,
   join_ids,
   split_ids,
   valid_id,
   wasm::MEMORY_CAP,
};
use phoenix_ui_desktop::toast;

use super::{
   actions::Click,
   catalog::Support,
   commands,
   people,
   plugins::{
      Context,
      Facts,
   },
   toolkit::can_take_extras,
   words,
};
use crate::{
   modal::{
      self,
      DialogButton,
      DialogSection,
      FieldForSetting,
      ModalRow,
      PageDialogSpec,
      WhenPressed,
   },
   switches::locked,
};

const GREEN: u32 = 0x23_A5_5A;
const BLUE: u32 = 0x58_65_F2;
const RED: u32 = 0xDA_37_3C;

#[derive(Clone, PartialEq, Eq)]
struct Entry {
   plugin: String,
   key:    String,
}

struct Page {
   plugin:  String,
   id:      u64,
   opening: u64,
   menu:    Option<Entry>,
}

static PAGE: Mutex<Page> = Mutex::new(Page {
   plugin:  String::new(),
   id:      0,
   opening: 0,
   menu:    None,
});

static TYPED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

pub(super) fn open(name: &str, at: Click) {
   if !can_take_extras() {
      log::warn!("plugin page: this build can't draw text here, {name} stays closed");
      return;
   }
   modal::fill_fields_again();
   {
      let mut page = locked(&PAGE);
      page.opening += 1;
      page.menu = None;
   }
   let Some(spec) = spec(name) else {
      return;
   };
   modal::prepare_page(&spec, at.app, at.window);
   let id = modal::open_page(spec);
   let mut page = locked(&PAGE);
   name.clone_into(&mut page.plugin);
   page.id = id;
}

fn shown_as(name: &str) -> Option<u64> {
   let page = locked(&PAGE);
   (page.plugin == name).then_some(page.id)
}

fn refresh(name: &str) {
   if let Some(id) = shown_as(name)
      && let Some(spec) = spec(name)
   {
      modal::swap_page(id, spec);
   }
   redraw();
}

fn redraw() {
   use crate::redraw::{
      Target,
      redraw_somehow,
   };
   redraw_somehow(&[Target::Settings, Target::Overlays]);
}

fn find(name: &str) -> Option<PluginFacts> {
   let all = phoenix_runtime::plugins();
   all.into_iter().find(|plugin| plugin.name == name)
}

fn button(label: &str, on_press: impl Fn() + Send + Sync + 'static) -> DialogButton {
   DialogButton {
      label:    label.to_owned(),
      danger:   false,
      primary:  false,
      on_press: Arc::new(on_press),
   }
}

impl DialogButton {
   const fn main(mut self) -> Self {
      self.primary = true;
      self
   }

   const fn risky(mut self) -> Self {
      self.danger = true;
      self
   }
}

fn copy_button(label: &str, text: String, done: String) -> DialogButton {
   button(label, move || commands::copy(&text, &done))
}

fn notice(title: &str, text: &str) -> DialogSection {
   DialogSection::Notice {
      title:  title.to_owned(),
      text:   text.to_owned(),
      danger: false,
   }
}

fn own_risk(text: &str) -> DialogSection {
   DialogSection::Notice {
      title:  words::OWN_RISK.to_owned(),
      text:   text.to_owned(),
      danger: true,
   }
}

fn paragraph(title: &str, text: String) -> DialogSection {
   DialogSection::Text {
      title: Some(title.to_owned()),
      text,
   }
}

fn given(text: Option<&String>) -> Option<&str> {
   text.map(String::as_str).filter(|text| !text.is_empty())
}

fn spec(name: &str) -> Option<PageDialogSpec> {
   let all = phoenix_runtime::plugins();
   let plugin = all.iter().find(|plugin| plugin.name == name)?;
   let facts = Context::gather(&all).facts(plugin);
   let about = given(plugin.header.description.as_ref()).map(|about| {
      DialogSection::Text {
         title: None,
         text:  about.to_owned(),
      }
   });
   let problem = facts.problem.as_deref();
   let mut sections = vec![DialogSection::Badges(badges(plugin, &facts))];
   sections.extend(plugin.state.supported().then(|| main_switch(plugin)));
   sections.extend(about);
   sections.extend(plugin.header.risk.as_deref().map(own_risk));
   sections.extend(problem.map(|problem| trouble(problem, plugin.state.error())));
   if facts.restart {
      let text = "Discord has to restart before this plugin uses your changes.";
      let restart = button("Restart now", || {
         thread::spawn(commands::restart_discord);
      });
      sections.push(notice("Restart needed", text));
      sections.push(DialogSection::Buttons {
         title:   None,
         buttons: vec![restart.main()],
      });
   }
   sections.push(made_by(plugin, &facts));
   sections.extend(settings(plugin));
   sections.push(paragraph("What it can do", reach(plugin)));
   let peak = phoenix_runtime::memory_peak(name);
   sections.extend(peak.map(|peak| paragraph("Memory", memory(peak))));
   sections.push(DialogSection::Footer(footer(plugin, &facts)));
   Some(PageDialogSpec {
      title: display_name(name),
      sections,
   })
}

fn main_switch(plugin: &PluginFacts) -> DialogSection {
   let name = plugin.name.clone();
   let checked = plugin.state.is_on();
   let about = if checked {
      "It is on. Turn it off any time."
   } else {
      "It is off. Turn it on to use it."
   };
   DialogSection::Switch {
      id: format!("velacord-page-toggle-{name}"),
      label: "Use this plugin".to_owned(),
      description: Some(about.to_owned()),
      checked,
      on_toggle: Arc::new(move |on| {
         phoenix_runtime::set_enabled(&name, on);
         refresh(&name);
      }),
   }
}

fn trouble(problem: &str, error: Option<&str>) -> DialogSection {
   let stop = if problem.ends_with('.') { "" } else { "." };
   let details = error
      .and_then(words::error_details)
      .map(|details| format!("\nDetails: {details}"));
   DialogSection::Notice {
      title:  "This plugin is not working right now".to_owned(),
      text:   format!("{problem}{stop}{}", details.unwrap_or_default()),
      danger: true,
   }
}

fn badges(plugin: &PluginFacts, facts: &Facts) -> Vec<(String, Option<u32>)> {
   let header = &plugin.header;
   let version = given(header.version.as_ref()).map(|version| format!("Version {version}"));
   let state = if facts.problem.is_some() {
      ("Not working", Some(RED))
   } else if plugin.state.is_on() {
      ("On", Some(GREEN))
   } else {
      ("Off", None)
   };
   let is_partial = Support::of(&plugin.name, &header.platform) == Support::Partial;
   let rest = [
      (true, state),
      (facts.new, ("New", Some(GREEN))),
      (header.default_off, ("Off by default", None)),
      (header.restart, ("Needs a restart", None)),
      (is_partial, ("Partly works on desktop", None)),
      (facts.yours, ("Your plugin", Some(BLUE))),
   ];
   let rest = rest
      .into_iter()
      .filter(|(is_shown, _)| *is_shown)
      .map(|(_, (label, color))| (label.to_owned(), color));
   version
      .map(|version| (version, None))
      .into_iter()
      .chain(rest)
      .collect()
}

fn made_by(plugin: &PluginFacts, facts: &Facts) -> DialogSection {
   let author = plugin.header.author.as_deref().map(str::trim);
   let author = author.filter(|author| !author.is_empty());
   let someone = |title: &str, detail: &str| {
      let row = ModalRow {
         title:   title.to_owned(),
         detail:  Some(detail.to_owned()),
         avatar:  None,
         buttons: Vec::new(),
      };
      (None, vec![row])
   };
   let (description, rows) = match author {
      None if facts.yours => {
         let detail = "You added this plugin yourself. It only lives on this computer.";
         someone("Unknown author", detail)
      },
      Some(author) if !people::by_team(Some(author)) => {
         someone(author, "Made outside the Velacord team")
      },
      _ => {
         let team = people::TEAM.iter();
         let team = team.map(|member| teammate(member, &plugin.name));
         (Some(format!("The {}", people::TEAM_NAME)), team.collect())
      },
   };
   DialogSection::Rows {
      title: Some("Made by".to_owned()),
      description,
      rows,
      empty: None,
   }
}

fn teammate(member: &people::Member, plugin: &str) -> ModalRow {
   let plugin = plugin.to_owned();
   let people::Profile {
      name,
      handle,
      avatar,
   } = people::profile(member, move || refresh(&plugin));
   let role = member.role.label();
   let detail = handle.map_or_else(|| role.to_owned(), |handle| format!("{role} · @{handle}"));
   let done = format!("{name}'s user ID is in your clipboard");
   ModalRow {
      title:   name,
      detail:  Some(detail),
      avatar:  Some(avatar),
      buttons: vec![copy_button("Copy user ID", member.id.to_string(), done)],
   }
}

fn megabytes(bytes: usize) -> String {
   let kilobytes = u32::try_from(bytes / 1024).unwrap_or(u32::MAX);
   let megabytes = f64::from(kilobytes) / 1024.0;
   let places = usize::from(megabytes < 10.0);
   format!("{megabytes:.places$} MB")
}

fn memory(peak: usize) -> String {
   let [peak, most] = [peak, MEMORY_CAP].map(megabytes);
   format!(
      "Used up to {peak} since Discord started. If it ever needs more than {most}, Velacord stops \
       it so Discord stays fast."
   )
}

fn reach(plugin: &PluginFacts) -> String {
   let lines = plugin.permissions.iter().map(|&permission| {
      let warning = if words::permission_is_risky(permission) {
         " (powerful, only turn on if you trust it)"
      } else {
         ""
      };
      format!("\u{2022} {}{warning}", words::permission(permission))
   });
   let lines: Vec<String> = lines.collect();
   if lines.is_empty() {
      "Nothing special. It needs no extra access.".to_owned()
   } else {
      lines.join("\n")
   }
}

fn footer(plugin: &PluginFacts, facts: &Facts) -> Vec<DialogButton> {
   let reload = (plugin.state.is_on() && plugin.installed).then(|| {
      let name = plugin.name.clone();
      button("Reload", move || {
         phoenix_runtime::reload(&name);
         refresh(&name);
      })
   });
   let uninstall = (!phoenix_runtime::ships(&plugin.name)).then(|| {
      let (name, yours) = (plugin.name.clone(), facts.yours);
      button("Uninstall", move || {
         if let Some(id) = shown_as(&name) {
            modal::take_page_down(id);
         }
         commands::uninstall(name.clone(), yours);
      })
      .risky()
   });
   reload.into_iter().chain(uninstall).collect()
}

fn settings(plugin: &PluginFacts) -> Vec<DialogSection> {
   if plugin.settings.is_empty() {
      return Vec::new();
   }
   if !plugin.state.is_on() {
      let text = "Turn this plugin on to change its settings.";
      return vec![notice("Settings", text)];
   }
   let sections = plugin.settings.iter().flat_map(|setting| {
      let entry = Entry {
         plugin: plugin.name.clone(),
         key:    setting.key.clone(),
      };
      entry.sections(setting)
   });
   sections.collect()
}

impl Entry {
   fn id(&self, kind: &str) -> String {
      format!("velacord-{kind}-{}-{}", self.plugin, self.key)
   }

   fn now(&self) -> Option<Control> {
      let settings = find(&self.plugin)?.settings;
      let setting = settings
         .into_iter()
         .find(|setting| setting.key == self.key)?;
      Some(setting.control)
   }

   fn set(&self, value: Chosen) {
      phoenix_runtime::set_setting(&self.plugin, &self.key, value);
   }

   fn refresh(&self) {
      refresh(&self.plugin);
   }

   fn sections(self, setting: &Setting) -> Vec<DialogSection> {
      match (&setting.control, setting.ids) {
         (Control::Text(text), Some(kind)) => self.id_list(setting, &split_ids(text), kind),
         _ => vec![self.section(setting)],
      }
   }

   fn section(self, setting: &Setting) -> DialogSection {
      let title = setting.title.clone();
      let description = setting.description.clone();
      match &setting.control {
         Control::Switch(checked) => {
            DialogSection::Switch {
               id: self.id("set"),
               label: title,
               description,
               checked: *checked,
               on_toggle: Arc::new(move |on| {
                  self.set(Chosen::Switch(on));
                  self.refresh();
               }),
            }
         },
         Control::Select { options, chosen } => {
            let chosen = Picked::One(chosen);
            self.menu(setting, options, chosen)
         },
         Control::Multi { options, chosen } => {
            let chosen = Picked::Many(chosen);
            self.menu(setting, options, chosen)
         },
         Control::Text(text) => {
            let (id, multiline) = (self.id("set"), setting.multiline);
            DialogSection::Field {
               id,
               label: title,
               description,
               initial: text.clone(),
               multiline,
               on_change: Arc::new(move |text| self.set(Chosen::Text(text))),
            }
         },
         Control::Number(number) => {
            DialogSection::Field {
               id: self.id("set"),
               label: title,
               description,
               initial: number.to_string(),
               multiline: false,
               on_change: Arc::new(move |text| {
                  if let Some(number) = finite(&text) {
                     self.set(Chosen::Number(number));
                  }
               }),
            }
         },
         Control::Button => {
            DialogSection::Buttons {
               title:   description,
               buttons: vec![button(&title, move || {
                  phoenix_runtime::press(&self.plugin, &self.key);
               })],
            }
         },
         Control::Notice { danger } => {
            DialogSection::Notice {
               title,
               text: description.unwrap_or_default(),
               danger: *danger,
            }
         },
         Control::Secret(secret) => self.secret(setting, secret),
      }
   }

   fn secret(self, setting: &Setting, secret: &str) -> DialogSection {
      let state = if secret.is_empty() { "not set" } else { "set" };
      let about = given(setting.description.as_ref());
      let title: Vec<&str> = [Some(setting.title.as_str()), about, Some(state)]
         .into_iter()
         .flatten()
         .collect();
      let title = title.join(" · ");
      let edited = self.clone();
      let field = FieldForSetting {
         plugin: self.plugin,
         key:    self.key,
         title:  setting.title.clone(),
         then:   Some(Arc::new(move || edited.refresh())),
      };
      DialogSection::Buttons {
         title:   Some(title),
         buttons: vec![button("Edit", move || {
            modal::open_setting_editor(field.clone());
         })],
      }
   }

   fn menu(self, setting: &Setting, options: &[Choice], picked: Picked<'_>) -> DialogSection {
      let (opening, open) = {
         let page = locked(&PAGE);
         (page.opening, page.menu.as_ref() == Some(&self))
      };
      let checks = matches!(picked, Picked::Many(_));
      let option = |option: &Choice| {
         let (entry, value) = (self.clone(), option.value.clone());
         let pick: WhenPressed = Arc::new(move || entry.pick(&value, checks));
         (option.label.clone(), picked.has(&option.value), pick)
      };
      DialogSection::Select {
         id: self.id("set"),
         label: setting.title.clone(),
         description: setting.description.clone(),
         chosen: picked.summary(options),
         open,
         checks,
         options: options.iter().map(option).collect(),
         toggle: Arc::new(move || self.turn_menu(opening)),
      }
   }

   fn pick(&self, value: &str, stays_open: bool) {
      if !stays_open {
         let mut page = locked(&PAGE);
         if page.menu.as_ref() == Some(self) {
            page.menu = None;
         }
      }
      let picked = self.now().and_then(|control| {
         let (Control::Select { options, .. } | Control::Multi { options, .. }) = &control else {
            return None;
         };
         let at = options.iter().position(|option| option.value == value)?;
         control.pick(at)
      });
      if let Some(picked) = picked {
         self.set(picked);
      }
      self.refresh();
   }

   fn turn_menu(&self, opening: u64) {
      {
         let mut page = locked(&PAGE);
         if page.opening != opening {
            return;
         }
         let is_open = page.menu.as_ref() == Some(self);
         page.menu = (!is_open).then(|| self.clone());
      }
      self.refresh();
   }

   fn id_list(self, setting: &Setting, ids: &[String], kind: IdKind) -> Vec<DialogSection> {
      let (empty, placeholder) = match kind {
         IdKind::Users => ("No users added yet.", "Paste a user ID"),
         IdKind::Channels => ("No channels added yet.", "Put a channel ID here"),
         IdKind::Servers => ("No servers added yet.", "Paste a server ID"),
         IdKind::Any => ("This list is empty.", "Paste an ID"),
      };
      let rows = ids.iter().map(|id| self.id_row(id, ids, kind)).collect();
      let list = DialogSection::Rows {
         title: Some(setting.title.clone()),
         description: setting.description.clone(),
         rows,
         empty: Some(empty.to_owned()),
      };
      let id = self.id("ids");
      let field = id.clone();
      let add = DialogSection::AddField {
         id: id.clone(),
         placeholder,
         on_change: Arc::new(move |text| {
            locked(&TYPED).insert(field.clone(), text);
         }),
         add: button("Add", move || self.add_typed(&id)).main(),
      };
      vec![list, add]
   }

   fn id_row(&self, id: &str, all: &[String], kind: IdKind) -> ModalRow {
      let entry = self.clone();
      let name = people::id_name(kind, id, move || entry.refresh());
      let unknown = || {
         let detail = "Name not known on this computer yet";
         (id.to_owned(), detail.to_owned())
      };
      let (title, detail) = name.map_or_else(unknown, |name| (name, format!("ID {id}")));
      let others: Vec<String> = all.iter().filter(|other| *other != id).cloned().collect();
      let others = join_ids(&others);
      let entry = self.clone();
      let remove = button("Remove", move || {
         entry.set(Chosen::Text(others.clone()));
         entry.refresh();
      });
      let copy = copy_button("Copy ID", id.to_owned(), "Copied the ID".to_owned());
      ModalRow {
         title,
         detail: Some(detail),
         avatar: None,
         buttons: vec![copy, remove.risky()],
      }
   }

   fn add_typed(&self, field: &str) {
      let typed = locked(&TYPED).get(field).cloned().unwrap_or_default();
      let Some(new) = ids_from_text(&typed) else {
         toast("That isn't a valid ID");
         return;
      };
      let Some(Control::Text(kept)) = self.now() else {
         return;
      };
      match with_new_ids(&kept, new) {
         Some(ids) => self.set(Chosen::Text(ids)),
         None => toast("That ID is already in the list"),
      }
      locked(&TYPED).remove(field);
      modal::clear_page_field(field);
      self.refresh();
   }
}

fn finite(text: &str) -> Option<f64> {
   let number: f64 = text.trim().parse().ok()?;
   number.is_finite().then_some(number)
}

fn ids_from_text(text: &str) -> Option<Vec<String>> {
   let ids = split_ids(text);
   let are_valid = !ids.is_empty() && ids.iter().all(|id| valid_id(id));
   are_valid.then_some(ids)
}

fn with_new_ids(kept: &str, new: Vec<String>) -> Option<String> {
   let mut ids = split_ids(kept);
   let before = ids.len();
   for id in new {
      if !ids.contains(&id) {
         ids.push(id);
      }
   }
   (ids.len() > before).then(|| join_ids(&ids))
}

#[derive(Clone, Copy)]
enum Picked<'a> {
   Many(&'a [String]),
   One(&'a str),
}

impl Picked<'_> {
   fn has(self, value: &str) -> bool {
      match self {
         Self::One(picked) => picked == value,
         Self::Many(picked) => picked.iter().any(|picked| picked == value),
      }
   }

   fn summary(self, options: &[Choice]) -> String {
      let mut labels = options
         .iter()
         .filter(|option| self.has(&option.value))
         .map(|option| option.label.as_str());
      let Some(first) = labels.next() else {
         return match self {
            Self::One(picked) => picked.to_owned(),
            Self::Many(_) => "None".to_owned(),
         };
      };
      let rest: Vec<&str> = labels.collect();
      match rest[..] {
         [] => first.to_owned(),
         [second] => format!("{first}, {second}"),
         _ => format!("{first} and {} more", rest.len()),
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const FIRST: &str = "167646770556305408";
   const SECOND: &str = "267646770556305408";

   fn options() -> [Choice; 3] {
      ["a", "b", "c"].map(|value| {
         Choice {
            label: value.to_uppercase(),
            value: value.to_owned(),
         }
      })
   }

   #[test]
   fn a_menu_says_what_is_picked() {
      let options = options();
      let many = |picked: &[&str]| {
         let picked: Vec<String> = picked.iter().map(|&value| value.to_owned()).collect();
         Picked::Many(&picked).summary(&options)
      };
      assert_eq!(Picked::One("b").summary(&options), "B");
      assert_eq!(Picked::One("gone").summary(&options), "gone");
      assert_eq!(many(&[]), "None");
      assert_eq!(many(&["c"]), "C");
      assert_eq!(many(&["c", "a"]), "A, C");
      assert_eq!(many(&["c", "a", "b"]), "A and 2 more");
   }

   #[test]
   fn only_new_ids_are_added() {
      assert_eq!(ids_from_text(""), None);
      assert_eq!(ids_from_text("12"), None);
      assert_eq!(ids_from_text(&format!("{FIRST} name")), None);
      let typed = ids_from_text(&format!("{FIRST}, {SECOND}")).unwrap();
      assert_eq!(typed, [FIRST, SECOND]);
      let both = format!("{FIRST},{SECOND}");
      assert_eq!(with_new_ids(FIRST, typed.clone()), Some(both.clone()));
      assert_eq!(with_new_ids(&both, typed), None);
   }

   #[test]
   fn memory_is_told_in_megabytes() {
      assert_eq!(megabytes(1024 * 1024 * 3 / 2), "1.5 MB");
      assert_eq!(megabytes(1024 * 1024 * 48), "48 MB");
      assert_eq!(megabytes(0), "0.0 MB");
   }

   #[test]
   fn a_problem_ends_like_a_sentence() {
      for problem in ["It broke", "It broke."] {
         let DialogSection::Notice { text, danger, .. } = trouble(problem, None) else {
            panic!("not a notice");
         };
         assert!(danger);
         assert_eq!(text, "It broke.");
      }
   }

   #[test]
   fn a_number_has_to_be_finite() {
      assert_eq!(finite(" 1.5 "), Some(1.5));
      assert_eq!(finite("inf"), None);
      assert_eq!(finite("one"), None);
   }
}
