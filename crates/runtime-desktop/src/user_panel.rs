use std::{
   sync::{
      Mutex,
      Once,
   },
   thread,
   time::Duration,
};

use crate::{
   gpui,
   switches::locked,
};

mod card;
mod place;

pub use self::place::{
   hooked,
   inside,
   install,
   is_anchor,
   join,
};

const TICK: Duration = Duration::from_millis(500);
const MOST_AHEAD: u64 = 1500;

static PANELS: Mutex<Vec<Shown>> = Mutex::new(Vec::new());

pub struct Button {
   pub id:     u64,
   pub icon:   Option<&'static str>,
   pub label:  String,
   pub active: bool,
}

pub struct Progress {
   pub start: String,
   pub end:   String,
   pub value: f32,
}

pub struct Panel {
   pub id:       u64,
   pub title:    String,
   pub subtitle: String,
   pub image:    Option<String>,
   pub buttons:  Vec<Button>,
   pub progress: Option<Progress>,
}

impl Panel {
   const fn is_one_line(&self) -> bool {
      self.subtitle.is_empty() && self.image.is_none()
   }

   fn moves(&self) -> bool {
      self.progress.is_some() && self.buttons.iter().any(|button| button.label == "Pause")
   }
}

struct Shown {
   panel: Panel,
   since: u64,
}

impl Shown {
   fn value(&self, progress: &Progress, now: u64) -> f32 {
      let told = progress.value.clamp(0.0, 1.0);
      let whole = seconds(&progress.end).filter(|_| self.panel.moves());
      let Some(whole @ 1..) = whole else {
         return told;
      };
      let ahead = now.saturating_sub(self.since).min(MOST_AHEAD);
      #[expect(clippy::cast_precision_loss, reason = "milliseconds of a song")]
      let moved = ahead as f32 / (whole * 1000) as f32;
      (told + moved).clamp(0.0, 1.0)
   }
}

fn seconds(clock: &str) -> Option<u64> {
   let mut parts = clock.split(':').map(|part| part.trim().parse::<u64>());
   parts.try_fold(0, |total, part| Some(total * 60 + part.ok()?))
}

pub fn set(panel: Panel) {
   if panel.progress.is_some() {
      keep_moving();
   }
   let shown = Shown {
      panel,
      since: gpui::now_ms(),
   };
   put(&mut locked(&PANELS), shown);
   redraw();
}

fn put(panels: &mut Vec<Shown>, new: Shown) {
   let place = panels.partition_point(|shown| shown.panel.id < new.panel.id);
   match panels.get_mut(place) {
      Some(known) if known.panel.id == new.panel.id => *known = new,
      _ => panels.insert(place, new),
   }
}

pub fn remove(ids: &[u64]) {
   let is_gone = locked(&PANELS)
      .extract_if(.., |shown| ids.contains(&shown.panel.id))
      .count()
      > 0;
   if is_gone {
      redraw();
   }
}

pub fn redraw() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::Panel]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   crate::accessories::invalidate_discord_windows();
}

fn keep_moving() {
   static STARTED: Once = Once::new();

   STARTED.call_once(|| {
      let ticker = thread::Builder::new().name("velacord-panel-tick".to_owned());
      let tick = || {
         loop {
            thread::sleep(TICK);
            if locked(&PANELS).iter().any(|shown| shown.panel.moves()) {
               redraw();
            }
         }
      };
      if let Err(err) = ticker.spawn(tick) {
         log::warn!("user panel: the progress does not move on its own: {err}");
      }
   });
}

#[cfg(test)]
mod tests {
   use super::*;

   pub fn panel(id: u64) -> Panel {
      Panel {
         id,
         title: "Song".to_owned(),
         subtitle: String::new(),
         image: None,
         buttons: Vec::new(),
         progress: None,
      }
   }

   pub fn button(label: &str) -> Button {
      Button {
         id:     1,
         icon:   None,
         label:  label.to_owned(),
         active: false,
      }
   }

   pub fn progress(value: f32, end: &str) -> Progress {
      Progress {
         start: "0:00".to_owned(),
         end: end.to_owned(),
         value,
      }
   }

   fn shown(label: &str) -> Shown {
      Shown {
         panel: Panel {
            buttons: vec![button(label)],
            progress: Some(progress(0.5, "0:10")),
            ..panel(1)
         },
         since: 1000,
      }
   }

   #[test]
   fn a_clock_is_read_in_seconds() {
      assert_eq!(seconds("0:07"), Some(7));
      assert_eq!(seconds("3:20"), Some(200));
      assert_eq!(seconds("1:00:01"), Some(3601));
      assert_eq!(seconds(" 2 : 5 "), Some(125));
      assert_eq!(seconds("live"), None);
      assert_eq!(seconds(""), None);
   }

   #[test]
   fn a_running_song_moves_on_for_a_moment() {
      let running = shown("Pause");
      let value = |end: &str, now| running.value(&progress(0.5, end), now);
      let near = |left: f32, right: f32| (left - right).abs() < 0.0001;

      assert!(near(value("0:10", 1000), 0.5));
      assert!(near(value("0:10", 2000), 0.6));
      assert!(near(value("0:10", 2500), 0.65));
      assert!(near(value("0:10", 90_000), 0.65));
      assert!(near(value("0:10", 0), 0.5));
      assert!(near(value("0:00", 2000), 0.5));
      assert!(near(value("live", 2000), 0.5));
      assert!(near(running.value(&progress(0.95, "0:10"), 2500), 1.0));
      assert!(near(running.value(&progress(7.0, "live"), 2500), 1.0));
   }

   #[test]
   fn a_paused_song_stands_still() {
      let paused = shown("Play");
      let value = paused.value(&progress(0.5, "0:10"), 2000);
      assert!((value - 0.5).abs() < 0.0001);
      assert!(!paused.panel.moves());
      assert!(shown("Pause").panel.moves());
      let without_bar = Panel {
         buttons: vec![button("Pause")],
         ..panel(1)
      };
      assert!(!without_bar.moves());
   }

   #[test]
   fn panels_stay_in_the_order_they_were_made() {
      let mut panels = Vec::new();
      for (since, id) in [5, 2, 9, 2].into_iter().enumerate() {
         put(&mut panels, Shown {
            panel: panel(id),
            since: since as u64,
         });
      }
      let kept = Vec::from_iter(panels.iter().map(|shown| (shown.panel.id, shown.since)));
      assert_eq!(kept, [(2, 3), (5, 0), (9, 2)]);
   }
}
