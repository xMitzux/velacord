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

use velacord::plugin::{
   audio::{
      AudioError,
      Sound,
      play,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Choice,
      IdKind,
      IdList,
      Kind,
      Select,
      Spec,
      SwitchSpec,
      Value as Setting,
      define,
      define_id_lists,
      get,
   },
   ui::{
      current_place,
      toast,
   },
};
use velacord_sdk::{
   Event,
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
   const ALL: [Self; 5] = [Self::Chime, Self::Bell, Self::Pop, Self::DoubleBeep, Self::Rising];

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
         Self::Pop => vec![Note::new(420.0, 70).slide(5200.0), Note::rest(30), Note::new(780.0, 60)],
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
         Self::People => IdKind::Users,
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
         open_channel: matches!(get(OPEN_CHANNEL), Setting::Switch(true)),
         volume: volume_of(get(VOLUME)),
         ..Self::default()
      };
      for group in Group::ALL {
         let ids = match get(group.ids_key()) {
            Setting::Text(text) => ids_in(&text),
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
      self.tones.get(&group).copied().unwrap_or(group.default_tone())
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
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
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
fn volume_of(value: Setting) -> u8 {
   match value {
      Setting::Number(number) if number.is_finite() => number.clamp(0.0, 100.0).round() as u8,
      _ => 60,
   }
}

fn tone_of(group: Group) -> Tone {
   match get(group.tone_key()) {
      Setting::Text(text) => Tone::from_value(&text).unwrap_or(group.default_tone()),
      _ => group.default_tone(),
   }
}

fn define_settings() {
   let choices = Tone::ALL
      .into_iter()
      .map(|tone| {
         Choice {
            value: tone.value().to_owned(),
            label: tone.label().to_owned(),
         }
      })
      .collect::<Vec<_>>();
   let mut specs = Vec::new();
   for group in Group::ALL {
      let (title, description, tone_title, sample_title) = group.texts();
      specs.push(Spec {
         key:         group.ids_key().to_owned(),
         title:       title.to_owned(),
         description: Some(description.to_owned()),
         kind:        Kind::Text(String::new()),
      });
      specs.push(Spec {
         key:         group.tone_key().to_owned(),
         title:       tone_title.to_owned(),
         description: None,
         kind:        Kind::Select(Select {
            options: choices.clone(),
            default: group.default_tone().value().to_owned(),
         }),
      });
      specs.push(Spec {
         key:         group.sample_key().to_owned(),
         title:       sample_title.to_owned(),
         description: Some("Play a sample of the tone picked above".to_owned()),
         kind:        Kind::Button(None),
      });
   }
   specs.push(Spec {
      key:         OPEN_CHANNEL.to_owned(),
      title:       "Also in the channel you have open".to_owned(),
      description: Some("Play the tone even while you are looking at that channel".to_owned()),
      kind:        Kind::Switch(SwitchSpec {
         default: false,
         holds:   None,
      }),
   });
   specs.push(Spec {
      key:         VOLUME.to_owned(),
      title:       "Volume".to_owned(),
      description: Some("From 0 to 100".to_owned()),
      kind:        Kind::Number(60.0),
   });
   define(&specs);
   define_id_lists(
      &Group::ALL
         .into_iter()
         .map(|group| {
            IdList {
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
   match play(Sound::Bytes(tone.sound()), volume).await {
      Ok(()) | Err(AudioError::Busy) => {},
      Err(err) => {
         write(Level::Warn, &format!("custom-sounds: play: {}", err.name()));
         if !WARNED.replace(true) {
            toast("Custom Sounds can't play sounds on this computer");
         }
      },
   }
}

async fn message(payload: &Payload) {
   let Some(author) = payload.author() else {
      return;
   };
   if Some(author) == current_user() {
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
   if !open_channel && channel.is_some() && current_place().channel == channel {
      return;
   }
   let at = now();
   if at.saturating_sub(LAST.get()) < COOLDOWN_MS {
      return;
   }
   LAST.set(at);
   ring(tone, volume).await;
}

struct CustomSounds;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, audio],
   description: "Plays your own notification tones for messages from people, channels and servers you pick",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for CustomSounds {
   async fn init() -> Result<(), String> {
      define_settings();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hook = subscribe(Hook::Message.into(), Event::MessageCreate.name(), all)
         .map_err(|err| format!("messages are not available: {}", err.name()))?;
      HOOKS.set(vec![hook]);
      CONFIG.set(Some(Config::load()));
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      message(payload).await;
   }

   async fn setting_changed(_key: String, _value: Setting) {
      CONFIG.set(Some(Config::load()));
   }

   async fn setting_pressed(key: String) {
      let Some(group) = Group::ALL.into_iter().find(|group| group.sample_key() == key) else {
         return;
      };
      let tone = tone_of(group);
      toast(&format!("Playing {}", tone.label()));
      ring(tone, volume_of(get(VOLUME))).await;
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
