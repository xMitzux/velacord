use crate::velacord::plugin::{
   json::Value,
   ui::{
      Glyph,
      GlyphArt,
      Piece,
   },
};

const ART: &str = "https://velacord.dev/assets/platform-indicators/";
const FIRST_BADGE: usize = 1_100_000_000;

const HEAD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"##;
const FOOT: &str = "</svg>";

const DESKTOP: &str = r##"<path fill="#fff" fill-rule="evenodd" d="M5 3h14a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-5v2h2.5a1 1 0 0 1 0 2h-9a1 1 0 0 1 0-2H10v-2H5a3 3 0 0 1-3-3V6a3 3 0 0 1 3-3zM5 5a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1V6a1 1 0 0 0-1-1z"/>"##;
const MOBILE: &str = r##"<path fill="#fff" fill-rule="evenodd" d="M7.5 1.5h9A2.5 2.5 0 0 1 19 4v16a2.5 2.5 0 0 1-2.500 2.500h-9A2.5 2.5 0 0 1 5 20V4A2.5 2.5 0 0 1 7.500 1.500zM7.500 4a.5.5 0 0 0-.5.5v12a.5.5 0 0 0 .5.5h9a.5.5 0 0 0 .5-.5v-12a.5.5 0 0 0-.5-.5zM11 18.75a.75.75 0 0 0 0 1.5h2a.75.75 0 0 0 0-1.5z"/>"##;
const WEB: &str = r##"<g fill="none" stroke="#fff" stroke-width="2"><circle cx="12" cy="12" r="9.5"/><ellipse cx="12" cy="12" rx="4" ry="9.5"/><path d="M3.2 8.7h17.6M3.2 15.3h17.6"/></g>"##;
const CONSOLE: &str = r##"<path fill="#fff" fill-rule="evenodd" d="M7.5 5h9A6.5 6.5 0 0 1 23 11.5v3.2a4.3 4.3 0 0 1-7.900 2.400l-.5-.8a1.500 1.500 0 0 0-1.300-.7h-2.600a1.500 1.500 0 0 0-1.300.7l-.5.8A4.300 4.300 0 0 1 1 14.700V11.500A6.500 6.500 0 0 1 7.500 5zM6.400 7.700v1.700H4.700v2h1.700v1.700h2v-1.700h1.700v-2H8.400V7.700zM14.100 11.800a1.300 1.300 0 1 0 2.600 0a1.300 1.300 0 1 0-2.600 0zM16.900 9a1.300 1.300 0 1 0 2.600 0a1.300 1.300 0 1 0-2.600 0z"/>"##;
const HEADSET: &str = r##"<path fill="#fff" fill-rule="evenodd" d="M5 5.500h14a4 4 0 0 1 4 4v5a4 4 0 0 1-4 4h-2.600a3 3 0 0 1-2.500-1.350l-.700-1.050a1.440 1.440 0 0 0-2.400 0l-.700 1.050A3 3 0 0 1 7.600 18.500H5a4 4 0 0 1-4-4v-5a4 4 0 0 1 4-4zM4.600 11.500a2.600 2.600 0 1 0 5.200 0a2.600 2.600 0 1 0-5.200 0zM14.200 11.500a2.600 2.600 0 1 0 5.200 0a2.600 2.600 0 1 0-5.200 0z"/>"##;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
   Idle,
   Busy,
   Online,
}

impl Status {
   fn read(name: &str) -> Option<Self> {
      match name {
         "online" => Some(Self::Online),
         "idle" => Some(Self::Idle),
         "dnd" => Some(Self::Busy),
         _ => None,
      }
   }

   const fn file(self) -> &'static str {
      match self {
         Self::Online => "online",
         Self::Idle => "idle",
         Self::Busy => "dnd",
      }
   }

   const fn title(self) -> &'static str {
      match self {
         Self::Online => "Online",
         Self::Idle => "Idle",
         Self::Busy => "Do Not Disturb",
      }
   }

   const fn color(self) -> u32 {
      match self {
         Self::Online => 0xFF23_A55A,
         Self::Idle => 0xFFF0_B232,
         Self::Busy => 0xFFF2_3F43,
      }
   }
}

struct Device {
   key:   &'static str,
   title: &'static str,
   text:  &'static str,
   shape: &'static str,
}

const DEVICES: [Device; 5] = [
   Device {
      key:   "desktop",
      title: "Desktop",
      text:  "\u{1F5A5}\u{FE0F}",
      shape: DESKTOP,
   },
   Device {
      key:   "mobile",
      title: "Mobile",
      text:  "\u{1F4F1}",
      shape: MOBILE,
   },
   Device {
      key:   "web",
      title: "Web",
      text:  "\u{1F310}",
      shape: WEB,
   },
   Device {
      key:   "embedded",
      title: "Console",
      text:  "\u{1F3AE}",
      shape: CONSOLE,
   },
   Device {
      key:   "vr",
      title: "VR",
      text:  "\u{1F97D}",
      shape: HEADSET,
   },
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Online([Option<Status>; DEVICES.len()]);

fn text(json: &Value, key: &str) -> Option<String> {
   json.get(key)?.text()
}

fn hex(text: &str) -> String {
   text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn link(device: &Device, status: Status, pixels: bool) -> String {
   let kind = if pixels { "png" } else { "svg" };
   format!("{ART}{}-{}.{kind}", device.key, status.file())
}

impl Online {
   pub fn from_presence(presence: &Value) -> Option<Self> {
      if text(presence, "status").is_some_and(|status| Status::read(&status).is_none()) {
         return Some(Self::default());
      }
      let client = presence.get("client_status")?;
      Some(Self(std::array::from_fn(|place| {
         Status::read(&text(&client, DEVICES[place].key)?)
      })))
   }

   pub fn from_sessions(sessions: &[Value]) -> Self {
      let mut online = Self::default();
      for session in sessions {
         let client = session
            .get("client_info")
            .and_then(|info| text(&info, "client"));
         let status = text(session, "status").and_then(|status| Status::read(&status));
         let place = DEVICES
            .iter()
            .position(|device| Some(device.key) == client.as_deref());
         if let (Some(place), Some(_)) = (place, status)
            && text(session, "session_id").as_deref() != Some("all")
         {
            online.0[place] = online.0[place].max(status);
         }
      }
      online
   }

   pub fn is_nothing(&self) -> bool {
      self.0.iter().all(Option::is_none)
   }

   fn each(&self) -> impl Iterator<Item = (usize, &'static Device, Status)> {
      self
         .0
         .into_iter()
         .zip(&DEVICES)
         .enumerate()
         .filter_map(|(place, (status, device))| Some((place, device, status?)))
   }

   pub fn pieces(&self, pixels: bool) -> Vec<Piece> {
      self
         .each()
         .map(|(_, device, status)| Piece {
            text:  device.text.to_owned(),
            color: Some(status.color()),
            icons: vec![Glyph {
               art:   GlyphArt::Svg(format!("{HEAD}{}{FOOT}", device.shape)),
               color: Some(status.color()),
               uri:   Some(format!(
                  "{}#velacord-tip={} \u{b7} {}",
                  link(device, status, pixels),
                  device.title,
                  status.title()
               )),
            }],
         })
         .collect()
   }

   pub fn badges(&self, pixels: bool) -> Vec<String> {
      self
         .each()
         .map(|(place, device, status)| {
            let id = FIRST_BADGE + place * 10 + status as usize;
            let link = link(device, status, pixels);
            format!(
               r#"{{"id":"{id}","description":"{} \u00b7 {}","icon":"phx_u_{}","simple_icon_url":"{link}"}}"#,
               device.title,
               status.title(),
               hex(&link)
            )
         })
         .collect()
   }
}
