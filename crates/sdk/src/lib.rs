pub use velacord_sdk_macros::{
   Choice,
   FromJson,
   Settings,
   Tag,
   ToJson,
   plugin,
};
pub mod since;
pub mod status;
pub mod tone;

#[doc(hidden)]
pub use talc;
#[doc(hidden)]
pub use wit_bindgen;

macro_rules! names {
   ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $variant:ident = $text:literal,)* }) => {
      $(#[$meta])*
      #[derive(Clone, Copy, Debug, PartialEq, Eq)]
      #[non_exhaustive]
      pub enum $name {
         $($(#[$doc])* $variant,)*
      }

      impl $name {
         #[must_use]
         pub const fn name(self) -> &'static str {
            match self {
               $(Self::$variant => $text,)*
            }
         }
      }

      impl std::str::FromStr for $name {
         type Err = ();

         fn from_str(name: &str) -> Result<Self, ()> {
            match name {
               $($text => Ok(Self::$variant),)*
               _ => Err(()),
            }
         }
      }
   };
}

names! {
   Event {
      Ready = "READY",
      ReadySupplemental = "READY_SUPPLEMENTAL",
      UserUpdate = "USER_UPDATE",
      UserSettingsProtoUpdate = "USER_SETTINGS_PROTO_UPDATE",
      MessageCreate = "MESSAGE_CREATE",
      MessageUpdate = "MESSAGE_UPDATE",
      MessageDelete = "MESSAGE_DELETE",
      MessageDeleteBulk = "MESSAGE_DELETE_BULK",
      GuildCreate = "GUILD_CREATE",
      GuildDelete = "GUILD_DELETE",
      GuildMemberUpdate = "GUILD_MEMBER_UPDATE",
      GuildEmojisUpdate = "GUILD_EMOJIS_UPDATE",
      GuildStickersUpdate = "GUILD_STICKERS_UPDATE",
      ChannelCreate = "CHANNEL_CREATE",
      ChannelUpdate = "CHANNEL_UPDATE",
      ChannelDelete = "CHANNEL_DELETE",
      RelationshipAdd = "RELATIONSHIP_ADD",
      RelationshipUpdate = "RELATIONSHIP_UPDATE",
      RelationshipRemove = "RELATIONSHIP_REMOVE",
      TypingStart = "TYPING_START",
      VoiceStateUpdate = "VOICE_STATE_UPDATE",
      VoiceStateUpdateBatch = "VOICE_STATE_UPDATE_BATCH",
      PassiveUpdateV2 = "PASSIVE_UPDATE_V2",
      CallCreate = "CALL_CREATE",
      CallDelete = "CALL_DELETE",
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendOp {
   Heartbeat,
   PresenceUpdate,
   VoiceStateUpdate,
   RequestGuildMembers,
}

impl SendOp {
   #[must_use]
   pub const fn op(self) -> u32 {
      match self {
         Self::Heartbeat => 1,
         Self::PresenceUpdate => 3,
         Self::VoiceStateUpdate => 4,
         Self::RequestGuildMembers => 8,
      }
   }
}

impl TryFrom<u32> for SendOp {
   type Error = u32;

   fn try_from(op: u32) -> Result<Self, u32> {
      match op {
         1 => Ok(Self::Heartbeat),
         3 => Ok(Self::PresenceUpdate),
         4 => Ok(Self::VoiceStateUpdate),
         8 => Ok(Self::RequestGuildMembers),
         other => Err(other),
      }
   }
}

names! {
   Tweak {
      HideFriendRequestCount = "hide-friend-request-count",
      HideMessageRequestCount = "hide-message-request-count",
      KeepDmCalls = "keep-dm-calls",
      NoAfkMove = "no-afk-move",
      SaveAvatars = "save-avatars",
      FavoriteMedia = "favorite-media",
      CollapseChannels = "collapse-channels",
      ExpandProfileRoles = "expand-profile-roles",
      StayAfterForward = "stay-after-forward",
      NoF1 = "no-f1",
      OpenUnloadedUsers = "open-unloaded-users",
      SuperReactions = "super-reactions",
      NoHaptics = "no-haptics",
      SpotifyKeepPlayingInVoice = "spotify-keep-playing-in-voice",
      SpotifyKeepActivityWhenIdle = "spotify-keep-activity-when-idle",
      UnlockStreamQuality = "unlock-stream-quality",
      WheelLineHeight = "wheel-line-height",
      NativeTitlebar = "native-titlebar",
      NoAnimationMessageFade = "no-animation-message-fade",
      CtrlEnterSend = "ctrl-enter-send",
      GifPaste = "gif-paste",
      ReplyPingOff = "reply-ping-off",
      ReplyPingShift = "reply-ping-shift",
      ReplyPingExcept = "reply-ping-except",
      QuickDeleteButton = "quick-delete-button",
      VoiceUnblock = "voice-unblock",
      SharperStreams = "sharper-streams",
      SharperStreamsNvidia = "sharper-streams-nvidia",
   }
}

pub const MEDIA_HIDDEN: &str = "velacord_media_hidden";

#[must_use]
pub fn quick_reactions(count: u8) -> String {
   format!("quick-reactions-{count}")
}

#[must_use]
pub fn sound_volume(percent: u8) -> String {
   format!("sound-volume-{percent}")
}

#[must_use]
pub fn stream_height(pixels: u16) -> String {
   format!("stream-height-{pixels}")
}

#[must_use]
pub fn stream_rate(frames: u16) -> String {
   format!("stream-rate-{frames}")
}

#[must_use]
pub fn stream_codec(first: &str, second: Option<&str>) -> String {
   format!("stream-codec-{first}-{}", second.unwrap_or("none"))
}

#[must_use]
pub fn stream_kilobits(kilobits: u32) -> String {
   format!("stream-kilobits-{kilobits}")
}

#[must_use]
pub fn reply_ping_for(user: u64) -> String {
   format!("reply-ping-for-{user}")
}

#[must_use]
pub fn reply_ping_role(role: u64) -> String {
   format!("reply-ping-role-{role}")
}

names! {
   Api {
      Messages = "messages",
      Message = "message",
      Search = "search",
      Pins = "pins",
      Attachments = "attachments",
      Typing = "typing",
      Profile = "profile",
      Badges = "badges",
      Relationships = "relationships",
      Reaction = "reaction",
   }
}

names! {
   Slot {
      ComposerActions = "composer-actions",
      AccountActions = "account-actions",
      HeaderActions = "header-actions",
      ServerList = "server-list",
      GifPicker = "gif-picker",
      SettingsPage = "settings-page",
   }
}

names! {
   Decoration {
      MessageContent = "message-content",
      MessageContentMarkup = "message-content-markup",
      MessageContentAbove = "message-content-above",
      MessageHeader = "message-header",
      MessageText = "message-text",
      MemberName = "member-name",
      AuthorName = "author-name",
      AuthorRole = "author-role",
      ChannelStart = "channel-start",
      ChannelEnd = "channel-end",
      ServerTooltip = "server-tooltip",
      MentionName = "mention-name",
      ReactionFaces = "reaction-faces",
   }
}
