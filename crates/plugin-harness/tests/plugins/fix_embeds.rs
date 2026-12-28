use plugin_harness::{
   App,
   with_plugin,
};

fn becomes(app: &App, link: &str, mirror: &str) {
   assert_eq!(app.send(link).as_deref(), Some(mirror));
}

#[test]
fn sends_links_through_the_default_mirrors() {
   with_plugin(|app| {
      becomes(
         app,
         "https://x.com/velacord/status/1",
         "https://fixupx.com/velacord/status/1",
      );
      becomes(
         app,
         "https://www.instagram.com/reel/abc/",
         "https://kkinstagram.com/reel/abc/",
      );
   });
}

#[test]
fn leaves_a_site_that_is_switched_off() {
   with_plugin(|app| {
      app.set("twitter", false);
      becomes(
         app,
         "https://x.com/velacord/status/1",
         "https://x.com/velacord/status/1",
      );
   });
}

#[test]
fn prefers_a_custom_mirror() {
   with_plugin(|app| {
      app.set("customTwitterDomain", "example.org");
      becomes(
         app,
         "https://twitter.com/velacord/status/1",
         "https://example.org/velacord/status/1",
      );
   });
}
