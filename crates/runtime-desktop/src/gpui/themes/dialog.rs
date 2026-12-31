use std::{
   collections::BTreeMap,
   sync::{
      Arc,
      Mutex,
      MutexGuard,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   thread,
};

use phoenix_runtime::{
   Align,
   DialogSize,
   EntryInSelect,
   KindOfPage,
   NodeOnPage,
   PageCommand,
   PageTouch,
   Platform as _,
   Space,
   TextStyle,
};
use phoenix_themes::{
   Knob,
   KnobKind,
   Picked,
   ThemePlan,
   load_theme,
   params::{
      parse_hex,
      to_hex,
   },
};
use serde_json::{
   Number,
   Value,
};

use super::report;
use crate::{
   looks,
   mana_theme,
   modal::{
      self,
      DialogButton,
      DialogSection,
      PageDialogSpec,
   },
   switches::locked,
};

const KEYS_PER_SETTING: u32 = 8;
const LABEL_KEY: u32 = 4;
const CONTROL_KEY: u32 = 1;
const ROW_KEY: u32 = 2;
const SAMPLE_KEY: u32 = 3;

struct Dialog {
   page:   u64,
   tree:   u64,
   file:   String,
   title:  String,
   params: Vec<Knob>,
   picked: Picked,
}

struct Unsaved {
   picked: BTreeMap<String, Picked>,
   asked:  bool,
   saving: bool,
}

static DIALOG: Mutex<Option<Dialog>> = Mutex::new(None);
static TURN: Mutex<()> = Mutex::new(());
static WRITING: Mutex<()> = Mutex::new(());
static UNSAVED: Mutex<Unsaved> = Mutex::new(Unsaved {
   picked: BTreeMap::new(),
   asked:  false,
   saving: false,
});

fn following_tree() -> u64 {
   static NEXT: AtomicU64 = AtomicU64::new(1 << 62);
   NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) fn open(file: &str) {
   if let Err(err) = try_open(file) {
      report(Err(err));
   }
}

fn read_params(file: &str) -> Result<(String, Vec<Knob>), String> {
   let spec = load_theme(&looks::theme_folder(), file)
      .and_then(|css| ThemePlan::parse_file(file, &css))
      .map_err(|err| format!("Reading {file}: {err}"))?;
   let meta = spec.meta;
   if meta.params.is_empty() {
      return Err(format!("{file} comes without settings"));
   }
   let title = if meta.name.is_empty() {
      file.to_owned()
   } else {
      meta.name
   };
   Ok((title, meta.params))
}

fn try_open(file: &str) -> Result<(), String> {
   if !modal::hooked() {
      return Err("This Discord build has no dialogs, and theme settings need one".to_owned());
   }
   let (title, params) = read_params(file)?;
   let turn = locked(&TURN);
   if !looks::theme_folder().join(file).is_file() {
      return Err(format!("{file} no longer exists"));
   }
   let unsaved = locked(&UNSAVED).picked.get(file).cloned();
   let tree = following_tree();
   let mut dialog = Dialog {
      page: 0,
      tree,
      file: file.to_owned(),
      title,
      params,
      picked: unsaved.unwrap_or_else(|| mana_theme::values_of_theme(file)),
   };
   modal::fill_fields_again();
   dialog.page = modal::open_page_instead_of(dialog.spec(), Some(Arc::new(move || closed(tree))));
   let before = locked(&DIALOG).replace(dialog);
   drop(turn);
   if let Some(before) = before {
      modal::recycle_page(before.tree);
   }
   Ok(())
}

pub(super) fn forget(
   file: &str,
   delete: impl FnOnce() -> Result<(), String>,
) -> Result<Result<(), String>, String> {
   let turn = locked(&TURN);
   let shown = locked(&DIALOG).take_if(|dialog| dialog.file == file);
   if let Some(shown) = shown {
      modal::take_page_down(shown.page);
      modal::recycle_page(shown.tree);
   }
   let forgotten = {
      let _writing = locked(&WRITING);
      locked(&UNSAVED).picked.remove(file);
      if mana_theme::values_of_theme(file).is_empty() {
         Ok(())
      } else {
         mana_theme::keep_theme_values(file, Picked::new()).inspect_err(|_| {
            locked(&UNSAVED)
               .picked
               .insert(file.to_owned(), Picked::new());
         })
      }
   };
   let deleted = delete();
   drop(turn);
   if forgotten.is_err() {
      plan_saving();
   }
   deleted.map(|()| forgotten)
}

fn shown(tree: u64) -> Option<MutexGuard<'static, Option<Dialog>>> {
   let dialog = locked(&DIALOG);
   let is_shown = dialog.as_ref().is_some_and(|dialog| dialog.tree == tree);
   is_shown.then_some(dialog)
}

fn closed(tree: u64) {
   if let Some(mut dialog) = shown(tree) {
      *dialog = None;
   }
   modal::recycle_page(tree);
   if !locked(&UNSAVED).picked.is_empty() {
      plan_saving();
   }
}

fn done(tree: u64) {
   let page = shown(tree).and_then(|dialog| dialog.as_ref().map(|dialog| dialog.page));
   if let Some(page) = page {
      modal::take_page_down(page);
   }
   closed(tree);
}

fn change(tree: u64, is_reset: bool, change: impl FnOnce(&mut Dialog) -> bool) {
   let Some(mut held) = shown(tree) else {
      return;
   };
   let Some(dialog) = held.as_mut() else {
      return;
   };
   if !change(dialog) {
      return;
   }
   locked(&UNSAVED)
      .picked
      .insert(dialog.file.clone(), dialog.picked.clone());
   let (page, spec) = (dialog.page, dialog.spec());
   drop(held);
   if is_reset {
      modal::fill_fields_again();
   }
   modal::swap_page(page, spec);
   plan_saving();
}

fn plan_saving() {
   let mut unsaved = locked(&UNSAVED);
   unsaved.asked = true;
   if !unsaved.saving {
      unsaved.saving = true;
      drop(unsaved);
      thread::spawn(save_until_quiet);
   }
}

fn save_until_quiet() {
   const PAUSE: std::time::Duration = std::time::Duration::from_millis(150);
   loop {
      thread::sleep(PAUSE);
      locked(&UNSAVED).asked = false;
      store_leftover();
      let mut unsaved = locked(&UNSAVED);
      unsaved.saving = unsaved.asked;
      if !unsaved.saving {
         return;
      }
   }
}

fn store_leftover() {
   let _writing = locked(&WRITING);
   let waiting = locked(&UNSAVED).picked.clone();
   for (file, picked) in waiting {
      match mana_theme::keep_theme_values(&file, picked.clone()) {
         Ok(()) => {
            let mut unsaved = locked(&UNSAVED);
            if unsaved.picked.get(&file) == Some(&picked) {
               unsaved.picked.remove(&file);
            }
         },
         Err(err) => {
            report(Err(format!(
               "the settings of {file} couldn't be saved: {err}"
            )))
         },
      }
   }
}

impl Dialog {
   fn pick(&mut self, event: PageTouch) -> bool {
      let change = self.change_for(event);
      let is_new = change.is_some();
      self.picked.extend(change);
      is_new
   }

   fn change_for(&self, event: PageTouch) -> Option<(String, Value)> {
      let (key, value) = match event {
         PageTouch::Typed(key, text) => (key, Value::String(text)),
         PageTouch::Toggled(key, on) => (key, Value::Bool(on)),
         PageTouch::Pressed(_) | PageTouch::Dismissed => return None,
      };
      let number = (key / KEYS_PER_SETTING).checked_sub(1)?;
      let param = self.params.get(number as usize)?;
      let value = chosen(param, value)?;
      (param.value(&self.picked) != value).then(|| (param.name.clone(), value))
   }

   fn reset(&mut self) -> bool {
      let had_some = !self.picked.is_empty();
      self.picked.clear();
      had_some
   }

   fn spec(&self) -> PageDialogSpec {
      let tree = self.tree;
      let settings = (1..).zip(&self.params).map(|(number, param)| {
         let value = param.value(&self.picked);
         setting(number * KEYS_PER_SETTING, param, &value)
      });
      let root = NodeOnPage {
         children: settings.collect(),
         ..stack(0, Space::Lg)
      };
      let button = |label: &str, primary, on_press| {
         DialogButton {
            label: label.to_owned(),
            danger: false,
            primary,
            on_press,
         }
      };
      let reset = Arc::new(move || change(tree, true, Self::reset));
      let finish = Arc::new(move || done(tree));
      PageDialogSpec {
         title:    self.title.clone(),
         sections: vec![
            DialogSection::Tree {
               page: tree,
               root,
               on_event: Arc::new(move |event| change(tree, false, |dialog| dialog.pick(event))),
            },
            DialogSection::Dialog {
               subtitle: Some(
                  "You see changes immediately, and they're saved for this theme.".to_owned(),
               ),
               size:     DialogSize::Small,
            },
            DialogSection::Footer(vec![
               button("Reset", false, reset),
               button("Done", true, finish),
            ]),
         ],
      }
   }
}

fn chosen(param: &Knob, value: Value) -> Option<Value> {
   let value = match (&param.kind, value) {
      (KnobKind::Number { min, max, .. }, Value::String(text)) => {
         let number = text.trim().parse().ok()?;
         let steps = min.zip(*max).and_then(|(min, max)| Steps::shown(min, max));
         let number = steps.map_or(number, |steps| steps.nearest(number));
         Value::Number(Number::from_f64(number)?)
      },
      (KnobKind::Color { .. }, Value::String(text)) => {
         let text = text.trim();
         let digits = text.strip_prefix('#').unwrap_or(text);
         if digits.len() != 6 {
            return None;
         }
         Value::String(format!("#{digits}"))
      },
      (_, value) => value,
   };
   param.accept(&value)
}

#[derive(Clone, Copy)]
struct Steps {
   min: f64,
   max: f64,
}

impl Steps {
   const COUNT: f64 = 100.0;

   fn shown(min: f64, max: f64) -> Option<Self> {
      let steps = Self { min, max };
      (steps.can_be_told_apart() && has(PageCommand::Slider)).then_some(steps)
   }

   fn size(self) -> f64 {
      (self.max - self.min) / Self::COUNT
   }

   fn can_be_told_apart(self) -> bool {
      let [min, max, step] = [self.min, self.max, self.size()].map(single);
      min.is_finite() && max.is_finite() && min < max && step > 0.0 && min + step > min
   }

   fn nearest(self, number: f64) -> f64 {
      let step = self.size();
      let near = ((number - self.min) / step).round().mul_add(step, self.min);
      let places = [
         places_of(step) + 2,
         written_places(self.min),
         written_places(self.max),
      ];
      let places = places.into_iter().max().unwrap_or_default();
      format!("{near:.places$}").parse().unwrap_or(near)
   }
}

#[expect(clippy::cast_possible_truncation, reason = "the slider wants an f32")]
const fn single(number: f64) -> f32 {
   number as f32
}

fn written_places(number: f64) -> usize {
   let written = number.to_string();
   written
      .split_once('.')
      .map_or(0, |(_, places)| places.len())
}

fn places_of(step: f64) -> usize {
   const MOST: i32 = 400;
   let is_enough = |places: &i32| step * 10.0_f64.powi(*places) >= 1.0;
   if !step.is_finite() || step <= 0.0 {
      return 0;
   }
   let places = (0..MOST).find(is_enough).unwrap_or(MOST);
   usize::try_from(places).unwrap_or(0)
}

fn written(number: f64) -> String {
   const LONG: f64 = 1.0e16;
   const SHORT: f64 = 1.0e-6;
   let is_plain = number == 0.0 || (SHORT..LONG).contains(&number.abs());
   if is_plain {
      number.to_string()
   } else {
      format!("{number:e}")
   }
}

fn has(control: PageCommand) -> bool {
   crate::Desktop.page_command(control).is_ok()
}

const fn node(key: u32, kind: KindOfPage) -> NodeOnPage {
   NodeOnPage {
      key,
      kind,
      children: Vec::new(),
   }
}

const fn stack(key: u32, gap: Space) -> NodeOnPage {
   node(key, KindOfPage::Column {
      gap,
      align: Align::Stretch,
   })
}

const fn label(key: u32, text: String, style: TextStyle) -> NodeOnPage {
   node(key, KindOfPage::Text {
      text,
      style,
      color: None,
   })
}

fn field(key: u32, text: String, placeholder: String) -> NodeOnPage {
   if modal::has_fields() {
      return node(key, KindOfPage::Input {
         text,
         placeholder,
         filled: 0,
         search: false,
         multiline: false,
      });
   }
   let shown = if text.is_empty() { placeholder } else { text };
   let text = format!("{shown} (can't be edited on this Discord build)");
   label(key, text, TextStyle::Muted)
}

fn slider(key: u32, steps: Steps, value: f64) -> NodeOnPage {
   node(key, KindOfPage::Slider {
      min:   single(steps.min),
      max:   single(steps.max),
      step:  single(steps.size()),
      value: single(value),
      marks: Vec::new(),
   })
}

fn color(key: u32, hex: String, usual: [u8; 3]) -> NodeOnPage {
   let [red, green, blue] = parse_hex(&hex).unwrap_or(usual);
   let sample = has(PageCommand::Badge).then(|| {
      node(key + SAMPLE_KEY, KindOfPage::Badge {
         text:  hex.clone(),
         color: Some(u32::from_be_bytes([0, red, green, blue])),
      })
   });
   let field = field(key + CONTROL_KEY, hex, to_hex(usual));
   let row = KindOfPage::Row {
      gap:   Space::Sm,
      align: Align::Center,
      wrap:  false,
   };
   NodeOnPage {
      children: sample.into_iter().chain([field]).collect(),
      ..node(key + ROW_KEY, row)
   }
}

fn choice(key: u32, options: &[String], value: &Value) -> NodeOnPage {
   const FIT_IN_A_ROW: usize = 3;
   let entry = |option: &String| {
      EntryInSelect {
         value: option.clone(),
         label: option.clone(),
      }
   };
   let entries = options.iter().map(entry).collect();
   let selected = value.as_str().map(str::to_owned);
   let kind = if options.len() <= FIT_IN_A_ROW && has(PageCommand::Segmented) {
      KindOfPage::Segmented { entries, selected }
   } else {
      KindOfPage::Select { entries, selected }
   };
   node(key + CONTROL_KEY, kind)
}

fn setting(key: u32, param: &Knob, value: &Value) -> NodeOnPage {
   let control = match &param.kind {
      KnobKind::Switch { .. } => {
         return node(key + CONTROL_KEY, KindOfPage::Toggle {
            label: param.label.clone(),
            on:    value.as_bool().unwrap_or_default(),
         });
      },
      KnobKind::Number { default, min, max } => {
         let steps = min.zip(*max).and_then(|(min, max)| Steps::shown(min, max));
         let number = value.as_f64();
         let typed = || {
            let text = number.map_or_else(String::new, written);
            field(key + CONTROL_KEY, text, written(*default))
         };
         let slid = |steps: Steps| slider(key + CONTROL_KEY, steps, number.unwrap_or(steps.min));
         steps.map_or_else(typed, slid)
      },
      KnobKind::Color { default } => {
         let hex = value.as_str().unwrap_or_default();
         color(key, hex.to_owned(), *default)
      },
      KnobKind::Select { options } => choice(key, options, value),
   };
   let title = label(key + LABEL_KEY, param.label.clone(), TextStyle::Label);
   NodeOnPage {
      children: vec![title, control],
      ..stack(key, Space::Xs)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const fn steps(min: f64, max: f64) -> Steps {
      Steps { min, max }
   }

   fn is_near(one: f64, two: f64) -> bool {
      (one - two).abs() <= two.abs() * f64::EPSILON
   }

   #[test]
   fn very_large_and_very_small_numbers_are_written_short() {
      let numbers = [
         (1.0e40, "1e40"),
         (-5.0e-7, "-5e-7"),
         (1.0e16, "1e16"),
         (1.0e-6, "0.000001"),
         (1.5, "1.5"),
         (0.0, "0"),
      ];
      for (number, text) in numbers {
         assert_eq!(written(number), text);
      }
   }

   #[test]
   fn a_step_needs_enough_places() {
      let places = [0.25, 0.1, 0.001, 1.0, 5.0, 0.0, -1.0, f64::NAN].map(places_of);
      assert_eq!(places, [1, 1, 3, 0, 0, 0, 0, 0]);
      assert_eq!([0.125, 100.0].map(written_places), [3, 0]);
   }

   #[test]
   fn a_slider_gives_the_number_people_see() {
      assert!(is_near(steps(0.0, 1.0).nearest(f64::from(0.3_f32)), 0.3));
      assert!(is_near(steps(0.0, 100.0).nearest(12.2), 12.0));
      assert!(is_near(steps(0.125, 100.125).nearest(1.125), 1.125));
      assert!(is_near(steps(0.0, 1.0e-7).nearest(5.0e-8), 5.0e-8));
   }

   #[test]
   fn a_slider_needs_steps_that_differ() {
      assert!(steps(0.0, 1.0).can_be_told_apart());
      assert!(steps(0.0, 1.0e-8).can_be_told_apart());
      for (min, max) in [(1.0, 1.000_000_01), (0.0, f64::MAX), (1.0, 1.0), (2.0, 1.0)] {
         assert!(!steps(min, max).can_be_told_apart(), "{min} to {max}");
      }
   }

   fn dialog(kind: KnobKind) -> Dialog {
      Dialog {
         page:   1,
         tree:   2,
         file:   "one.theme.css".to_owned(),
         title:  "One".to_owned(),
         params: vec![Knob {
            name: "it".to_owned(),
            label: "It".to_owned(),
            kind,
         }],
         picked: Picked::new(),
      }
   }

   fn typed(text: &str) -> PageTouch {
      PageTouch::Typed(KEYS_PER_SETTING + CONTROL_KEY, text.to_owned())
   }

   #[test]
   fn only_a_real_change_is_kept() {
      let mut dialog = dialog(KnobKind::Color { default: [1, 2, 3] });
      assert!(!dialog.pick(typed("#12")));
      assert!(!dialog.pick(typed("#010203")));
      assert!(dialog.pick(typed(" ff8800 ")));
      assert!(!dialog.pick(typed("#ff8800")));
      assert!(!dialog.pick(PageTouch::Typed(3 * KEYS_PER_SETTING, "#ff8800".to_owned())));
      assert!(!dialog.pick(PageTouch::Typed(0, "#ff8800".to_owned())));
      assert!(!dialog.pick(PageTouch::Dismissed));
      assert_eq!(dialog.picked.len(), 1);
      assert!(dialog.reset());
      assert!(!dialog.reset());
   }

   #[test]
   fn a_number_has_to_be_one() {
      let mut dialog = dialog(KnobKind::Number {
         default: 1.0,
         min:     None,
         max:     None,
      });
      assert!(!dialog.pick(typed("many")));
      assert!(!dialog.pick(typed("inf")));
      assert!(dialog.pick(typed(" 2.5 ")));
      assert_eq!(dialog.picked["it"].as_f64(), Some(2.5));
   }
}
