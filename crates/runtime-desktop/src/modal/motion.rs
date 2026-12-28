use std::time::Instant;

#[derive(Clone, Copy)]
struct Spring {
   stiffness: f32,
   damping:   f32,
}

const OPENING: Spring = Spring {
   stiffness: 1000.0,
   damping:   48.0,
};
const CLOSING: Spring = Spring {
   stiffness: 1200.0,
   damping:   80.0,
};

impl Spring {
   fn after(self, time: f32, left: f32, speed: f32) -> (f32, f32) {
      let slowing = self.damping / 2.0;
      let inner = slowing.mul_add(slowing, -self.stiffness);
      let rate = inner.abs().sqrt();
      let turn = rate * time;
      let (even, odd, back) = if inner < 0.0 {
         (turn.cos(), turn.sin(), -left)
      } else {
         (turn.cosh(), turn.sinh(), left)
      };
      let push = slowing.mul_add(left, speed) / rate;
      let fade = (-slowing * time).exp();
      let speed = push.mul_add(rate, -slowing * left);
      let turned = back.mul_add(rate, -slowing * push);
      (
         fade * left.mul_add(even, push * odd),
         fade * speed.mul_add(even, turned * odd),
      )
   }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
   pub at:       f32,
   pub is_there: bool,
   speed:        f32,
}

impl Place {
   pub const START: Self = Self::resting(0.0);

   const fn resting(at: f32) -> Self {
      Self {
         at,
         is_there: true,
         speed: 0.0,
      }
   }
}

#[derive(Clone, Copy)]
pub struct Motion {
   from:   Place,
   to:     f32,
   spring: Spring,
   since:  Instant,
}

impl Motion {
   pub const fn opening(from: Place, since: Instant) -> Self {
      Self {
         from,
         to: 1.0,
         spring: OPENING,
         since,
      }
   }

   pub const fn closing(from: Place, since: Instant) -> Self {
      Self {
         from,
         to: 0.0,
         spring: CLOSING,
         since,
      }
   }

   pub fn place(&self, now: Instant) -> Place {
      const LONGEST: f32 = 0.45;
      const NEAR: f32 = 0.0004;
      const SLOW: f32 = 0.01;
      let there = Place::resting(self.to);
      let time = now.saturating_duration_since(self.since).as_secs_f32();
      if time >= LONGEST {
         return there;
      }
      let Place { at, speed, .. } = self.from;
      let (left, speed) = self.spring.after(time, at - self.to, speed);
      if left.abs() <= NEAR && speed.abs() <= SLOW {
         return there;
      }
      Place {
         at: self.to + left,
         is_there: false,
         speed,
      }
   }
}

#[cfg(test)]
mod tests {
   use std::time::Duration;

   use super::*;

   fn walked(spring: Spring, time: f32, mut left: f32, mut speed: f32) -> (f32, f32) {
      const STEPS: u16 = 20_000;
      let step = time / f32::from(STEPS);
      for _ in 0..STEPS {
         let pull = spring.stiffness.mul_add(-left, -spring.damping * speed);
         speed += pull * step;
         left += speed * step;
      }
      (left, speed)
   }

   #[test]
   fn the_formula_is_what_the_spring_does() {
      for spring in [OPENING, CLOSING] {
         for (left, speed) in [(-1.0, 0.0), (0.4, 6.0), (0.0, -3.0)] {
            for time in [0.02, 0.08, 0.2] {
               let (at, fast) = spring.after(time, left, speed);
               let (walked_at, walked_fast) = walked(spring, time, left, speed);
               assert!((at - walked_at).abs() < 0.004, "{at} {walked_at}");
               assert!((fast - walked_fast).abs() < 0.2, "{fast} {walked_fast}");
            }
            assert_eq!(spring.after(0.0, left, speed).0, left);
         }
      }
   }

   #[test]
   fn a_motion_ends_where_it_goes() {
      let now = Instant::now();
      let soon = now + Duration::from_millis(30);
      let late = now + Duration::from_secs(1);
      let opening = Motion::opening(Place::START, now);
      assert_eq!(opening.place(now).at, 0.0);
      let between = opening.place(soon);
      assert!(!between.is_there && between.at > 0.0);
      assert_eq!(opening.place(late), Place::resting(1.0));
      let closing = Motion::closing(between, soon);
      assert!((closing.place(soon).at - between.at).abs() < 1.0e-6);
      assert_eq!(closing.place(late), Place::START);
      assert_eq!(Motion::closing(Place::START, now).place(now), Place::START);
   }

   #[test]
   fn even_a_wild_motion_ends_in_time() {
      let now = Instant::now();
      let wild = Motion {
         from:   Place {
            speed: 1.0e6,
            ..Place::START
         },
         to:     1.0,
         spring: OPENING,
         since:  now,
      };
      assert!(!wild.place(now + Duration::from_millis(400)).is_there);
      let end = now + Duration::from_millis(451);
      assert_eq!(wild.place(end), Place::resting(1.0));
   }
}
