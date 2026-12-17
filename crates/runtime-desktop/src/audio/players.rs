pub type Line = (&'static str, Vec<String>);

pub const SPEECH_INPUT: &str = "--stdin";

pub fn players(path: &str, volume: u8, mac: bool) -> Vec<Line> {
   let volume = volume.min(100);
   let part = format!("{:.2}", f32::from(volume) / 100.0);
   let path = path.to_owned();
   if mac {
      return vec![("afplay", vec!["-v".to_owned(), part, path])];
   }
   let wav = path
      .rsplit_once('.')
      .is_some_and(|(_, kind)| kind.eq_ignore_ascii_case("wav"));
   let mut lines = vec![
      ("pw-play", vec![format!("--volume={part}"), path.clone()]),
      ("paplay", vec![
         format!("--volume={}", u32::from(volume) * 65_536 / 100),
         path.clone(),
      ]),
   ];
   if wav {
      lines.push(("aplay", vec!["-q".to_owned(), path]));
   }
   lines
}

pub fn words_per_minute(rate: i8) -> u32 {
   let pace = 175.0 * 3.0_f32.powf(f32::from(rate.clamp(-10, 10)) / 10.0);
   (pace.round() as u32).clamp(80, 450)
}

pub fn speakers(text: &str, volume: u8, rate: i8, mac: bool) -> Vec<Line> {
   let volume = volume.min(100);
   let words = words_per_minute(rate).to_string();
   if mac {
      return vec![("say", vec!["-r".to_owned(), words, "-f".to_owned(), "-".to_owned()])];
   }
   let espeak = vec![
      "-a".to_owned(),
      volume.to_string(),
      "-s".to_owned(),
      words,
      SPEECH_INPUT.to_owned(),
   ];
   vec![
      ("spd-say", vec![
         "-w".to_owned(),
         "-i".to_owned(),
         (i16::from(volume) * 2 - 100).to_string(),
         "-r".to_owned(),
         (i16::from(rate.clamp(-10, 10)) * 10).to_string(),
         "--".to_owned(),
         text.to_owned(),
      ]),
      ("espeak-ng", espeak.clone()),
      ("espeak", espeak),
   ]
}

pub fn spoken_input(text: &str, volume: u8, mac: bool) -> String {
   if !mac {
      return text.to_owned();
   }
   let plain = text.replace("[[", "[ [");
   format!("[[volm {:.2}]] {plain}", f32::from(volume.min(100)) / 100.0)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn volume_reaches_each_player_in_its_own_scale() {
      assert_eq!(players("/a b.wav", 50, false), [
         ("pw-play", vec!["--volume=0.50".to_owned(), "/a b.wav".to_owned()]),
         ("paplay", vec!["--volume=32768".to_owned(), "/a b.wav".to_owned()]),
         ("aplay", vec!["-q".to_owned(), "/a b.wav".to_owned()]),
      ]);
      assert_eq!(players("/a.wav", 200, true), [(
         "afplay",
         vec!["-v".to_owned(), "1.00".to_owned(), "/a.wav".to_owned()]
      )]);
   }

   #[test]
   fn only_wav_goes_to_aplay() {
      assert!(players("/a.mp3", 50, false).iter().all(|line| line.0 != "aplay"));
   }

   #[test]
   fn spoken_text_stays_one_argument_after_the_options_end() {
      let text = "-C; rm -rf / $(id)";
      let lines = speakers(text, 100, 10, false);
      let (name, spd) = &lines[0];
      assert_eq!(*name, "spd-say");
      assert_eq!(spd[..5], ["-w", "-i", "100", "-r", "100"]);
      assert_eq!(spd[5..], ["--", text]);
      assert!(lines[1..].iter().all(|(_, line)| !line.iter().any(|arg| arg == text)));
   }

   #[test]
   fn speech_pace_follows_the_rate() {
      assert_eq!(words_per_minute(0), 175);
      assert_eq!(words_per_minute(-10), 80);
      assert_eq!(words_per_minute(10), 450);
   }

   #[test]
   fn mac_speech_takes_no_commands_from_the_text() {
      assert_eq!(
         spoken_input("a [[volm 1]] b", 30, true),
         "[[volm 0.30]] a [ [volm 1]] b"
      );
      assert_eq!(spoken_input("a [[b", 30, false), "a [[b");
   }
}
