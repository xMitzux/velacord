use serde::{
   Serialize,
   Serializer,
   ser::SerializeMap as _,
};

use crate::{
   Choice,
   Control,
   PluginFacts,
   Setting,
   permissions::Permission,
};

pub(super) struct Shown<'a, T: ?Sized>(pub(super) &'a T);

impl<T> Serialize for Shown<'_, [T]>
where
   for<'a> Shown<'a, T>: Serialize,
{
   fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      to.collect_seq(self.0.iter().map(Shown))
   }
}

impl Serialize for Shown<'_, PluginFacts> {
   fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      let plugin = self.0;
      let mut fields = to.serialize_map(None)?;
      fields.serialize_entry("name", &plugin.name)?;
      fields.serialize_entry("enabled", &plugin.state.is_on())?;
      fields.serialize_entry("supported", &plugin.state.supported())?;
      fields.serialize_entry("installed", &plugin.installed)?;
      fields.serialize_entry("error", &plugin.state.error())?;
      fields.serialize_entry("version", &plugin.header.version)?;
      fields.serialize_entry("author", &plugin.header.author)?;
      fields.serialize_entry("description", &plugin.header.description)?;
      fields.serialize_entry("settings", &Shown(&*plugin.settings))?;
      fields.serialize_entry("permissions", &Shown(&*plugin.permissions))?;
      fields.end()
   }
}

impl Serialize for Shown<'_, Permission> {
   fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      let mut fields = to.serialize_map(None)?;
      fields.serialize_entry("label", self.0.label())?;
      fields.serialize_entry("value", &format_args!("{}", self.0))?;
      fields.end()
   }
}

impl Serialize for Shown<'_, Choice> {
   fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      let mut fields = to.serialize_map(None)?;
      fields.serialize_entry("value", &self.0.value)?;
      fields.serialize_entry("label", &self.0.label)?;
      fields.end()
   }
}

impl Serialize for Shown<'_, Setting> {
   fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
      let setting = self.0;
      let mut fields = to.serialize_map(None)?;
      fields.serialize_entry("key", &setting.key)?;
      fields.serialize_entry("title", &setting.title)?;
      fields.serialize_entry("description", &setting.description)?;
      if setting.multiline {
         fields.serialize_entry("multiline", &true)?;
      }
      fields.serialize_entry("type", kind(&setting.control))?;
      match &setting.control {
         Control::Switch(on) => fields.serialize_entry("value", on)?,
         Control::Text(text) => fields.serialize_entry("value", text)?,
         Control::Secret(secret) => fields.serialize_entry("has_value", &!secret.is_empty())?,
         Control::Number(number) => fields.serialize_entry("value", number)?,
         Control::Select { options, chosen } => {
            fields.serialize_entry("value", chosen)?;
            fields.serialize_entry("options", &Shown(&**options))?;
         },
         Control::Multi { options, chosen } => {
            fields.serialize_entry("value", chosen)?;
            fields.serialize_entry("options", &Shown(&**options))?;
         },
         Control::Notice { danger } => fields.serialize_entry("danger", danger)?,
         Control::Button => {},
      }
      fields.end()
   }
}

const fn kind(control: &Control) -> &'static str {
   match control {
      Control::Switch(_) => "switch",
      Control::Text(_) => "text",
      Control::Secret(_) => "secret",
      Control::Number(_) => "number",
      Control::Select { .. } => "select",
      Control::Multi { .. } => "multiselect",
      Control::Notice { .. } => "notice",
      Control::Button => "button",
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   #[test]
   fn a_secret_is_never_shown() {
      let setting = |control| {
         Setting {
            key: "key".to_owned(),
            title: "Key".to_owned(),
            description: None,
            control,
            multiline: false,
            ids: None,
         }
      };
      let shown = |control| serde_json::to_value(Shown(&setting(control))).unwrap();
      let secret = shown(Control::Secret("hunter2".to_owned()));
      let expected = json!({
         "key": "key", "title": "Key", "description": null, "type": "secret", "has_value": true,
      });
      assert_eq!(secret, expected);
      let options = vec![Choice {
         value: "a".to_owned(),
         label: "A".to_owned(),
      }];
      let chosen = "a".to_owned();
      let select = shown(Control::Select { options, chosen });
      assert_eq!(select["options"], json!([{ "value": "a", "label": "A" }]));
   }
}
