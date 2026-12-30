use super::{
   Guest,
   bindings::velacord::api::options::{
      Control as Wish,
      Host,
      IdKind,
      IdRow,
      OptionRow,
      Value,
   },
   lock,
};
use crate::{
   Choice,
   Chosen,
   Control,
   Setting,
};

#[must_use]
pub fn value_of(chosen: &Chosen) -> Value {
   match chosen {
      Chosen::Switch(on) => Value::Switch(*on),
      Chosen::Text(text) => Value::Text(text.clone()),
      Chosen::Number(number) => Value::Number(*number),
      Chosen::List(_) => Value::Nothing,
   }
}

fn chosen_from(value: Value) -> Option<Chosen> {
   Some(match value {
      Value::Switch(on) => Chosen::Switch(on),
      Value::Text(text) => Chosen::Text(text),
      Value::Number(number) => Chosen::Number(number),
      Value::Nothing => return None,
   })
}

fn shown_value(control: Control) -> Value {
   match control {
      Control::Switch(on) => Value::Switch(on),
      Control::Number(number) => Value::Number(number),
      Control::Text(text) | Control::Secret(text) | Control::Select { chosen: text, .. } => {
         Value::Text(text)
      },
      Control::Multi { .. } | Control::Button | Control::Notice { .. } => Value::Nothing,
   }
}

fn fits(wish: &Wish, chosen: &Chosen) -> bool {
   match chosen {
      Chosen::Switch(_) => matches!(wish, Wish::Switch(_)),
      Chosen::Number(number) => matches!(wish, Wish::Number(_)) && number.is_finite(),
      Chosen::Text(text) => {
         match wish {
            Wish::Line(_) | Wish::Lines(_) | Wish::Secret(_) => true,
            Wish::Choice(choice) => choice.offers.iter().any(|offer| offer.value == *text),
            Wish::Switch(_) | Wish::Number(_) | Wish::Button(_) => false,
         }
      },
      Chosen::List(_) => false,
   }
}

#[must_use]
pub fn control(wish: &Wish, chosen: Option<&Chosen>) -> Control {
   let chosen = chosen.filter(|chosen| fits(wish, chosen));
   let text = |default: &String| {
      match chosen {
         Some(Chosen::Text(text)) => text.clone(),
         _ => default.clone(),
      }
   };
   match wish {
      Wish::Switch(switch) => {
         Control::Switch(match chosen {
            Some(Chosen::Switch(on)) => *on,
            _ => switch.on,
         })
      },
      Wish::Number(default) => {
         Control::Number(match chosen {
            Some(Chosen::Number(number)) => *number,
            _ => *default,
         })
      },
      Wish::Line(default) | Wish::Lines(default) => Control::Text(text(default)),
      Wish::Secret(default) => Control::Secret(text(default)),
      Wish::Choice(choice) => {
         let offered = choice.offers.iter().map(|offer| {
            Choice {
               value: offer.value.clone(),
               label: offer.label.clone(),
            }
         });
         Control::Select {
            options: offered.collect(),
            chosen:  text(&choice.usual),
         }
      },
      Wish::Button(_) => Control::Button,
   }
}

#[must_use]
pub fn setting_of(row: &OptionRow, chosen: Option<&Chosen>) -> Setting {
   Setting {
      control:     control(&row.control, chosen),
      multiline:   matches!(row.control, Wish::Lines(_)),
      key:         row.key.clone(),
      title:       row.title.clone(),
      description: row.about.clone(),
      ids:         None,
   }
}

const fn ids(kind: IdKind) -> crate::IdKind {
   match kind {
      IdKind::People => crate::IdKind::Users,
      IdKind::Servers => crate::IdKind::Servers,
      IdKind::Channels => crate::IdKind::Channels,
      IdKind::Anything => crate::IdKind::Any,
   }
}

impl Host for Guest {
   fn show(&mut self, rows: Vec<OptionRow>) {
      *lock(&self.plugin.specs) = rows;
      self.match_holds();
      crate::redraw_settings();
   }

   fn show_ids(&mut self, rows: Vec<IdRow>) {
      let kinds = rows
         .into_iter()
         .map(|row| (row.key, ids(row.kind)))
         .collect();
      *lock(&self.plugin.id_lists) = kinds;
      crate::redraw_settings();
   }

   fn read(&mut self, key: String) -> Value {
      let specs = lock(&self.plugin.specs);
      let Some(spec) = specs.iter().find(|spec| spec.key == key) else {
         return Value::Nothing;
      };
      let chosen = lock(&self.plugin.chosen);
      shown_value(control(&spec.control, chosen.get(&key)))
   }

   fn change(&mut self, key: String, value: Value) -> bool {
      let Some(chosen) = chosen_from(value) else {
         return false;
      };
      let known = lock(&self.plugin.specs)
         .iter()
         .any(|spec| spec.key == key && fits(&spec.control, &chosen));
      if !known {
         return false;
      }
      lock(&self.plugin.chosen).insert(key.clone(), chosen);
      let plugin = self.plugin.clone();
      let saver = std::thread::Builder::new().name("velacord-option".to_owned());
      let started = saver.spawn(move || {
         let newest = lock(&plugin.chosen).get(&key).cloned();
         if let Some(newest) = newest {
            crate::set_setting(&plugin.name, &key, newest);
            crate::redraw_settings();
         }
      });
      started.is_ok()
   }

   fn needs_restart(&mut self, needed: bool) {
      if needed {
         crate::ask_for_restart(&self.plugin.name);
      } else {
         crate::drop_restart(&self.plugin.name);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::api::options::{
      Choice as Offers,
      Offer,
      Switch,
   };

   fn choice() -> Wish {
      let offer = |value: &str| {
         Offer {
            value: value.to_owned(),
            label: value.to_uppercase(),
         }
      };
      Wish::Choice(Offers {
         offers: vec![offer("small"), offer("large")],
         usual:  "small".to_owned(),
      })
   }

   fn shown(wish: &Wish, chosen: Option<Chosen>) -> Value {
      shown_value(control(wish, chosen.as_ref()))
   }

   #[test]
   fn a_choice_that_is_no_longer_offered_falls_back() {
      let chosen = |text: &str| Some(Chosen::Text(text.to_owned()));
      assert!(matches!(shown(&choice(), chosen("large")), Value::Text(text) if text == "large"));
      assert!(matches!(shown(&choice(), chosen("huge")), Value::Text(text) if text == "small"));
      assert!(matches!(shown(&choice(), None), Value::Text(text) if text == "small"));
   }

   #[test]
   fn a_value_of_the_wrong_kind_is_ignored() {
      let switch = Wish::Switch(Switch {
         on:    true,
         holds: None,
      });
      assert!(matches!(
         shown(&switch, Some(Chosen::Text("off".to_owned()))),
         Value::Switch(true)
      ));
      assert!(matches!(
         shown(&switch, Some(Chosen::Switch(false))),
         Value::Switch(false)
      ));
      assert!(matches!(
         shown(&Wish::Number(2.5), Some(Chosen::Switch(false))),
         Value::Number(2.5)
      ));
      assert!(matches!(
         shown(&Wish::Button(None), Some(Chosen::Switch(true))),
         Value::Nothing
      ));
   }

   #[test]
   fn only_fitting_values_are_accepted() {
      let text = Chosen::Text("x".to_owned());
      assert!(
         fits(&Wish::Secret(String::new()), &text) && fits(&Wish::Lines(String::new()), &text)
      );
      assert!(!fits(&Wish::Number(0.0), &text) && !fits(&choice(), &text));
      assert!(!fits(&Wish::Number(0.0), &Chosen::Number(f64::NAN)));
      assert!(!fits(&Wish::Line(String::new()), &Chosen::List(Vec::new())));
   }

   #[test]
   fn a_setting_keeps_its_words_and_knows_if_it_has_several_lines() {
      let row = OptionRow {
         key:     "note".to_owned(),
         title:   "Note".to_owned(),
         about:   Some("What to say".to_owned()),
         control: Wish::Lines("hello".to_owned()),
      };
      let setting = setting_of(&row, None);
      assert!(setting.multiline && setting.key == "note" && setting.title == "Note");
      assert_eq!(setting.description.as_deref(), Some("What to say"));
      assert!(matches!(setting.control, Control::Text(text) if text == "hello"));
   }
}
