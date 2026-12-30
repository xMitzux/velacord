use velacord_sdk::{
   Tree,
   rest,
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

fn picture_of(kind: Kind, item: &Tree) -> Option<String> {
   match kind {
      Kind::Decoration => {
         item.word("asset").map(|asset| {
            format!("https://cdn.discordapp.com/avatar-decoration-presets/{asset}.png?size=96&passthrough=false")
         })
      },
      Kind::Nameplate => {
         item.word("asset")
            .map(|asset| format!("https://cdn.discordapp.com/assets/collectibles/{asset}static.png"))
      },
      Kind::Effect => item.word("thumbnailPreviewSrc"),
      Kind::Frame => None,
   }
}

fn add(entries: &mut Vec<Entry>, name: &str, items: Vec<Tree>) {
   for item in items {
      let kind = item.id("type").and_then(Kind::from_number);
      let sku = item.id("sku_id");
      let (Some(kind), Some(sku)) = (kind, sku) else {
         continue;
      };
      let palette = item.word("palette");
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
   let response = rest::get(EVERYTHING.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      return None;
   }
   let everything = response.body.tree()?;
   let mut single = Vec::new();
   let mut bundled = Vec::new();
   for category in everything.list("categories") {
      for product in category.list("products") {
         let name = product.word("name").unwrap_or_default();
         let items = product.list("items");
         let into = if items.len() > 1 {
            &mut bundled
         } else {
            &mut single
         };
         add(into, &name, items);
         for variant in product.list("variants") {
            let name = variant.word("name").unwrap_or_else(|| name.clone());
            add(&mut single, &name, variant.list("items"));
         }
      }
   }
   bundled.retain(|extra| single.iter().all(|entry| entry.sku != extra.sku));
   single.append(&mut bundled);
   Some(single)
}
