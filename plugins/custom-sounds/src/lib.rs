use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Trouble,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      Choice,
      Control,
      IdKind,
      IdRow,
      Offer,
      OptionRow,
      Switch,
   },
   screen,
   sound::{
      self,
      Clip,
   },
   tone::{
      Note,
      Wave,
      melody,
   },
};

const COOLDOWN_MS: u64 = 1500;
const OPEN_CHANNEL: &str = "openChannel";
const VOLUME: &str = "volume";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tone {
   Chime,
   Bell,
   Pop,
   DoubleBeep,
   Rising,
}

impl Tone {
   const ALL: [Self; 5] = [
      Self::Chime,
      Self::Bell,
      Self::Pop,
      Self::DoubleBeep,
      Self::Rising,
   ];

   const fn value(self) -> &'static str {
      match self {
         Self::Chime => "chime",
         Self::Bell => "bell",
         Self::Pop => "pop",
         Self::DoubleBeep => "double",
         Self::Rising => "rising",
      }
   }

   const fn label(self) -> &'static str {
      match self {
         Self::Chime => "Chime",
         Self::Bell => "Bell",
         Self::Pop => "Pop",
         Self::DoubleBeep => "Double beep",
         Self::Rising => "Rising",
      }
   }

   fn from_value(value: &str) -> Option<Self> {
      Self::ALL.into_iter().find(|tone| tone.value() == value)
   }

   fn sound(self) -> Vec<u8> {
      let notes = match self {
         Self::Chime => {
            vec![
               Note::new(1046.5, 130),
               Note::new(1318.5, 130),
               Note::new(1568.0, 260),
            ]
         },
         Self::Bell => {
            vec![
               Note::new(880.0, 90).wave(Wave::Triangle),
               Note::new(880.0, 420).slide(-60.0),
            ]
         },
         Self::Pop => {
            vec![
               Note::new(420.0, 70).slide(5200.0),
               Note::rest(30),
               Note::new(780.0, 60),
            ]
         },
         Self::DoubleBeep => {
            vec![
               Note::new(1200.0, 90).wave(Wave::Square),
               Note::rest(70),
               Note::new(1200.0, 90).wave(Wave::Square),
            ]
         },
         Self::Rising => {
            vec![
               Note::new(523.25, 90).wave(Wave::Triangle),
               Note::new(659.25, 90).wave(Wave::Triangle),
               Note::new(783.99, 90).wave(Wave::Triangle),
               Note::new(1046.5, 180).wave(Wave::Triangle),
            ]
         },
      };
      melody(&notes, 0.7)
   }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Group {
   People,
   Channels,
   Servers,
}

impl Group {
   const ALL: [Self; 3] = [Self::People, Self::Channels, Self::Servers];

   const fn ids_key(self) -> &'static str {
      match self {
         Self::People => "people",
         Self::Channels => "channels",
         Self::Servers => "servers",
      }
   }

   const fn tone_key(self) -> &'static str {
      match self {
         Self::People => "peopleTone",
         Self::Channels => "channelsTone",
         Self::Servers => "serversTone",
      }
   }

   const fn sample_key(self) -> &'static str {
      match self {
         Self::People => "peopleSample",
         Self::Channels => "channelsSample",
         Self::Servers => "serversSample",
      }
   }

   const fn default_tone(self) -> Tone {
      match self {
         Self::People => Tone::Chime,
         Self::Channels => Tone::Pop,
         Self::Servers => Tone::Bell,
      }
   }

   const fn id_kind(self) -> IdKind {
      match self {
         Self::People => IdKind::People,
         Self::Channels => IdKind::Channels,
         Self::Servers => IdKind::Servers,
      }
   }

   fn texts(self) -> (&'static str, &'static str, &'static str, &'static str) {
      match self {
         Self::People => {
            (
               "People",
               "Messages from these people play their own tone",
               "Tone for these people",
               "Play the tone for people",
            )
         },
         Self::Channels => {
            (
               "Channels",
               "New messages in these channels play their own tone",
               "Tone for these channels",
               "Play the tone for channels",
            )
         },
         Self::Servers => {
            (
               "Servers",
               "New messages anywhere in these servers play their own tone",
               "Tone for these servers",
               "Play the tone for servers",
            )
         },
      }
   }
}

#[derive(Default)]
struct Config {
   people:       HashSet<u64>,
   channels:     HashSet<u64>,
   servers:      HashSet<u64>,
   tones:        HashMap<Group, Tone>,
   open_channel: bool,
   volume:       u8,
}

impl Config {
   fn load() -> Self {
      let mut config = Self {
         open_channel: matches!(options::read(OPEN_CHANNEL), options::Value::Switch(true)),
         volume: volume_of(options::read(VOLUME)),
         ..Self::default()
      };
      for group in Group::ALL {
         let ids = match options::read(group.ids_key()) {
            options::Value::Text(text) => ids_in(&text),
            _ => HashSet::new(),
         };
         match group {
            Group::People => config.people = ids,
            Group::Channels => config.channels = ids,
            Group::Servers => config.servers = ids,
         }
         config.tones.insert(group, tone_of(group));
      }
      config
   }

   fn tone(&self, group: Group) -> Tone {
      self
         .tones
         .get(&group)
         .copied()
         .unwrap_or(group.default_tone())
   }

   fn pick(&self, author: u64, channel: Option<u64>, guild: Option<u64>) -> Option<Group> {
      if self.people.contains(&author) {
         return Some(Group::People);
      }
      if channel.is_some_and(|channel| self.channels.contains(&channel)) {
         return Some(Group::Channels);
      }
      if guild.is_some_and(|guild| self.servers.contains(&guild)) {
         return Some(Group::Servers);
      }
      None
   }
}

thread_local! {
   static CONFIG: RefCell<Option<Config>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static LAST: Flag<u64> = const { Flag::new(0) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

fn ids_in(text: &str) -> HashSet<u64> {
   text
      .split(|c: char| c == ',' || c.is_whitespace())
      .filter_map(|part| part.trim().parse().ok())
      .collect()
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=100 first"
)]
fn volume_of(value: options::Value) -> u8 {
   match value {
      options::Value::Number(number) if number.is_finite() => {
         number.clamp(0.0, 100.0).round() as u8
      },
      _ => 60,
   }
}

fn tone_of(group: Group) -> Tone {
   match options::read(group.tone_key()) {
      options::Value::Text(text) => Tone::from_value(&text).unwrap_or(group.default_tone()),
      _ => group.default_tone(),
   }
}

fn define_settings() {
   let choices = Tone::ALL
      .into_iter()
      .map(|tone| {
         Offer {
            value: tone.value().to_owned(),
            label: tone.label().to_owned(),
         }
      })
      .collect::<Vec<_>>();
   let mut specs = Vec::new();
   for group in Group::ALL {
      let (title, description, tone_title, sample_title) = group.texts();
      specs.push(OptionRow {
         key:     group.ids_key().to_owned(),
         title:   title.to_owned(),
         about:   Some(description.to_owned()),
         control: Control::Line(String::new()),
      });
      specs.push(OptionRow {
         key:     group.tone_key().to_owned(),
         title:   tone_title.to_owned(),
         about:   None,
         control: Control::Choice(Choice {
            offers: choices.clone(),
            usual:  group.default_tone().value().to_owned(),
         }),
      });
      specs.push(OptionRow {
         key:     group.sample_key().to_owned(),
         title:   sample_title.to_owned(),
         about:   Some("Play a sample of the tone picked above".to_owned()),
         control: Control::Button(None),
      });
   }
   specs.push(OptionRow {
      key:     OPEN_CHANNEL.to_owned(),
      title:   "Also in the channel you have open".to_owned(),
      about:   Some("Play the tone even while you are looking at that channel".to_owned()),
      control: Control::Switch(Switch {
         on:    false,
         holds: None,
      }),
   });
   specs.push(OptionRow {
      key:     VOLUME.to_owned(),
      title:   "Volume".to_owned(),
      about:   Some("From 0 to 100".to_owned()),
      control: Control::Number(60.0),
   });
   options::show(&specs);
   options::show_ids(
      &Group::ALL
         .into_iter()
         .map(|group| {
            IdRow {
               key:  group.ids_key().to_owned(),
               kind: group.id_kind(),
            }
         })
         .collect::<Vec<_>>(),
   );
}

fn with_config<T>(read: impl FnOnce(&Config) -> T) -> T {
   CONFIG.with_borrow_mut(|cached| read(cached.get_or_insert_with(Config::load)))
}

async fn ring(tone: Tone, volume: u8) {
   match sound::play(Clip::Bytes(tone.sound()), volume).await {
      Ok(()) | Err(Trouble::Busy) => {},
      Err(err) => {
         app::warn(&format!("custom-sounds: play: {}", err.name()));
         if !WARNED.replace(true) {
            screen::toast("Custom Sounds can't play sounds on this computer");
         }
      },
   }
}

async fn message(payload: &Heard) {
   let Some(author) = payload.author() else {
      return;
   };
   if Some(author) == app::me() {
      return;
   }
   let channel = payload.channel();
   let guild = payload.guild();
   let Some((tone, volume, open_channel)) = with_config(|config| {
      let group = config.pick(author, channel, guild)?;
      Some((config.tone(group), config.volume, config.open_channel))
   }) else {
      return;
   };
   if !open_channel && channel.is_some() && screen::here().channel == channel {
      return;
   }
   let at = app::clock();
   if at.saturating_sub(LAST.get()) < COOLDOWN_MS {
      return;
   }
   LAST.set(at);
   ring(tone, volume).await;
}

struct CustomSounds;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Plays your own notification tones for messages from people, channels and servers you pick",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for CustomSounds {
   async fn start() -> Result<(), String> {
      define_settings();
      let all = Only::ALL;
      let hook = events::listen(Hook::Message, Event::MessageCreate, all)
         .map_err(|err| format!("messages are not available: {}", err.name()))?;
      HOOKS.set(vec![hook]);
      CONFIG.set(Some(Config::load()));
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      message(payload).await;
   }

   async fn changed(_key: String, _value: options::Value) {
      CONFIG.set(Some(Config::load()));
   }

   async fn pressed(key: String) {
      let Some(group) = Group::ALL
         .into_iter()
         .find(|group| group.sample_key() == key)
      else {
         return;
      };
      let tone = tone_of(group);
      screen::toast(&format!("Playing {}", tone.label()));
      ring(tone, volume_of(options::read(VOLUME))).await;
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn people_win_over_channels_and_servers() {
      let config = Config {
         people: HashSet::from([1]),
         channels: HashSet::from([10]),
         servers: HashSet::from([100]),
         ..Config::default()
      };
      assert_eq!(config.pick(1, Some(10), Some(100)), Some(Group::People));
      assert_eq!(config.pick(2, Some(10), Some(100)), Some(Group::Channels));
      assert_eq!(config.pick(2, Some(11), Some(100)), Some(Group::Servers));
      assert_eq!(config.pick(2, Some(11), None), None);
   }

   #[test]
   fn ids_split_on_commas_and_spaces() {
      assert_eq!(ids_in("1, 2 3,,x"), HashSet::from([1, 2, 3]));
   }
}
