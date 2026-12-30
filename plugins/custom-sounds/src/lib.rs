use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   Hold,
   Trouble,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   options,
   options::{
      Choice,
      Control,
      IdKind,
      IdRow,
      Offer,
      OptionRow,
   },
   screen,
   sound,
   sound::Clip,
   tone::{
      Note,
      Wave,
      melody,
   },
   wording,
};

const REST_BETWEEN: u64 = 1500;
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

const TONES: [(Tone, &str, &str); 5] = [
   (Tone::Chime, "chime", "Chime"),
   (Tone::Bell, "bell", "Bell"),
   (Tone::Pop, "pop", "Pop"),
   (Tone::DoubleBeep, "double", "Double beep"),
   (Tone::Rising, "rising", "Rising"),
];

impl Tone {
   fn names(self) -> (&'static str, &'static str) {
      let row = TONES.iter().find(|row| row.0 == self);
      row.map_or(("chime", "Chime"), |row| (row.1, row.2))
   }

   fn from_value(value: &str) -> Option<Self> {
      let row = TONES.iter().find(|row| row.1 == value)?;
      Some(row.0)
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
            options::Value::Text(text) => wording::ids(&text),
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

velacord_sdk::memory! {
   CONFIG: Option<Config>;
   LAST: Cell<u64>;
   WARNED: Cell<bool>;
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "it stays between 0 and 100"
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

fn set_up_settings() {
   let choices = TONES.map(|(_, value, label)| {
      Offer {
         value: value.to_owned(),
         label: label.to_owned(),
      }
   });
   let mut specs = Vec::new();
   for group in Group::ALL {
      let (title, description, tone_title, sample_title) = group.texts();
      specs.push(OptionRow::line([group.ids_key(), title, description], ""));
      specs.push(OptionRow::of(
         [group.tone_key(), tone_title, ""],
         Control::Choice(Choice {
            offers: choices.to_vec(),
            usual:  group.default_tone().names().0.to_owned(),
         }),
      ));
      specs.push(OptionRow::button([
         group.sample_key(),
         sample_title,
         "Play a sample of the tone picked above",
      ]));
   }
   specs.push(OptionRow::switch(
      [
         OPEN_CHANNEL,
         "Also in the channel you have open",
         "Play the tone even while you are looking at that channel",
      ],
      false,
   ));
   specs.push(OptionRow::of(
      [VOLUME, "Volume", "From 0 to 100"],
      Control::Number(60.0),
   ));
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
   if at.saturating_sub(LAST.get()) < REST_BETWEEN {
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
      set_up_settings();
      let all = Only::ALL;
      events::listen(Hook::Message, Event::MessageCreate, all)
         .needed("messages are not available")?;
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
      screen::toast(&format!("Playing {}", tone.names().1));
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
}
