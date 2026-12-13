use plugin_harness::scenario;

scenario!(leaves_messages_alone_until_switched_on, |app| {
   assert_eq!(app.send("hello there").as_deref(), Some("hello there"));
});

scenario!(uwuifies_what_you_send_once_switched_on, |app| {
   app.setting("everything").switch(true);

   let sent = app.send("hello really lovely friend").expect("the message is sent");
   assert!(sent.contains("hewwo"), "{sent}");
   assert!(sent.contains("wuvwy"), "{sent}");
   assert_eq!(app.send("/shrug").as_deref(), Some("/shrug"));
});
