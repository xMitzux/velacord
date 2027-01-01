use phoenix_runtime::{
   Arrangement,
   Glass,
   Wearer,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
   Css(String),
   File(String),
   Room(Arrangement),
   Glass(Glass),
}

impl Part {
   const fn is_theme(&self) -> bool {
      matches!(self, Self::Css(_) | Self::File(_))
   }

   const fn is_like(&self, other: &Self) -> bool {
      self.is_theme() && other.is_theme()
         || matches!((self, other), (Self::Room(_), Self::Room(_)))
         || matches!((self, other), (Self::Glass(_), Self::Glass(_)))
   }

   const fn room(&self) -> Option<&Arrangement> {
      match self {
         Self::Room(room) => Some(room),
         _ => None,
      }
   }

   const fn glass(&self) -> Option<&Glass> {
      match self {
         Self::Glass(glass) => Some(glass),
         _ => None,
      }
   }

   fn paints(&self) -> bool {
      self.is_theme() || self.room().is_some_and(paints)
   }
}

const fn paints(room: &Arrangement) -> bool {
   room.surfaces.is_some() || room.picture.is_some()
}

fn places(room: &Arrangement) -> Arrangement {
   Arrangement {
      surfaces: None,
      picture: None,
      ..room.clone()
   }
}

#[derive(Debug)]
pub struct Worn {
   pub id:   u64,
   pub part: Part,
   plugin:   String,
}

#[derive(Debug)]
pub struct Shown<'worn> {
   pub theme: Option<&'worn Worn>,
   pub room:  Arrangement,
   pub glass: Option<&'worn Glass>,
}

#[derive(Debug, Default)]
pub struct Wardrobe {
   worn:  Vec<Worn>,
   turns: Vec<String>,
}

impl Wardrobe {
   pub fn remember(&mut self, turns: Vec<String>) {
      self.turns = turns;
   }

   pub fn turns(&self) -> &[String] {
      &self.turns
   }

   pub fn put_on(&mut self, id: u64, by: Wearer<'_>, part: Part) -> bool {
      let Wearer { plugin, returns } = by;
      let is_known = self.turns.iter().any(|name| name == plugin);
      let is_same = self
         .worn
         .iter()
         .rfind(|worn| worn.plugin == plugin && worn.part.is_like(&part))
         .is_some_and(|worn| worn.part == part);
      let is_last = self.turns.last().is_some_and(|name| name == plugin);
      let is_chosen = !is_known || !(returns || is_same || is_last);
      if is_chosen {
         self.turns.retain(|name| name != plugin);
         self.turns.push(plugin.to_owned());
      }
      self.worn.push(Worn {
         id,
         part,
         plugin: plugin.to_owned(),
      });
      is_chosen
   }

   pub fn take_off(&mut self, id: u64) -> bool {
      let before = self.worn.len();
      self.worn.retain(|worn| worn.id != id);
      self.worn.len() < before
   }

   fn turn(&self, plugin: &str) -> Option<usize> {
      self.turns.iter().position(|name| name == plugin)
   }

   fn latest(&self, fits: impl Fn(&Worn) -> bool) -> Option<&Worn> {
      self
         .worn
         .iter()
         .filter(|worn| fits(worn))
         .max_by_key(|worn| self.turn(&worn.plugin))
   }

   pub fn shown(&self) -> Shown<'_> {
      let glazed = self.latest(|worn| worn.part.glass().is_some());
      let covered = glazed.filter(|glazed| {
         self.worn.iter().any(|worn| {
            worn.part.paints()
               && worn.plugin != glazed.plugin
               && self.turn(&worn.plugin) > self.turn(&glazed.plugin)
         })
      });
      let waits = |worn: &Worn| covered.is_some_and(|glazed| glazed.plugin == worn.plugin);
      let room_of = |fits: &dyn Fn(&Arrangement) -> bool| {
         self
            .latest(|worn| !waits(worn) && worn.part.room().is_some_and(fits))
            .and_then(|worn| worn.part.room())
      };
      let painted = room_of(&paints);
      let placed = room_of(&|room| places(room) != Arrangement::default());
      Shown {
         theme: self.latest(|worn| !waits(worn) && worn.part.is_theme()),
         room:  Arrangement {
            surfaces: painted.and_then(|room| room.surfaces),
            picture: painted.and_then(|room| room.picture.clone()),
            ..placed.map_or_default(places)
         },
         glass: glazed
            .filter(|_| covered.is_none())
            .and_then(|worn| worn.part.glass()),
      }
   }
}

#[cfg(test)]
mod tests {
   use phoenix_runtime::Surfaces;

   use super::*;

   const GLASS: &str = "glass-ui";
   const STUDIO: &str = "theme-studio";

   fn css(text: &str) -> Part {
      Part::Css(text.to_owned())
   }

   fn painted(gap: f32) -> Part {
      Part::Room(Arrangement {
         surfaces: Some(Surfaces {
            gap,
            ..Surfaces::default()
         }),
         ..Arrangement::default()
      })
   }

   fn seen(wardrobe: &Wardrobe) -> (Option<u64>, Option<f32>, bool) {
      let shown = wardrobe.shown();
      (
         shown.theme.map(|worn| worn.id),
         shown.room.surfaces.map(|surfaces| surfaces.gap),
         shown.glass.is_some(),
      )
   }

   const fn chosen(plugin: &str) -> Wearer<'_> {
      Wearer {
         plugin,
         returns: false,
      }
   }

   const fn returning(plugin: &str) -> Wearer<'_> {
      Wearer {
         plugin,
         returns: true,
      }
   }

   fn put_glass_on(wardrobe: &mut Wardrobe, id: u64, by: Wearer<'_>) {
      wardrobe.put_on(id, by, css("glass"));
      wardrobe.put_on(id + 1, by, painted(16.0));
      wardrobe.put_on(id + 2, by, Part::Glass(Glass::default()));
   }

   #[test]
   fn the_last_choice_is_shown_and_the_one_before_comes_back() {
      let mut wardrobe = Wardrobe::default();
      put_glass_on(&mut wardrobe, 1, chosen(GLASS));
      assert_eq!(seen(&wardrobe), (Some(1), Some(16.0), true));
      assert!(wardrobe.put_on(4, chosen(STUDIO), css("night")));
      assert_eq!(seen(&wardrobe), (Some(4), None, false));
      wardrobe.put_on(5, chosen(STUDIO), painted(2.0));
      assert_eq!(seen(&wardrobe), (Some(4), Some(2.0), false));
      assert!(wardrobe.take_off(4) && wardrobe.take_off(5));
      assert_eq!(seen(&wardrobe), (Some(1), Some(16.0), true));
      assert!(!wardrobe.take_off(5));
   }

   #[test]
   fn moving_things_by_hand_keeps_the_glass() {
      let mut wardrobe = Wardrobe::default();
      put_glass_on(&mut wardrobe, 1, chosen(GLASS));
      let moved = Part::Room(Arrangement {
         channels_right: true,
         ..Arrangement::default()
      });
      wardrobe.put_on(4, chosen(STUDIO), moved);
      assert_eq!(seen(&wardrobe), (Some(1), Some(16.0), true));
      assert!(wardrobe.shown().room.channels_right);
   }

   #[test]
   fn after_a_restart_the_last_choice_is_still_on_top() {
      for order in [[STUDIO, GLASS], [GLASS, STUDIO]] {
         let mut wardrobe = Wardrobe::default();
         wardrobe.remember(order.map(str::to_owned).to_vec());
         put_glass_on(&mut wardrobe, 1, returning(GLASS));
         assert!(!wardrobe.put_on(4, returning(STUDIO), css("night")));
         assert_eq!(wardrobe.turns(), order);
         assert_eq!(wardrobe.shown().glass.is_some(), order[1] == GLASS);
      }
   }

   #[test]
   fn an_updated_plugin_keeps_its_place() {
      let mut wardrobe = Wardrobe::default();
      wardrobe.put_on(1, chosen(STUDIO), css("night"));
      put_glass_on(&mut wardrobe, 2, chosen(GLASS));
      assert!(wardrobe.take_off(1));
      assert!(!wardrobe.put_on(5, returning(STUDIO), css("night")));
      assert!(wardrobe.shown().glass.is_some());
      assert!(wardrobe.take_off(5));
      assert!(wardrobe.put_on(6, chosen(STUDIO), css("night")));
      assert_eq!(seen(&wardrobe), (Some(6), None, false));
   }

   #[test]
   fn the_same_look_again_is_no_choice() {
      let mut wardrobe = Wardrobe::default();
      wardrobe.put_on(1, chosen(STUDIO), css("night"));
      put_glass_on(&mut wardrobe, 2, chosen(GLASS));
      assert!(!wardrobe.put_on(5, chosen(STUDIO), css("night")));
      assert!(wardrobe.shown().glass.is_some());
      assert!(wardrobe.put_on(6, chosen(STUDIO), css("crimson")));
      assert_eq!(seen(&wardrobe), (Some(6), None, false));
   }

   #[test]
   fn a_change_shows_before_the_old_part_is_gone() {
      let mut wardrobe = Wardrobe::default();
      wardrobe.put_on(1, chosen(STUDIO), css("night"));
      wardrobe.put_on(2, chosen(STUDIO), css("crimson"));
      assert_eq!(seen(&wardrobe).0, Some(2));
      wardrobe.take_off(1);
      assert_eq!(seen(&wardrobe).0, Some(2));
   }
}
