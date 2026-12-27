use super::{
   Guest,
   bindings::velacord::plugin::settings::{
      Host,
      IdKind,
      IdList,
      Kind,
      Spec,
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
      Chosen::List(_) => Value::None,
   }
}

fn chosen_from(value: Value) -> Option<Chosen> {
   Some(match value {
      Value::Switch(on) => Chosen::Switch(on),
      Value::Text(text) => Chosen::Text(text),
      Value::Number(number) => Chosen::Number(number),
      Value::None => return None,
   })
}

fn shown_value(control: Control) -> Value {
   match control {
      Control::Switch(on) => Value::Switch(on),
      Control::Number(number) => Value::Number(number),
      Control::Text(text) | Control::Secret(text) | Control::Select { chosen: text, .. } => {
         Value::Text(text)
      },
      Control::Multi { .. } | Control::Button | Control::Notice { .. } => Value::None,
   }
}

fn fits(kind: &Kind, chosen: &Chosen) -> bool {
   match chosen {
      Chosen::Switch(_) => matches!(kind, Kind::Switch(_)),
      Chosen::Number(number) => matches!(kind, Kind::Number(_)) && number.is_finite(),
      Chosen::Text(text) => {
         match kind {
            Kind::Text(_) | Kind::Multiline(_) | Kind::Secret(_) => true,
            Kind::Select(select) => select.options.iter().any(|option| option.value == *text),
            Kind::Switch(_) | Kind::Number(_) | Kind::Button(_) => false,
         }
      },
      Chosen::List(_) => false,
   }
}

fn control(kind: &Kind, chosen: Option<&Chosen>) -> Control {
   let chosen = chosen.filter(|chosen| fits(kind, chosen));
   let text = |default: &String| {
      match chosen {
         Some(Chosen::Text(text)) => text.clone(),
         _ => default.clone(),
      }
   };
   match kind {
      Kind::Switch(switch) => {
         Control::Switch(match chosen {
            Some(Chosen::Switch(on)) => *on,
            _ => switch.default,
         })
      },
      Kind::Number(default) => {
         Control::Number(match chosen {
            Some(Chosen::Number(number)) => *number,
            _ => *default,
         })
      },
      Kind::Text(default) | Kind::Multiline(default) => Control::Text(text(default)),
      Kind::Secret(default) => Control::Secret(text(default)),
      Kind::Select(select) => {
         let offered = select.options.iter().map(|option| {
            Choice {
               value: option.value.clone(),
               label: option.label.clone(),
            }
         });
         Control::Select {
            options: offered.collect(),
            chosen:  text(&select.default),
         }
      },
      Kind::Button(_) => Control::Button,
   }
}

#[must_use]
pub fn setting_of(spec: &Spec, chosen: Option<&Chosen>) -> Setting {
   Setting {
      control:     control(&spec.kind, chosen),
      multiline:   matches!(spec.kind, Kind::Multiline(_)),
      key:         spec.key.clone(),
      title:       spec.title.clone(),
      description: spec.description.clone(),
      ids:         None,
   }
}

const fn ids(kind: IdKind) -> crate::IdKind {
   match kind {
      IdKind::Users => crate::IdKind::Users,
      IdKind::Servers => crate::IdKind::Servers,
      IdKind::Channels => crate::IdKind::Channels,
      IdKind::Any => crate::IdKind::Any,
   }
}

impl Host for Guest {
   fn define(&mut self, specs: Vec<Spec>) {
      *lock(&self.plugin.specs) = specs;
      self.sync_holds();
      crate::refresh_settings();
   }

   fn define_id_lists(&mut self, lists: Vec<IdList>) {
      let kinds = lists
         .into_iter()
         .map(|list| (list.key, ids(list.kind)))
         .collect();
      *lock(&self.plugin.id_lists) = kinds;
      crate::refresh_settings();
   }

   fn get(&mut self, key: String) -> Value {
      let specs = lock(&self.plugin.specs);
      let Some(spec) = specs.iter().find(|spec| spec.key == key) else {
         return Value::None;
      };
      let chosen = lock(&self.plugin.chosen);
      shown_value(control(&spec.kind, chosen.get(&key)))
   }

   fn set(&mut self, key: String, value: Value) -> bool {
      let Some(chosen) = chosen_from(value) else {
         return false;
      };
      let known = lock(&self.plugin.specs)
         .iter()
         .any(|spec| spec.key == key && fits(&spec.kind, &chosen));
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
            crate::refresh_settings();
         }
      });
      started.is_ok()
   }

   fn request_restart(&mut self) {
      crate::request_restart(&self.plugin.name);
   }

   fn cancel_restart(&mut self) {
      crate::cancel_restart(&self.plugin.name);
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::wasm::bindings::velacord::plugin::settings::{
      Choice as Offered,
      Select,
      SwitchSpec,
   };

   fn select() -> Kind {
      let offer = |value: &str| {
         Offered {
            value: value.to_owned(),
            label: value.to_uppercase(),
         }
      };
      Kind::Select(Select {
         options: vec![offer("small"), offer("large")],
         default: "small".to_owned(),
      })
   }

   fn shown(kind: &Kind, chosen: Option<Chosen>) -> Value {
      shown_value(control(kind, chosen.as_ref()))
   }

   #[test]
   fn a_choice_that_is_no_longer_offered_falls_back() {
      let chosen = |text: &str| Some(Chosen::Text(text.to_owned()));
      assert!(matches!(shown(&select(), chosen("large")), Value::Text(text) if text == "large"));
      assert!(matches!(shown(&select(), chosen("huge")), Value::Text(text) if text == "small"));
      assert!(matches!(shown(&select(), None), Value::Text(text) if text == "small"));
   }

   #[test]
   fn a_value_of_the_wrong_kind_is_ignored() {
      let switch = Kind::Switch(SwitchSpec {
         default: true,
         holds:   None,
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
         shown(&Kind::Number(2.5), Some(Chosen::Switch(false))),
         Value::Number(2.5)
      ));
      assert!(matches!(
         shown(&Kind::Button(None), Some(Chosen::Switch(true))),
         Value::None
      ));
   }

   #[test]
   fn only_fitting_values_are_accepted() {
      let text = Chosen::Text("x".to_owned());
      assert!(
         fits(&Kind::Secret(String::new()), &text) && fits(&Kind::Multiline(String::new()), &text)
      );
      assert!(!fits(&Kind::Number(0.0), &text) && !fits(&select(), &text));
      assert!(!fits(&Kind::Number(0.0), &Chosen::Number(f64::NAN)));
      assert!(!fits(&Kind::Text(String::new()), &Chosen::List(Vec::new())));
   }

   #[test]
   fn a_setting_keeps_its_words_and_knows_if_it_has_several_lines() {
      let spec = Spec {
         key:         "note".to_owned(),
         title:       "Note".to_owned(),
         description: Some("What to say".to_owned()),
         kind:        Kind::Multiline("hello".to_owned()),
      };
      let setting = setting_of(&spec, None);
      assert!(setting.multiline && setting.key == "note" && setting.title == "Note");
      assert_eq!(setting.description.as_deref(), Some("What to say"));
      assert!(matches!(setting.control, Control::Text(text) if text == "hello"));
   }
}
