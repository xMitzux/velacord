use plugin_harness::with_plugin;

#[test]
fn gives_an_upload_ten_random_characters() {
   with_plugin(|app| {
      let names = app.upload(&["holiday-in-rome.png"]);
      assert_eq!(names.len(), 1, "{names:?}");
      let (name, kind) = names[0].split_once('.').expect("the name keeps its ending");
      assert_eq!((name.len(), kind), (10, "png"));
      assert!(
         name.chars().all(|letter| letter.is_ascii_alphanumeric()),
         "{name}"
      );
   });
}

#[test]
fn gives_every_upload_the_set_name() {
   with_plugin(|app| {
      app.set("method", "consistent");
      app.set("prefix", "up_");
      let names = app.upload(&["holiday-in-rome.png", "notes.txt"]);
      assert_eq!(names, ["up_image.png", "up_image.txt"]);
   });
}
