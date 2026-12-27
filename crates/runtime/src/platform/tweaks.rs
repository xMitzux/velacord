use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
   Av1,
   H264,
   H265,
   Vp8,
   Vp9,
}

const CODECS: [(&str, VideoCodec); 5] = [
   ("AV1", VideoCodec::Av1),
   ("H264", VideoCodec::H264),
   ("H265", VideoCodec::H265),
   ("VP8", VideoCodec::Vp8),
   ("VP9", VideoCodec::Vp9),
];

impl VideoCodec {
   #[must_use]
   pub const fn name(self) -> &'static str {
      CODECS[self as usize].0
   }
}

fn named<T: Copy>(table: &[(&str, T)], name: &str) -> Option<T> {
   let (_, meant) = table.iter().find(|(known, _)| *known == name)?;
   Some(*meant)
}

macro_rules! switches {
   ($($switch:ident $name:literal)*) => {
      #[derive(Clone, Copy, Debug, PartialEq, Eq)]
      pub enum Tweak {
         $($switch,)*
         QuickReactions(u8),
         ReplyPingFor(u64),
         ReplyPingRole(u64),
         SoundVolume(u8),
         StreamCodec(VideoCodec, Option<VideoCodec>),
         StreamHeight(u16),
         StreamKilobits(u32),
         StreamRate(u16),
      }

      const SWITCHES: &[(&str, Tweak)] = &[$(($name, Tweak::$switch)),*];
   };
}

switches! {
   CollapseChannels "collapse-channels"
   CtrlEnterSend "ctrl-enter-send"
   ExpandProfileRoles "expand-profile-roles"
   FavoriteMedia "favorite-media"
   GifPaste "gif-paste"
   HideFriendRequestCount "hide-friend-request-count"
   HideMessageRequestCount "hide-message-request-count"
   KeepDmCalls "keep-dm-calls"
   NativeTitlebar "native-titlebar"
   NoAfkMove "no-afk-move"
   NoAnimationMessageFade "no-animation-message-fade"
   NoF1 "no-f1"
   NoHaptics "no-haptics"
   OpenUnloadedUsers "open-unloaded-users"
   QuickDeleteButton "quick-delete-button"
   ReplyPingExcept "reply-ping-except"
   ReplyPingOff "reply-ping-off"
   ReplyPingShift "reply-ping-shift"
   SaveAvatars "save-avatars"
   SharperStreams "sharper-streams"
   SharperStreamsNvidia "sharper-streams-nvidia"
   SpotifyKeepActivityWhenIdle "spotify-keep-activity-when-idle"
   SpotifyKeepPlayingInVoice "spotify-keep-playing-in-voice"
   StayAfterForward "stay-after-forward"
   SuperReactions "super-reactions"
   UnlockStreamQuality "unlock-stream-quality"
   VoiceUnblock "voice-unblock"
   WheelLineHeight "wheel-line-height"
}

type Reading = fn(&str) -> Option<Tweak>;

fn read<T: FromStr>(value: &str, tweak: fn(T) -> Tweak) -> Option<Tweak> {
   value.parse().ok().map(tweak)
}

const WITH_A_VALUE: [(&str, Reading); 8] = [
   ("quick-reactions-", |count| {
      read(count, Tweak::QuickReactions)
   }),
   ("reply-ping-for-", |user| read(user, Tweak::ReplyPingFor)),
   ("reply-ping-role-", |role| read(role, Tweak::ReplyPingRole)),
   ("sound-volume-", |percent| read(percent, Tweak::SoundVolume)),
   ("stream-codec-", codecs),
   ("stream-height-", |pixels| read(pixels, Tweak::StreamHeight)),
   ("stream-kilobits-", |rate| read(rate, Tweak::StreamKilobits)),
   ("stream-rate-", |frames| read(frames, Tweak::StreamRate)),
];

fn codecs(names: &str) -> Option<Tweak> {
   let (first, then) = names.split_once('-')?;
   let then = match then {
      "none" => None,
      name => Some(named(&CODECS, name)?),
   };
   Some(Tweak::StreamCodec(named(&CODECS, first)?, then))
}

impl FromStr for Tweak {
   type Err = ();

   fn from_str(name: &str) -> Result<Self, ()> {
      let valued = || {
         let mut kinds = WITH_A_VALUE.iter();
         kinds.find_map(|(kind, read)| read(name.strip_prefix(kind)?))
      };
      named(SWITCHES, name).or_else(valued).ok_or(())
   }
}

#[derive(Clone, Copy, Debug)]
pub enum Holding {
   Hidden(u64),
   Tweak(u64),
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_codec_carries_its_own_name() {
      for (name, codec) in CODECS {
         assert_eq!(codec.name(), name);
      }
   }

   #[test]
   fn tweaks_are_read_by_name_and_value() {
      let read = |name: &str| name.parse::<Tweak>().ok();
      assert_eq!(read("no-f1"), Some(Tweak::NoF1));
      assert_eq!(
         read("sharper-streams-nvidia"),
         Some(Tweak::SharperStreamsNvidia)
      );
      assert_eq!(read("quick-reactions-7"), Some(Tweak::QuickReactions(7)));
      assert_eq!(read("sound-volume-100"), Some(Tweak::SoundVolume(100)));
      assert_eq!(
         read("stream-kilobits-90000"),
         Some(Tweak::StreamKilobits(90_000))
      );
      assert_eq!(read("reply-ping-role-5"), Some(Tweak::ReplyPingRole(5)));
      let both = Tweak::StreamCodec(VideoCodec::Av1, Some(VideoCodec::H264));
      assert_eq!(read("stream-codec-AV1-H264"), Some(both));
      let one = Tweak::StreamCodec(VideoCodec::Vp9, None);
      assert_eq!(read("stream-codec-VP9-none"), Some(one));
   }

   #[test]
   fn unknown_names_and_values_are_refused() {
      let wrong = [
         "",
         "NoF1",
         "no-f1-",
         "quick-reactions-",
         "sound-volume-256",
         "stream-rate-fast",
         "stream-codec-AV1",
         "stream-codec-av1-none",
         "stream-codec-AV1-H266",
      ];
      for name in wrong {
         assert_eq!(name.parse::<Tweak>(), Err(()), "{name}");
      }
   }
}
