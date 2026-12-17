use std::time::{
   Duration,
   Instant,
};

use plugin_harness::{
   App,
   Event,
   Message,
   scenario,
};

fn edits(app: &App) -> Duration {
   let text = "word ".repeat(380);
   let mut slow = Vec::new();
   for id in 1000..1600u64 {
      app.gateway(Event::MessageCreate, &Message::new(id).saying(&text).decorated());
      let edited = Message::new(id).saying(&format!("{text} edited")).decorated();
      let start = Instant::now();
      app.gateway(Event::MessageUpdate, &edited);
      slow.push(start.elapsed());
   }
   for at in [0, 100, 200, 300, 400, 500, 599] {
      eprintln!("edit {at}: {:?}", slow[at]);
   }
   slow[500..].iter().sum::<Duration>() / 100
}

scenario!(stays_fast_with_a_full_history, |app| {
   let late = edits(app);
   assert!(late < Duration::from_millis(10), "an edit took {late:?}");
});

scenario!(stays_fast_when_the_history_is_saved, |app| {
   app.setting("keepAcrossRestarts").switch(true);
   let late = edits(app);
   assert!(late < Duration::from_millis(10), "an edit took {late:?}");
});
