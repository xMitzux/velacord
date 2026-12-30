use plugin_harness::with_plugin;

#[test]
fn leaves_messages_alone_until_switched_on() {
   with_plugin(|app| assert_eq!(app.send("hello there").as_deref(), Some("hello there")));
}

#[test]
fn uwuifies_what_you_send_once_switched_on() {
   with_plugin(|app| {
      app.set("everything", true);

      let sent = app
         .send("hello really lovely friend")
         .expect("the message goes out");
      assert!(sent.contains("hewwo"), "{sent}");
      assert!(sent.contains("wuvwy"), "{sent}");
      assert_eq!(app.send("/shrug").as_deref(), Some("/shrug"));
   });
}
