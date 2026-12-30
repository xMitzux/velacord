use velacord_sdk::{
   Tree,
   marks::{
      Drawing,
      Piece,
      Symbol,
   },
};

const ART: &str = "https://velacord.dev/assets/platform-indicators/";
const FIRST_BADGE: usize = 1_100_000_000;

pub const IN_LISTS: &str = "0 0 24 24";
pub const IN_CHATS: &str = "-3.12 -3.12 30.24 30.24";

const HEAD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox=""##;
const FOOT: &str = "</svg>";

const DESKTOP: &str = r##"<path fill="#fff" fill-rule="evenodd" d="M5 3h14a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3V6a3 3 0 0 1 3-3zM8.800 5.300v9l2.500-2.200h3.900zM8 19h8a1 1 0 0 1 0 2H8a1 1 0 0 1 0-2z"/>"##;
const MOBILE: &str = r##"<path fill="#fff" fill-rule="evenodd" d="M8.5 2.8h7.01a2.63 2.63 0 0 1 2.63 2.63v13.14a2.63 2.63 0 0 1-2.63 2.63H8.5a2.63 2.63 0 0 1-2.63-2.63v-13.14a2.63 2.63 0 0 1 2.63-2.63zM9.37 7.01a1.23 1.23 0 0 0-1.23 1.23v3.68A1.23 1.23 0 0 0 9.37 13.14h0.61v2.02l2.19-2.02H14.63a1.23 1.23 0 0 0 1.23-1.23V8.23A1.23 1.23 0 0 0 14.63 7.01zM10.25 17.78a0.74 0.74 0 0 0 0 1.49h3.5a0.74 0.74 0 0 0 0-1.49z"/>"##;
const WEB: &str = r##"<g fill="none" stroke="#fff" stroke-width="2.1"><circle cx="12" cy="12" r="8.2"/><ellipse cx="12" cy="12" rx="4.1" ry="8.2"/><path stroke-width="2.4" d="M3.8 12h16.4"/></g>"##;
const CONSOLE: &str = r##"<path fill="#fff" fill-rule="evenodd" d="M7.8 4.5h8.4A6.3 6.3 0 0 1 22.5 10.8v4.5a4.2 4.2 0 0 1-7.7 2.3l-.6-.9a1.5 1.5 0 0 0-1.3-.7h-1.8a1.5 1.5 0 0 0-1.3.7l-.6.9a4.2 4.2 0 0 1-7.7-2.3v-4.5A6.3 6.3 0 0 1 7.8 4.5zM6.6 7.7v2h-2v2h2v2h2v-2h2v-2h-2v-2zM13.7 12.2a1.3 1.3 0 1 0 2.6 0a1.3 1.3 0 1 0-2.6 0zM16.5 9.4a1.3 1.3 0 1 0 2.6 0a1.3 1.3 0 1 0-2.6 0z"/>"##;
const HEADSET: &str = r##"<path fill="none" stroke="#fff" stroke-width="2.14" stroke-linecap="round" d="M5.01 8.11C6.07 5.49 8.7 4.23 12 4.23s5.93 1.26 6.99 3.89"/><path fill="#fff" fill-rule="evenodd" d="M5.2 9.57h13.6a3.4 3.4 0 0 1 3.4 3.4v4.47a3.4 3.4 0 0 1-3.4 3.4h-2.43a2.91 2.91 0 0 1-2.23-1.07l-.87-1.07a1.65 1.65 0 0 0-2.53 0l-.87 1.07a2.91 2.91 0 0 1-2.23 1.07H5.2a3.4 3.4 0 0 1-3.4-3.4v-4.47A3.4 3.4 0 0 1 5.2 9.57zM6.17 12.1a1.46 1.46 0 0 0-1.46 1.46v1.26a0.87 0.87 0 0 0 1.75 0v-.97h3.11a0.87 0.87 0 0 0 0-1.75z"/>"##;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
   Idle,
   Busy,
   Online,
}

struct Look {
   status: Status,
   word:   &'static str,
   title:  &'static str,
   color:  u32,
}

static LOOKS: [Look; 3] = [
   Look {
      status: Status::Idle,
      word:   "idle",
      title:  "Idle",
      color:  0xFFF0_B232,
   },
   Look {
      status: Status::Busy,
      word:   "dnd",
      title:  "Do Not Disturb",
      color:  0xFFF2_3F43,
   },
   Look {
      status: Status::Online,
      word:   "online",
      title:  "Online",
      color:  0xFF23_A55A,
   },
];

impl Status {
   fn read(word: &str) -> Option<Self> {
      let look = LOOKS.iter().find(|look| look.word == word)?;
      Some(look.status)
   }

   const fn look(self) -> &'static Look {
      &LOOKS[self as usize]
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

fn hex(text: &str) -> String {
   text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn link(device: &Device, status: Status) -> String {
   format!("{ART}{}-{}.svg?v=4", device.key, status.look().word)
}

impl Online {
   pub fn from_presence(presence: &Tree) -> Option<Self> {
      if presence
         .text("status")
         .is_some_and(|status| Status::read(&status).is_none())
      {
         return Some(Self::default());
      }
      let client = presence.at("client_status")?;
      Some(Self(std::array::from_fn(|place| {
         Status::read(&client.text(DEVICES[place].key)?)
      })))
   }

   pub fn from_sessions(sessions: &[Tree]) -> Self {
      let mut online = Self::default();
      for session in sessions {
         let client = session.text("client_info/client");
         let status = session
            .text("status")
            .and_then(|status| Status::read(&status));
         let place = DEVICES
            .iter()
            .position(|device| Some(device.key) == client.as_deref());
         if let (Some(place), Some(_)) = (place, status)
            && session.text("session_id").as_deref() != Some("all")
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

   pub fn drawing(&self, view: &str) -> Drawing {
      let (texts, symbols) = self
         .each()
         .map(|(_, device, status)| {
            let look = status.look();
            let art = format!("{HEAD}{view}\">{}{FOOT}", device.shape);
            let tip = format!("#velacord-tip={} \u{b7} {}", device.title, look.title);
            (device.text, Symbol::svg(art, look.color).linked(tip))
         })
         .unzip::<_, _, String, Vec<_>>();
      Drawing::row([Piece::words(texts).with(symbols)])
   }

   pub fn badges(&self) -> Vec<String> {
      self
         .each()
         .map(|(place, device, status)| {
            let id = FIRST_BADGE + place * 10 + status as usize;
            let link = link(device, status);
            format!(
               r#"{{"id":"{id}","description":"{} \u00b7 {}","icon":"phx_u_{}","simple_icon_url":"{link}"}}"#,
               device.title,
               status.look().title,
               hex(&link)
            )
         })
         .collect()
   }
}
