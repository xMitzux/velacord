use std::collections::HashSet;

pub struct Ask {
   pub words:  String,
   pub limit:  usize,
   pub format: String,
   pub locale: String,
}

#[derive(velacord_sdk::ToJson)]
pub struct Gif {
   pub id:      String,
   pub title:   String,
   pub url:     String,
   pub src:     String,
   pub gif_src: String,
   pub width:   u32,
   pub height:  u32,
   pub preview: String,
}

#[derive(velacord_sdk::ToJson)]
pub struct Category {
   pub name: String,
   pub src:  String,
}

pub struct Collected {
   gifs:  Vec<Gif>,
   known: HashSet<String>,
   limit: usize,
}

impl Collected {
   pub fn up_to(limit: usize) -> Self {
      Self {
         gifs: Vec::new(),
         known: HashSet::new(),
         limit,
      }
   }

   pub fn add(&mut self, page: Vec<Gif>) {
      for gif in page {
         if self.gifs.len() < self.limit && self.known.insert(gif.id.clone()) {
            self.gifs.push(gif);
         }
      }
   }

   pub fn is_full(&self) -> bool {
      self.gifs.len() >= self.limit
   }

   pub fn is_empty(&self) -> bool {
      self.gifs.is_empty()
   }

   pub fn into_gifs(self) -> Vec<Gif> {
      self.gifs
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn gif(id: &str) -> Gif {
      Gif {
         id:      id.to_owned(),
         title:   String::new(),
         url:     String::new(),
         src:     String::new(),
         gif_src: String::new(),
         width:   1,
         height:  1,
         preview: String::new(),
      }
   }

   #[test]
   fn keeps_each_gif_once_and_stops_at_the_limit() {
      let mut found = Collected::up_to(3);
      found.add(vec![gif("1"), gif("2")]);
      found.add(vec![gif("2"), gif("3"), gif("4")]);
      assert!(found.is_full());
      let ids = found
         .into_gifs()
         .into_iter()
         .map(|gif| gif.id)
         .collect::<Vec<_>>();
      assert_eq!(ids, ["1", "2", "3"]);
   }
}
