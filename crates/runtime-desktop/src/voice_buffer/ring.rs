pub const RATE: u64 = 48_000;
pub const CHANNELS: usize = 2;

const NEAR: u64 = RATE / 50;
const TICKS_A_SECOND: u128 = 10_000_000;

pub struct Ring {
   samples: Vec<i16>,
   first:   u64,
   end:     u64,
}

impl Ring {
   pub fn new(seconds: u32, start: u64) -> Self {
      let frames = usize::try_from(u64::from(seconds) * RATE)
         .unwrap_or(0)
         .max(1);
      Self {
         samples: vec![0; frames * CHANNELS],
         first:   start,
         end:     start,
      }
   }

   const fn frames(&self) -> u64 {
      (self.samples.len() / CHANNELS) as u64
   }

   fn slot(&self, frame: u64) -> usize {
      usize::try_from(frame % self.frames()).unwrap_or(0) * CHANNELS
   }

   pub fn reach(&mut self, frame: u64) {
      if frame <= self.end {
         return;
      }
      let from = self.end.max(frame.saturating_sub(self.frames()));
      for silent in from..frame {
         let at = self.slot(silent);
         self.samples[at..at + CHANNELS].fill(0);
      }
      self.end = frame;
   }

   pub fn mix(&mut self, at: u64, samples: &[i16]) {
      let (frames, _) = samples.as_chunks::<CHANNELS>();
      self.reach(at + frames.len() as u64);
      let oldest = self.oldest();
      for (frame, sound) in (at..).zip(frames) {
         if frame < oldest {
            continue;
         }
         let slot = self.slot(frame);
         for (mixed, sample) in self.samples[slot..slot + CHANNELS].iter_mut().zip(sound) {
            *mixed = mixed.saturating_add(*sample);
         }
      }
   }

   fn oldest(&self) -> u64 {
      self.first.max(self.end.saturating_sub(self.frames()))
   }

   pub fn sound(&self) -> Vec<i16> {
      (self.oldest()..self.end)
         .flat_map(|frame| {
            let at = self.slot(frame);
            self.samples[at..at + CHANNELS].iter().copied()
         })
         .collect()
   }
}

pub fn nth_frame(ticks: u64) -> u64 {
   u64::try_from(u128::from(ticks) * u128::from(RATE) / TICKS_A_SECOND).unwrap_or(u64::MAX)
}

#[derive(Default)]
pub struct Follow(Option<u64>);

impl Follow {
   pub fn place(&mut self, stamped: u64, frames: u64) -> u64 {
      let at = match self.0 {
         Some(next) if next.abs_diff(stamped) <= NEAR => next,
         _ => stamped,
      };
      self.0 = Some(at + frames);
      at
   }
}

pub fn wav(samples: &[i16]) -> Vec<u8> {
   const HEADER: u32 = 36;
   const BYTES: u32 = 2;
   let channels = CHANNELS as u32;
   let size = u32::try_from(samples.len()).unwrap_or(u32::MAX / 4) * BYTES;
   let mut file = Vec::with_capacity(samples.len() * 2 + 44);
   file.extend(b"RIFF");
   file.extend((HEADER + size).to_le_bytes());
   file.extend(b"WAVEfmt ");
   file.extend(16_u32.to_le_bytes());
   file.extend(1_u16.to_le_bytes());
   file.extend((CHANNELS as u16).to_le_bytes());
   file.extend((RATE as u32).to_le_bytes());
   file.extend((RATE as u32 * channels * BYTES).to_le_bytes());
   file.extend(((channels * BYTES) as u16).to_le_bytes());
   file.extend((BYTES as u16 * 8).to_le_bytes());
   file.extend(b"data");
   file.extend(size.to_le_bytes());
   file.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
   file
}

#[cfg(test)]
mod tests {
   use super::*;

   fn tone(frames: usize, level: i16) -> Vec<i16> {
      vec![level; frames * CHANNELS]
   }

   #[test]
   fn two_sources_add_up_and_never_wrap() {
      let mut ring = Ring::new(1, 100);
      ring.mix(100, &tone(10, 20_000));
      ring.mix(105, &tone(10, 20_000));
      let sound = ring.sound();
      assert_eq!(sound.len(), 15 * CHANNELS);
      assert_eq!(sound[0], 20_000);
      assert_eq!(sound[5 * CHANNELS], i16::MAX);
      assert_eq!(sound[14 * CHANNELS], 20_000);
   }

   #[test]
   fn keeps_only_the_last_seconds() {
      let mut ring = Ring::new(1, 0);
      let second = usize::try_from(RATE).unwrap();
      ring.mix(0, &tone(second, 1));
      ring.mix(RATE, &tone(second / 2, 2));
      let sound = ring.sound();
      assert_eq!(sound.len(), second * CHANNELS);
      assert_eq!(sound[0], 1);
      assert_eq!(sound[sound.len() - 1], 2);
      assert_eq!(
         sound.iter().filter(|&&sample| sample == 2).count(),
         second / 2 * CHANNELS
      );
   }

   #[test]
   fn quiet_time_becomes_silence_even_after_a_long_break() {
      let mut ring = Ring::new(1, 0);
      ring.mix(0, &tone(100, 9));
      ring.reach(RATE * 100);
      let sound = ring.sound();
      assert_eq!(sound.len(), usize::try_from(RATE).unwrap() * CHANNELS);
      assert!(sound.iter().all(|&sample| sample == 0));
   }

   #[test]
   fn sound_from_before_the_start_or_too_old_is_dropped() {
      let mut ring = Ring::new(1, 1000);
      ring.mix(990, &tone(20, 5));
      assert_eq!(ring.sound(), tone(10, 5));
      ring.reach(1000 + RATE * 3);
      ring.mix(1000, &tone(20, 5));
      assert!(ring.sound().iter().all(|&sample| sample == 0));
   }

   #[test]
   fn small_clock_wobble_leaves_no_gaps() {
      let mut follow = Follow::default();
      assert_eq!(follow.place(1000, 480), 1000);
      assert_eq!(follow.place(1470, 480), 1480);
      assert_eq!(follow.place(1975, 480), 1960);
      assert_eq!(follow.place(9000, 480), 9000);
   }

   #[test]
   fn a_file_says_how_long_it_is() {
      let file = wav(&tone(10, 1));
      assert_eq!(file.len(), 44 + 40);
      assert_eq!(&file[..4], b"RIFF");
      assert_eq!(file[40..44], 40_u32.to_le_bytes());
      assert_eq!(nth_frame(10_000_000), RATE);
   }
}
