#[doc(hidden)] pub use talc;
use velacord_sdk_macros::Named;
pub use velacord_sdk_macros::{
   Choice,
   FromJson,
   Settings,
   Tag,
   ToJson,
   plugin,
};
#[doc(hidden)] pub use wit_bindgen;

pub mod since;
pub mod status;
pub mod tone;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
#[named(upper)]
pub enum Event {
   Ready,
   ReadySupplemental,
   UserUpdate,
   UserSettingsProtoUpdate,
   MessageCreate,
   MessageUpdate,
   MessageDelete,
   MessageDeleteBulk,
   GuildCreate,
   GuildDelete,
   GuildMemberUpdate,
   GuildEmojisUpdate,
   GuildStickersUpdate,
   ChannelCreate,
   ChannelUpdate,
   ChannelDelete,
   RelationshipAdd,
   RelationshipUpdate,
   RelationshipRemove,
   TypingStart,
   VoiceStateUpdate,
   VoiceStateUpdateBatch,
   PassiveUpdateV2,
   CallCreate,
   CallDelete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[repr(u32)]
pub enum SendOp {
   Heartbeat           = 1,
   PresenceUpdate      = 3,
   VoiceStateUpdate    = 4,
   RequestGuildMembers = 8,
}

impl SendOp {
   const ALL: [Self; 4] = [
      Self::Heartbeat,
      Self::PresenceUpdate,
      Self::VoiceStateUpdate,
      Self::RequestGuildMembers,
   ];

   #[must_use]
   pub const fn op(self) -> u32 {
      self as u32
   }
}

impl TryFrom<u32> for SendOp {
   type Error = u32;

   fn try_from(number: u32) -> Result<Self, u32> {
      Self::ALL
         .into_iter()
         .find(|kind| kind.op() == number)
         .ok_or(number)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Tweak {
   HideFriendRequestCount,
   HideMessageRequestCount,
   KeepDmCalls,
   NoAfkMove,
   SaveAvatars,
   FavoriteMedia,
   CollapseChannels,
   ExpandProfileRoles,
   StayAfterForward,
   NoF1,
   OpenUnloadedUsers,
   SuperReactions,
   NoHaptics,
   SpotifyKeepPlayingInVoice,
   SpotifyKeepActivityWhenIdle,
   UnlockStreamQuality,
   WheelLineHeight,
   NativeTitlebar,
   NoAnimationMessageFade,
   CtrlEnterSend,
   GifPaste,
   ReplyPingOff,
   ReplyPingShift,
   ReplyPingExcept,
   QuickDeleteButton,
   VoiceUnblock,
   SharperStreams,
   SharperStreamsNvidia,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Api {
   Messages,
   Message,
   Search,
   Pins,
   Attachments,
   Typing,
   Profile,
   Badges,
   Relationships,
   Reaction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Slot {
   ComposerActions,
   AccountActions,
   HeaderActions,
   ServerList,
   GifPicker,
   SettingsPage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Named)]
#[non_exhaustive]
pub enum Decoration {
   MessageContent,
   MessageContentMarkup,
   MessageContentAbove,
   MessageHeader,
   MessageText,
   MemberName,
   AuthorName,
   AuthorRole,
   ChannelStart,
   ChannelEnd,
   ServerTooltip,
   MentionName,
   ReactionFaces,
}
