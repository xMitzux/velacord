pub const SAMPLE_RATE: u32 = 22_050;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wave {
   Sine,
   Square,
   Triangle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
   pub hz:    f32,
   pub ms:    u32,
   pub wave:  Wave,
   pub slide: f32,
}

impl Note {
   #[must_use]
   pub const fn new(hz: f32, ms: u32) -> Self {
      Self {
         hz,
         ms,
         wave: Wave::Sine,
         slide: 0.0,
      }
   }

   #[must_use]
   pub const fn rest(ms: u32) -> Self {
      Self::new(0.0, ms)
   }

   #[must_use]
   pub const fn wave(mut self, wave: Wave) -> Self {
      self.wave = wave;
      self
   }

   #[must_use]
   pub const fn slide(mut self, hz_per_second: f32) -> Self {
      self.slide = hz_per_second;
      self
   }
}

#[must_use]
pub fn wav(samples: &[i16]) -> Vec<u8> {
   let data = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX);
   let mut out = Vec::with_capacity(44 + samples.len() * 2);
   out.extend_from_slice(b"RIFF");
   out.extend_from_slice(&(36 + data).to_le_bytes());
   out.extend_from_slice(b"WAVEfmt ");
   out.extend_from_slice(&16_u32.to_le_bytes());
   out.extend_from_slice(&1_u16.to_le_bytes());
   out.extend_from_slice(&1_u16.to_le_bytes());
   out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
   out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
   out.extend_from_slice(&2_u16.to_le_bytes());
   out.extend_from_slice(&16_u16.to_le_bytes());
   out.extend_from_slice(b"data");
   out.extend_from_slice(&data.to_le_bytes());
   for sample in samples {
      out.extend_from_slice(&sample.to_le_bytes());
   }
   out
}

fn shape(wave: Wave, phase: f32) -> f32 {
   let turn = phase - phase.floor();
   match wave {
      Wave::Sine => (turn * std::f32::consts::TAU).sin(),
      Wave::Square => {
         if turn < 0.5 {
            0.6
         } else {
            -0.6
         }
      },
      Wave::Triangle => 4.0 * (turn - 0.5).abs() - 1.0,
   }
}

#[must_use]
#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   reason = "sample math stays far inside the i16 and f32 ranges"
)]
pub fn melody(notes: &[Note], loudness: f32) -> Vec<u8> {
   let rate = SAMPLE_RATE as f32;
   let loudness = loudness.clamp(0.0, 1.0) * f32::from(i16::MAX) * 0.8;
   let mut samples = Vec::new();
   for note in notes {
      let count = (u64::from(note.ms) * u64::from(SAMPLE_RATE) / 1000) as usize;
      let fade = (count / 8).clamp(1, 600) as f32;
      let mut phase = 0.0_f32;
      for index in 0..count {
         if note.hz <= 0.0 {
            samples.push(0);
            continue;
         }
         let at = index as f32;
         let hz = (note.hz + note.slide * at / rate).max(20.0);
         phase += hz / rate;
         let envelope = (at / fade).min(1.0) * ((count as f32 - at) / fade).min(1.0);
         samples.push((shape(note.wave, phase) * envelope * loudness) as i16);
      }
   }
   wav(&samples)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn wav_header_matches_the_samples() {
      let bytes = wav(&[0, 1, -1]);
      assert_eq!(&bytes[..4], b"RIFF");
      assert_eq!(&bytes[8..12], b"WAVE");
      assert_eq!(
         u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]),
         6
      );
      assert_eq!(bytes.len(), 50);
   }

   #[test]
   fn melody_lasts_as_long_as_its_notes() {
      let bytes = melody(&[Note::new(440.0, 100), Note::rest(100)], 0.5);
      assert_eq!(bytes.len(), 44 + 2 * 2 * 2205);
      assert!(bytes[44..].iter().any(|&byte| byte != 0));
   }
}
