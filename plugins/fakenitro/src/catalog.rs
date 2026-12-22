use crate::velacord::plugin::{
   discord::get,
   json::Value,
};

const EVERYTHING: &str = "/collectibles-categories/v2?include_bundles=true&variants_return_style=2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
   Decoration,
   Effect,
   Nameplate,
   Frame,
}

impl Kind {
   pub const ALL: [Self; 4] = [Self::Decoration, Self::Nameplate, Self::Effect, Self::Frame];

   pub const fn key(self) -> &'static str {
      match self {
         Self::Decoration => "decoration",
         Self::Effect => "effect",
         Self::Nameplate => "nameplate",
         Self::Frame => "frame",
      }
   }

   pub const fn label(self) -> &'static str {
      match self {
         Self::Decoration => "Decorations",
         Self::Effect => "Effects",
         Self::Nameplate => "Nameplates",
         Self::Frame => "Frames",
      }
   }

   pub fn from_key(key: &str) -> Option<Self> {
      Self::ALL.into_iter().find(|kind| kind.key() == key)
   }

   const fn from_number(number: u64) -> Option<Self> {
      match number {
         0 => Some(Self::Decoration),
         1 => Some(Self::Effect),
         2 => Some(Self::Nameplate),
         3 => Some(Self::Frame),
         _ => None,
      }
   }
}

pub struct Entry {
   pub kind:    Kind,
   pub sku:     u64,
   pub name:    String,
   pub picture: Option<String>,
   pub palette: Option<String>,
}

fn word(value: &Value, key: &str) -> Option<String> {
   value.get(key)?.text().filter(|text| !text.is_empty())
}

fn listed(value: &Value, key: &str) -> Vec<Value> {
   value.get(key).map(|list| list.items()).unwrap_or_default()
}

fn picture_of(kind: Kind, item: &Value) -> Option<String> {
   match kind {
      Kind::Decoration => {
         word(item, "asset").map(|asset| {
            format!("https://cdn.discordapp.com/avatar-decoration-presets/{asset}.png?size=96&passthrough=false")
         })
      },
      Kind::Nameplate => {
         word(item, "asset")
            .map(|asset| format!("https://cdn.discordapp.com/assets/collectibles/{asset}static.png"))
      },
      Kind::Effect => word(item, "thumbnailPreviewSrc"),
      Kind::Frame => None,
   }
}

fn add(entries: &mut Vec<Entry>, name: &str, items: Vec<Value>) {
   for item in items {
      let kind = item
         .get("type")
         .and_then(|kind| kind.unsigned())
         .and_then(Kind::from_number);
      let sku = item.get("sku_id").and_then(|sku| sku.unsigned());
      let (Some(kind), Some(sku)) = (kind, sku) else {
         continue;
      };
      let palette = word(&item, "palette");
      if kind == Kind::Nameplate && palette.is_none() {
         continue;
      }
      if entries.iter().any(|entry| entry.sku == sku) {
         continue;
      }
      entries.push(Entry {
         kind,
         sku,
         name: name.to_owned(),
         picture: picture_of(kind, &item),
         palette,
      });
   }
}

pub async fn load() -> Option<Vec<Entry>> {
   let response = get(EVERYTHING.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      return None;
   }
   let everything = Value::parse(&response.body)?;
   let mut single = Vec::new();
   let mut bundled = Vec::new();
   for category in listed(&everything, "categories") {
      for product in listed(&category, "products") {
         let name = word(&product, "name").unwrap_or_default();
         let items = listed(&product, "items");
         let into = if items.len() > 1 { &mut bundled } else { &mut single };
         add(into, &name, items);
         for variant in listed(&product, "variants") {
            let name = word(&variant, "name").unwrap_or_else(|| name.clone());
            add(&mut single, &name, listed(&variant, "items"));
         }
      }
   }
   bundled.retain(|extra| single.iter().all(|entry| entry.sku != extra.sku));
   single.append(&mut bundled);
   Some(single)
}
