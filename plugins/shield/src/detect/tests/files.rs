use crate::detect::files::{
   Entry,
   FileLevel,
   Listing,
   assess,
   disguised_as,
   is_inspectable,
   is_program,
   is_quiet_when_clean,
};

#[test]
fn disguised_files_and_new_file_types() {
   assert_eq!(
      disguised_as("cute_cat.png", &[0x4d, 0x5a, 0x90, 0]),
      Some("a Windows program")
   );
   assert_eq!(
      disguised_as("invoice.pdf", &[0x52, 0x61, 0x72, 0x21]),
      Some("a RAR archive")
   );
   assert_eq!(disguised_as("report.docx", &[0x50, 0x4b, 3, 4]), None);
   assert_eq!(disguised_as("photo.jpg", &[0xff, 0xd8, 0xff, 0xe0]), None);
   assert!(is_program("Docs.search-ms") && is_program("help.chm") && is_program("addin.xll"));
   assert!(
      is_inspectable("project/package.json")
         && is_inspectable("x.plugin.js")
         && is_inspectable("a.docm")
   );
   assert!(is_quiet_when_clean("cv.pdf") && !is_quiet_when_clean("game.exe"));
}

#[test]
fn ordinary_files_are_not_called_disguised() {
   assert_eq!(disguised_as("bank-export.xls", b"<html><head>"), None);
   assert_eq!(disguised_as("letter.doc", &[0x50, 0x4b, 3, 4]), None);
   assert!(disguised_as("cat.png", "\u{feff}<script>x".as_bytes()).is_some());
}

fn entry(name: &str, encrypted: bool) -> Entry {
   Entry {
      name: name.to_owned(),
      dir: name.ends_with('/'),
      encrypted,
   }
}

fn listing(entries: Vec<Entry>) -> Listing {
   Listing {
      entries,
      ..Listing::default()
   }
}

#[test]
fn archives_with_programs_are_dangerous() {
   let result = assess(&listing(vec![
      entry("Game/", false),
      entry("Game/Launcher.exe", false),
      entry("Game/readme.txt", false),
   ]));
   assert_eq!(result.level, FileLevel::Danger);
   assert!(result.findings[0].text.contains("Launcher.exe"));

   let disguised = assess(&listing(vec![entry("photo.png.exe", false)]));
   assert!(
      disguised.findings[0]
         .text
         .starts_with("Disguised as a picture")
   );

   let locked = assess(&listing(vec![entry("notes.txt", true)]));
   assert_eq!(locked.level, FileLevel::Warn);
   assert!(
      locked.findings[0]
         .text
         .starts_with("Everything password-protected")
   );

   let fine = assess(&listing(vec![entry("a.txt", false), entry("b.png", false)]));
   assert_eq!(fine.level, FileLevel::Ok);
   assert_eq!(fine.findings[0].text, "2 files, no programs inside.");

   let site = assess(&listing(vec![
      entry("site/index.html", false),
      entry("site/app.js", false),
   ]));
   assert_eq!(site.level, FileLevel::Ok);
   assert!(
      site
         .findings
         .iter()
         .any(|f| f.text.starts_with("Website scripts: app.js"))
   );
}
