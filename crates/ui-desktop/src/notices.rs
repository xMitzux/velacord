use std::sync::OnceLock;

use crate::system;
pub use crate::system::{
   confirm,
   notify_caps,
};

const APP: &str = "Velacord";

type InsideDiscord = Box<dyn Fn(&str, Option<&str>) -> bool + Send + Sync>;

static INSIDE_DISCORD: OnceLock<InsideDiscord> = OnceLock::new();
static BUTTONS: OnceLock<fn(&str, &str)> = OnceLock::new();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoticePowers {
   pub progress: bool,
   pub actions:  bool,
}

pub struct Ask<'a> {
   pub title:   &'a str,
   pub body:    &'a str,
   pub buttons: &'a [(&'a str, &'a str)],
   pub tag:     &'a str,
}

pub struct Progress<'a> {
   pub title:      &'a str,
   pub status:     &'a str,
   pub tag:        &'a str,
   pub share_done: f32,
   pub button:     Option<(&'a str, &'a str)>,
}

pub fn show_inside(show: impl Fn(&str, Option<&str>) -> bool + Send + Sync + 'static) {
   INSIDE_DISCORD.get_or_init(|| Box::new(show));
}

pub fn on_notification(handler: fn(&str, &str)) {
   BUTTONS.get_or_init(|| handler);
}

#[cfg(any(windows, target_os = "linux"))]
pub fn pressed(tag: &str, button: &str) {
   log::info!("[notification] {tag}: {button}");
   if let Some(&handler) = BUTTONS.get() {
      let (tag, button) = (tag.to_owned(), button.to_owned());
      crate::run_beside("velacord-notification", move || handler(&tag, &button));
   }
}

pub fn toast(message: &str) {
   log::info!("[toast] {message}");
   show(message, None);
}

pub fn notify(title: &str, body: Option<&str>) {
   let body = body.filter(|body| !body.is_empty());
   match body {
      Some(body) => log::info!("[notify] {title}: {body}"),
      None => log::info!("[notify] {title}"),
   }
   show(title, body);
}

fn show(title: &str, body: Option<&str>) {
   if INSIDE_DISCORD.get().is_some_and(|show| show(title, body)) {
      return;
   }
   let (title, body) = body.map_or((APP, title), |body| (title, body));
   system::notify(title, body);
}

pub fn alert(title: &str, body: &str) {
   log::warn!("[alert] {title}: {body}");
   system::alert(title, body);
}

#[must_use]
pub fn ask(ask: &Ask<'_>) -> bool {
   log::info!("[ask] {}: {}", ask.title, ask.body);
   notify_caps().actions && system::ask(ask)
}

#[must_use]
pub fn progress(progress: &Progress<'_>) -> bool {
   notify_caps().progress && system::progress(progress)
}
