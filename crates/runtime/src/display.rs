const SPECIAL: &[(&str, &str)] = &[
   ("nsfw", "NSFW"),
   ("gif", "GIF"),
   ("gifs", "GIFs"),
   ("url", "URL"),
   ("urls", "URLs"),
   ("f1", "F1"),
   ("ui", "UI"),
   ("api", "API"),
   ("dm", "DM"),
   ("dms", "DMs"),
   ("ctrl", "Ctrl"),
   ("dearrow", "DeArrow"),
   ("taptap", "TapTap"),
   ("reviewdb", "ReviewDB"),
   ("fakenitro", "Fake Nitro"),
   ("tts", "TTS"),
   ("id", "ID"),
   ("ids", "IDs"),
   ("css", "CSS"),
   ("ram", "RAM"),
   ("whos", "Who's"),
   ("dnd", "DND"),
   ("github", "GitHub"),
   ("youtube", "YouTube"),
   ("usrbg", "User Backgrounds"),
];

pub fn display_name(name: &str) -> String {
   name
      .split(['-', '_'])
      .filter(|word| !word.is_empty())
      .map(|word| {
         let lower = word.to_ascii_lowercase();
         SPECIAL
            .iter()
            .find(|(raw, _)| *raw == lower)
            .map_or_else(
               || {
                  let mut chars = lower.chars();
                  chars.next().map_or_else(String::new, |first| {
                     first.to_uppercase().chain(chars).collect()
                  })
               },
               |(_, pretty)| (*pretty).to_owned(),
            )
      })
      .collect::<Vec<_>>()
      .join(" ")
}

#[cfg(test)]
mod tests {
   use super::display_name;

   #[test]
   fn plugin_names_read_like_titles() {
      assert_eq!(display_name("no-ads"), "No Ads");
      assert_eq!(display_name("blur-nsfw"), "Blur NSFW");
      assert_eq!(display_name("clear-urls"), "Clear URLs");
      assert_eq!(display_name("no-f1"), "No F1");
      assert_eq!(display_name("gif-paste"), "GIF Paste");
      assert_eq!(display_name("ctrl-enter-send"), "Ctrl Enter Send");
      assert_eq!(display_name("dearrow"), "DeArrow");
      assert_eq!(display_name("velacord_plugin"), "Velacord Plugin");
      assert_eq!(display_name("whos-watching"), "Who's Watching");
      assert_eq!(display_name("auto-dnd-while-playing"), "Auto DND While Playing");
      assert_eq!(display_name("github-repos"), "GitHub Repos");
      assert_eq!(display_name(""), "");
   }
}
