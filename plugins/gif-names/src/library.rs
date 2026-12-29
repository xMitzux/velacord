use std::collections::HashSet;

use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   store,
};

const KEY: &str = "gifs";

#[derive(Clone, Debug, PartialEq, Eq, velacord_sdk::ToJson)]
pub struct NamedGif {
   pub name:    String,
   pub url:     String,
   pub preview: String,
   pub width:   u32,
   pub height:  u32,
}

pub struct Library {
   gifs:  Vec<NamedGif>,
   saved: Option<String>,
}

fn size_in(value: &Tree) -> Option<u32> {
   if value.sort() == Kind::Nothing {
      return Some(0);
   }
   value.as_id()?.try_into().ok()
}

fn gif_in(value: &Tree) -> Option<NamedGif> {
   let mut name = None;
   let mut url = None;
   let mut preview = None;
   let mut width = 0;
   let mut height = 0;
   for (key, field) in value.entries() {
      match key.as_str() {
         "name" => name = Some(field.as_text()?),
         "url" => url = Some(field.as_text()?),
         "preview" if field.sort() == Kind::Nothing => {},
         "preview" => preview = Some(field.as_text()?),
         "width" => width = size_in(&field)?,
         "height" => height = size_in(&field)?,
         _ => return None,
      }
   }
   Some(NamedGif {
      name: name?,
      url: url?,
      preview: preview.unwrap_or_default(),
      width,
      height,
   })
}

fn all_in(text: &str) -> Option<Vec<NamedGif>> {
   let list = Tree::parse(text)?;
   if list.sort() != Kind::List {
      return None;
   }
   let mut gifs = list
      .items()
      .iter()
      .map(gif_in)
      .collect::<Option<Vec<_>>>()?;
   let names = gifs
      .iter()
      .map(|gif| gif.name.as_str())
      .collect::<HashSet<_>>();
   if names.len() != gifs.len() {
      return None;
   }
   gifs.sort_by(|first, second| first.name.cmp(&second.name));
   Some(gifs)
}

impl Library {
   pub const fn empty() -> Self {
      Self {
         gifs:  Vec::new(),
         saved: None,
      }
   }

   pub fn load() -> Option<Self> {
      let saved = store::read(KEY);
      let gifs = match &saved {
         Some(text) => all_in(text)?,
         None => Vec::new(),
      };
      Some(Self { gifs, saved })
   }

   fn save(&mut self, gifs: Vec<NamedGif>) -> Result<(), &'static str> {
      if store::read(KEY) != self.saved {
         app::warn("gif-names: the saved library is not the one that was loaded, so it was kept");
         if let Some(current) = Self::load() {
            *self = current;
         }
         return Err("Couldn't save, because another Discord changed the library. Try again");
      }
      if let Err(err) = store::save(KEY, &gifs) {
         app::warn(&format!(
            "gif-names: the library was not saved: {}",
            err.name()
         ));
         return Err("Couldn't save your GIF library");
      }
      self.saved = store::read(KEY);
      self.gifs = gifs;
      Ok(())
   }

   pub fn put(&mut self, gif: NamedGif, old_name: Option<&str>) -> Result<(), &'static str> {
      let mut gifs = self.gifs.clone();
      gifs.retain(|known| Some(known.name.as_str()) != old_name && known.name != gif.name);
      let place = gifs.partition_point(|known| known.name < gif.name);
      gifs.insert(place, gif);
      self.save(gifs)
   }

   pub fn delete(&mut self, name: &str) -> Result<(), &'static str> {
      let mut gifs = self.gifs.clone();
      gifs.retain(|gif| gif.name != name);
      self.save(gifs)
   }

   pub fn all(&self) -> &[NamedGif] {
      &self.gifs
   }

   pub fn named(&self, name: &str) -> Option<&NamedGif> {
      self.gifs.iter().find(|gif| gif.name == name)
   }

   pub fn with_link(&self, url: &str) -> Option<&NamedGif> {
      self.gifs.iter().find(|gif| gif.url == url)
   }

   pub fn matching(&self, search: &str) -> Vec<NamedGif> {
      let search = search.trim().trim_matches(':').to_lowercase();
      self
         .gifs
         .iter()
         .filter(|gif| gif.name.contains(&search))
         .cloned()
         .collect()
   }
}
