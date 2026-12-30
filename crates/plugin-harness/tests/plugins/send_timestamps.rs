use std::time::{
   SystemTime,
   UNIX_EPOCH,
};

use plugin_harness::with_plugin;

const DAY: u64 = 86_400;

#[test]
fn stamps_the_next_time_of_day() {
   with_plugin(|app| {
      let sent = app.send("meet at `13:37`").expect("the message goes out");
      let stamp = sent
         .strip_prefix("meet at <t:")
         .and_then(|rest| rest.strip_suffix(":t>"));
      let stamp = stamp.and_then(|seconds| seconds.parse::<u64>().ok());
      let stamp = stamp.unwrap_or_else(|| panic!("{sent:?} has no timestamp"));

      let now = SystemTime::now()
         .duration_since(UNIX_EPOCH)
         .expect("this computer has the right time")
         .as_secs();
      assert!(
         stamp >= now && stamp <= now + DAY,
         "{stamp} and {now} are over a day apart"
      );
   });
}

#[test]
fn leaves_other_code_alone() {
   with_plugin(|app| {
      let text = "run `cargo build`";
      assert_eq!(app.send(text).as_deref(), Some(text));
   });
}
