use std::{
   ffi::c_void,
   path::{
      Path,
      PathBuf,
   },
   str::FromStr,
   sync::Arc,
};

use phoenix_hook::image::Image;
use serde::{
   Deserialize,
   Serialize,
};
use rquickjs::{
   Ctx,
   Object,
};

use crate::{
   account::FrontAccount,
   discord::{
      Authorization,
      DiscordError,
   },
   fetch::{
      FetchError,
      Request,
      Response,
   },
   permissions::Permissions,
   remote,
   store::{
      Rows,
      StoreError,
   },
   update::{
      LoaderUpdates,
      Slot,
      Update,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MountSlot {
   ComposerActions,
   AccountActions,
   HeaderActions,
   ServerList,
   GifPicker,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconSpec {
   Mana(String),
   Svg(String),
   Url(String),
}

#[derive(Clone, Debug)]
pub struct ButtonSpec {
   pub label:    String,
   pub icon:     Option<IconSpec>,
   pub style:    ButtonStyle,
   pub active:   bool,
   pub disabled: bool,
   pub menu:     Vec<MenuEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
   pub label: String,
   pub on:    bool,
   pub tag:   u32,
}

#[derive(Clone, Debug)]
pub struct ProgressSpec {
   pub value: f32,
   pub start: String,
   pub end:   String,
}

#[derive(Clone, Debug)]
pub struct PanelButtonSpec {
   pub id:     u64,
   pub label:  String,
   pub icon:   Option<IconSpec>,
   pub active: bool,
}

#[derive(Clone, Debug)]
pub struct PanelSpec {
   pub image:    Option<String>,
   pub title:    String,
   pub subtitle: String,
   pub progress: Option<ProgressSpec>,
   pub buttons:  Vec<PanelButtonSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioRefusal {
   NotOnThisPlatform,
   Unreadable,
   Busy,
   Failed,
}

#[derive(Clone, Debug)]
pub enum SoundSource {
   Bytes(Vec<u8>),
   File(std::path::PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationRefusal {
   NotOnThisPlatform,
   TooFast,
   Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenceRefusal {
   NotOnThisPlatform,
   NoRichPresence,
   BadApplication,
   Refused,
   Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceRefusal {
   NotOnThisPlatform,
   NotReady,
   Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingRefusal {
   NotOnThisPlatform,
   Busy,
   NothingYet,
   Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareRefusal {
   NotOnThisPlatform,
   NotReady,
   Gone,
   Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
   Av1,
   H265,
   H264,
   Vp9,
   Vp8,
}

impl VideoCodec {
   #[must_use]
   pub const fn name(self) -> &'static str {
      match self {
         Self::Av1 => "AV1",
         Self::H265 => "H265",
         Self::H264 => "H264",
         Self::Vp9 => "VP9",
         Self::Vp8 => "VP8",
      }
   }

   fn named(name: &str) -> Option<Self> {
      [Self::Av1, Self::H265, Self::H264, Self::Vp9, Self::Vp8]
         .into_iter()
         .find(|codec| codec.name() == name)
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamRefusal {
   Unavailable,
   NoWindow,
   Refused,
}

#[derive(Clone, Copy, Debug)]
pub enum UiRefusal {
   NotOnThisPlatform,
   NotFoundInThisBuild,
   Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
   NativeTitlebar,
   NoHaptics,
   SpotifyKeepPlayingInVoice,
   SpotifyKeepActivityWhenIdle,
   UnlockStreamQuality,
   WheelLineHeight,
   NoAnimationMessageFade,
   CtrlEnterSend,
   GifPaste,
   ReplyPingOff,
   ReplyPingShift,
   ReplyPingExcept,
   QuickDeleteButton,
   VoiceUnblock,
   QuickReactions(u8),
   SoundVolume(u8),
   SharperStreams,
   SharperStreamsNvidia,
   StreamHeight(u16),
   StreamRate(u16),
   StreamKilobits(u32),
   StreamCodec(VideoCodec, Option<VideoCodec>),
   ReplyPingFor(u64),
   ReplyPingRole(u64),
}

const QUICK_REACTIONS: &str = "quick-reactions-";
const SOUND_VOLUME: &str = "sound-volume-";
const STREAM_HEIGHT: &str = "stream-height-";
const STREAM_RATE: &str = "stream-rate-";
const STREAM_KILOBITS: &str = "stream-kilobits-";
const STREAM_CODEC: &str = "stream-codec-";
const NO_CODEC: &str = "none";
const REPLY_PING_FOR: &str = "reply-ping-for-";
const REPLY_PING_ROLE: &str = "reply-ping-role-";

impl FromStr for Tweak {
   type Err = ();

   fn from_str(name: &str) -> Result<Self, ()> {
      Ok(match name {
         "hide-friend-request-count" => Self::HideFriendRequestCount,
         "hide-message-request-count" => Self::HideMessageRequestCount,
         "keep-dm-calls" => Self::KeepDmCalls,
         "no-afk-move" => Self::NoAfkMove,
         "save-avatars" => Self::SaveAvatars,
         "favorite-media" => Self::FavoriteMedia,
         "collapse-channels" => Self::CollapseChannels,
         "expand-profile-roles" => Self::ExpandProfileRoles,
         "stay-after-forward" => Self::StayAfterForward,
         "no-f1" => Self::NoF1,
         "open-unloaded-users" => Self::OpenUnloadedUsers,
         "super-reactions" => Self::SuperReactions,
         "native-titlebar" => Self::NativeTitlebar,
         "no-haptics" => Self::NoHaptics,
         "spotify-keep-playing-in-voice" => Self::SpotifyKeepPlayingInVoice,
         "spotify-keep-activity-when-idle" => Self::SpotifyKeepActivityWhenIdle,
         "unlock-stream-quality" => Self::UnlockStreamQuality,
         "wheel-line-height" => Self::WheelLineHeight,
         "no-animation-message-fade" => Self::NoAnimationMessageFade,
         "ctrl-enter-send" => Self::CtrlEnterSend,
         "gif-paste" => Self::GifPaste,
         "reply-ping-off" => Self::ReplyPingOff,
         "reply-ping-shift" => Self::ReplyPingShift,
         "reply-ping-except" => Self::ReplyPingExcept,
         "quick-delete-button" => Self::QuickDeleteButton,
         "voice-unblock" => Self::VoiceUnblock,
         "sharper-streams" => Self::SharperStreams,
         "sharper-streams-nvidia" => Self::SharperStreamsNvidia,
         _ => {
            if let Some(percent) = name.strip_prefix(SOUND_VOLUME) {
               return percent.parse().map(Self::SoundVolume).map_err(drop);
            }
            if let Some(height) = name.strip_prefix(STREAM_HEIGHT) {
               return height.parse().map(Self::StreamHeight).map_err(drop);
            }
            if let Some(rate) = name.strip_prefix(STREAM_RATE) {
               return rate.parse().map(Self::StreamRate).map_err(drop);
            }
            if let Some(kilobits) = name.strip_prefix(STREAM_KILOBITS) {
               return kilobits.parse().map(Self::StreamKilobits).map_err(drop);
            }
            if let Some((first, second)) = name
               .strip_prefix(STREAM_CODEC)
               .and_then(|codecs| codecs.split_once('-'))
            {
               let first = VideoCodec::named(first).ok_or(())?;
               let second = if second == NO_CODEC {
                  None
               } else {
                  Some(VideoCodec::named(second).ok_or(())?)
               };
               return Ok(Self::StreamCodec(first, second));
            }
            if let Some(user) = name.strip_prefix(REPLY_PING_FOR) {
               return user.parse().map(Self::ReplyPingFor).map_err(drop);
            }
            if let Some(role) = name.strip_prefix(REPLY_PING_ROLE) {
               return role.parse().map(Self::ReplyPingRole).map_err(drop);
            }
            let count = name.strip_prefix(QUICK_REACTIONS).ok_or(())?;
            return count.parse().map(Self::QuickReactions).map_err(drop);
         },
      })
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoration {
   MessageContent,
   MessageHeader,
   MessageText,
   MemberName,
   AuthorName,
   AuthorRole,
   ChannelStart,
   ChannelEnd,
   ServerTooltip,
   ProfileSection,
   MessageContentMarkup,
   MentionName,
   ReactionFaces,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glyph {
   pub frames:   Vec<String>,
   pub frame_ms: u32,
   pub color:    Option<u32>,
   pub uri:      Option<String>,
   pub tip:      Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
   pub text:  String,
   pub color: Option<u32>,
   pub icons: Vec<Glyph>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
   pub priority: i32,
   pub pieces:   Vec<Piece>,
   pub tint:     Option<u32>,
}

impl Rendered {
   #[must_use]
   pub fn text(&self) -> String {
      self.pieces.iter().map(|piece| piece.text.as_str()).collect()
   }

   #[must_use]
   pub fn color(&self) -> Option<u32> {
      self.pieces.iter().find_map(|piece| piece.color)
   }

   pub fn icons(&self) -> impl Iterator<Item = &Glyph> {
      self.pieces.iter().flat_map(|piece| &piece.icons)
   }
}

#[derive(Clone, Debug)]
pub struct WasmDecorator {
   pub id:         u64,
   pub plugin:     String,
   pub decoration: Decoration,
   pub priority:   i32,
   pub title:      String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutSpec {
   pub key:   Arc<str>,
   pub ctrl:  bool,
   pub shift: bool,
   pub alt:   bool,
}

impl ShortcutSpec {
   #[must_use]
   pub fn is_function_key(key: &str) -> bool {
      let Some(number) = key.strip_prefix(['f', 'F']) else {
         return false;
      };
      !number.starts_with('0') && number.parse::<u8>().is_ok_and(|number| (1..=24).contains(&number))
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoverLook {
   Loading { title: String, detail: String },
   Text(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryUse {
   pub window_mb: u32,
   pub total_mb:  u32,
}

#[derive(Clone, Debug)]
pub struct WasmTab {
   pub id:       u64,
   pub plugin:   String,
   pub title:    String,
   pub icon:     Option<IconSpec>,
   pub priority: i32,
}

#[derive(Clone, Debug)]
pub struct PageSpec {
   pub title:  String,
   pub root:   PageNode,
   pub dialog: Option<DialogSpec>,
}

#[derive(Clone, Debug)]
pub struct DialogSpec {
   pub subtitle: Option<String>,
   pub size:     DialogSize,
   pub footer:   Option<PageNode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogSize {
   Small,
   Medium,
   Large,
   Side,
}

#[derive(Clone, Debug)]
pub struct PageNode {
   pub key:      u32,
   pub kind:     PageKind,
   pub children: Vec<Self>,
}

#[derive(Clone, Debug)]
pub struct SelectEntry {
   pub value: String,
   pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
   None,
   Xs,
   Sm,
   Md,
   Lg,
   Xl,
}

impl Space {
   #[must_use]
   pub const fn px(self) -> f32 {
      match self {
         Self::None => 0.0,
         Self::Xs => 4.0,
         Self::Sm => 8.0,
         Self::Md => 12.0,
         Self::Lg => 16.0,
         Self::Xl => 24.0,
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
   Start,
   Center,
   End,
   Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStyle {
   Body,
   Muted,
   Heading,
   Label,
   Code { highlight: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
   Primary,
   Secondary,
   Ghost,
   Pill,
   Icon,
   Danger,
}

#[derive(Clone, Debug)]
pub enum PageKind {
   Row {
      gap:   Space,
      align: Align,
      wrap:  bool,
   },
   Column {
      gap:   Space,
      align: Align,
   },
   Text {
      text:  String,
      style: TextStyle,
      color: Option<u32>,
   },
   Button {
      label:    String,
      icon:     Option<IconSpec>,
      style:    ButtonStyle,
      active:   bool,
      disabled: bool,
   },
   Input {
      text:        String,
      placeholder: String,
      search:      bool,
      multiline:   bool,
   },
   Scroll {
      max_height: Option<u32>,
      columns:    u8,
   },
   Image {
      url:       String,
      width:     u32,
      height:    u32,
      pressable: bool,
   },
   Icon(IconSpec),
   Toggle {
      label: String,
      on:    bool,
   },
   Divider,
   Select {
      entries:  Vec<SelectEntry>,
      selected: Option<String>,
   },
   Segmented {
      entries:  Vec<SelectEntry>,
      selected: Option<String>,
   },
   Progress {
      value: f32,
      label: String,
   },
   Slider {
      min:   f32,
      max:   f32,
      step:  f32,
      value: f32,
      marks: Vec<SliderMark>,
   },
   Radio {
      entries:  Vec<SelectEntry>,
      selected: Option<String>,
   },
   Checkbox {
      label:   String,
      checked: bool,
   },
   Badge {
      text:  String,
      color: Option<u32>,
   },
   Card {
      title:  Option<String>,
      accent: Option<u32>,
   },
   Stat {
      label:  String,
      value:  String,
      hint:   Option<String>,
      accent: Option<u32>,
   },
   Split {
      side:   u32,
      height: Option<u32>,
   },
   ListItem(ListItem),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
   pub label:     String,
   pub color:     Option<u32>,
   pub lead:      Option<Lead>,
   pub active:    bool,
   pub pressable: bool,
   pub menu:      Vec<ChoiceSpec>,
   pub profile:   Option<Person>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Person {
   pub user:    u64,
   pub guild:   Option<u64>,
   pub channel: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lead {
   Dot(u32),
   Picture(String),
   Glyph(IconSpec, Option<u32>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SliderMark {
   pub value: f32,
   pub label: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageControl {
   Segmented,
   Progress,
   Slider,
   Radio,
   Checkbox,
   Badge,
   Card,
   Stat,
   Split,
   ListItem,
}

#[derive(Clone, Debug)]
pub enum PageEvent {
   Pressed(u32),
   Toggled(u32, bool),
   Typed(u32, String),
   Dismissed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceSpec {
   pub label:  String,
   pub icon:   Option<IconSpec>,
   pub danger: bool,
}

impl ChoiceSpec {
   #[must_use]
   pub fn new(label: &str, danger: bool) -> Self {
      Self {
         label: label.to_owned(),
         icon: None,
         danger,
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuTarget {
   Message,
   User,
   Channel,
   Guild,
   Role,
   StreamQuality,
   WatchedStream,
   Camera,
   Folder,
}

#[derive(Clone, Debug)]
pub struct WasmAction {
   pub id:          u64,
   pub plugin:      String,
   pub row:         ChoiceSpec,
   pub priority:    i32,
   pub conditional: bool,
   pub children:    Vec<ChoiceSpec>,
   pub target:      MenuTarget,
}

#[derive(Clone, Debug)]
pub struct WasmGifAction {
   pub id:     u64,
   pub plugin: String,
   pub row:    ChoiceSpec,
}

#[derive(Clone, Debug)]
pub struct PickedGif {
   pub url:    String,
   pub src:    Option<String>,
   pub width:  u32,
   pub height: u32,
}

#[derive(Clone, Debug)]
pub struct WasmEmojiAction {
   pub id:     u64,
   pub plugin: String,
   pub row:    ChoiceSpec,
}

#[derive(Clone, Debug)]
pub struct PickedEmoji {
   pub id:       u64,
   pub name:     String,
   pub animated: bool,
}

#[derive(Clone, Debug)]
pub struct WasmStickerAction {
   pub id:     u64,
   pub plugin: String,
   pub row:    ChoiceSpec,
}

#[derive(Clone, Debug)]
pub struct PickedSticker {
   pub id:          u64,
   pub name:        String,
   pub format_type: u64,
}

#[derive(Clone, Debug)]
pub struct Completion {
   pub name:   String,
   pub insert: String,
}

#[derive(Clone, Debug)]
pub struct WasmCompletions {
   pub id:     u64,
   pub plugin: String,
   pub rows:   Vec<Completion>,
}

#[derive(Clone, Debug)]
pub enum LookError {
   NotOnThisPlatform,
   Failed(String),
}

#[derive(Clone, Debug)]
pub struct ThemeInfo {
   pub file:        String,
   pub name:        String,
   pub description: Option<String>,
   pub author:      Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
   pub file:     PathBuf,
   pub strength: f32,
   pub blur:     f32,
   pub zoom:     f32,
   pub across:   f32,
   pub down:     f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Surfaces {
   pub gap:      f32,
   pub round:    f32,
   pub frame:    u32,
   pub servers:  u32,
   pub channels: u32,
   pub chat:     u32,
   pub members:  u32,
   pub panel:    u32,
   pub menus:    u32,
   pub windows:  u32,
   pub profile:  u32,
   pub call:     u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
   pub servers_right:  bool,
   pub channels_right: bool,
   pub members_left:   bool,
   pub panel_on_top:   bool,
   pub channels_width: f32,
   pub surfaces:       Option<Surfaces>,
   pub picture:        Option<Picture>,
}

impl Default for Arrangement {
   fn default() -> Self {
      Self {
         servers_right:  false,
         channels_right: false,
         members_left:   false,
         panel_on_top:   false,
         channels_width: 1.0,
         surfaces:       None,
         picture:        None,
      }
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
   #[default]
   Left,
   Right,
   Top,
   Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServerBar {
   pub place:    Edge,
   pub icons:    f32,
   pub spacing:  f32,
   pub round:    bool,
   pub centered: bool,
   pub search:   bool,
}

impl Default for ServerBar {
   fn default() -> Self {
      Self {
         place:    Edge::Left,
         icons:    1.0,
         spacing:  10.0,
         round:    false,
         centered: false,
         search:   false,
      }
   }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderIcon {
   Never,
   #[default]
   Always,
   SeveralOpen,
}

#[expect(clippy::struct_excessive_bools, reason = "every rule is its own switch")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderRules {
   pub second_bar:            bool,
   pub animate:               bool,
   pub keep_icons:            bool,
   pub icon:                  FolderIcon,
   pub close_on_other_server: bool,
   pub close_on_home:         bool,
   pub close_after_pick:      bool,
   pub one_at_a_time:         bool,
   pub open_with_server:      bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScreenPart {
   Servers,
   Channels,
   Chat,
   Members,
   Panel,
   TitleBar,
   MessageBox,
}

impl ScreenPart {
   pub const ALL: [Self; 7] = [
      Self::Servers,
      Self::Channels,
      Self::Chat,
      Self::Members,
      Self::Panel,
      Self::TitleBar,
      Self::MessageBox,
   ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
   #[default]
   Fill,
   Start,
   Center,
   End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dock {
   pub edge:   Edge,
   pub hold:   Hold,
   pub size:   f32,
   pub length: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
   pub across: f32,
   pub down:   f32,
   pub wide:   f32,
   pub tall:   f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ScreenPlace {
   #[default]
   Usual,
   Docked(Dock),
   Free(Spot),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScreenPiece {
   pub part:    ScreenPart,
   pub place:   ScreenPlace,
   pub hidden:  bool,
   pub round:   Option<f32>,
   pub picture: Option<Picture>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedDesign {
   pub design:   String,
   pub pictures: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub enum Look {
   Layout(Vec<ScreenPiece>),
   Arrangement(Arrangement),
   ServerBar(ServerBar),
   Folders(FolderRules),
   CameraPicture(PathBuf),
   ThemeFile(String),
   ThemeCss(String),
   Fonts { main: String, mono: String },
   EmojiStyle(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
   Emoji,
   Sticker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
   Reply,
   Edit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ZoomLens {
   pub zoom:   f32,
   pub size:   f32,
   pub speed:  f32,
   pub square: bool,
   pub invert: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TapModifiers {
   pub ctrl:  bool,
   pub shift: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Face {
   Discord,
   System,
   Imported,
}

#[derive(Clone, Copy, Debug)]
pub enum Holding {
   Tweak(u64),
   Hidden(u64),
}

#[derive(Clone, Debug, Default)]
pub struct Here {
   pub channel: Option<String>,
   pub guild:   Option<String>,
   pub me:      Option<String>,
}

pub enum Notice<'a> {
   UpdateAvailable(&'a Update),
   PluginsUpdated(&'a [String]),
}

#[derive(Clone, Copy, Debug)]
pub struct BannerPicture<'a> {
   pub url:   &'a str,
   pub round: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandRefusal {
   NotOnThisPlatform,
   Taken,
}

#[derive(Clone, Debug)]
pub struct WasmCommand {
   pub id:          u64,
   pub name:        String,
   pub description: String,
   pub icon:        Option<IconSpec>,
   pub plugin:      String,
   pub parameters:  Option<Vec<crate::arguments::Parameter>>,
   pub subcommands: Vec<crate::arguments::Subcommand>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandOutcome {
   Nothing,
   Send(String),
}

pub trait Platform: Sync {
   fn send(&self, request: &Request) -> Result<Response, FetchError>;

   fn query(&self, database: &Path, sql: &str, args: &[String]) -> Result<Rows, StoreError>;

   fn discord(
      &self,
      method: &str,
      path: &str,
      headers: Vec<(String, String)>,
      body: Vec<u8>,
   ) -> Result<Response, DiscordError>;

   fn authorize(&self, request: &Authorization) -> Result<String, DiscordError>;

   fn command(&self, _name: &str, _request: &str) -> Result<String, DiscordError> {
      Err(DiscordError::NoCommands)
   }

   fn front_account(&self) -> FrontAccount {
      FrontAccount::Untracked
   }

   fn session_account(&self) -> Option<u64> {
      None
   }

   fn host(&self) -> (&'static str, &'static str) {
      (std::env::consts::OS, std::env::consts::ARCH)
   }

   fn init(&self, ctx: &Ctx<'_>) -> rquickjs::Result<()>;

   fn api<'js>(
      &self,
      ctx: &Ctx<'js>,
      plugin: &str,
      permissions: &Permissions,
      api: &Object<'js>,
      messages: &Object<'js>,
   ) -> rquickjs::Result<()>;

   fn console<'js>(&self, _ctx: &Ctx<'js>, _phoenix: &Object<'js>) -> rquickjs::Result<()> {
      Ok(())
   }

   fn unload(&self, ctx: &Ctx<'_>, plugin: &str);

   fn staff(&self, image: &'static Image<'static>);

   fn gateway(&self, store: *mut c_void);

   fn store_owner(&self, _store: *mut c_void, _accounts: &[u64]) -> Option<u64> {
      None
   }

   fn resend_voice_state(&self) -> bool {
      false
   }

   fn resend_presence(&self) -> bool {
      false
   }

   fn rewritten(&self, _original: String, _shown: String) {}

   fn before_plugins(&self, _home: &Path) {}

   fn started(&self, first_run: bool, plugins: &[String]);

   fn plugins_changed(&self) {}

   fn refresh(&self);

   fn logged(&self, _target: &str) {}

   fn toast(&self, message: &str);

   fn notify(&self, notice: Notice<'_>);

   fn banner(
      &self,
      _plugin: &str,
      _title: &str,
      _body: Option<&str>,
      _sticky: bool,
      _picture: Option<BannerPicture<'_>>,
   ) {
   }

   fn discord_build(&self) -> Option<String> {
      None
   }

   fn loader_updates(&self) -> LoaderUpdates {
      LoaderUpdates::ByHand
   }

   fn loader_update_hint(&self) -> &'static str {
      "restart Velacord to update"
   }

   fn update_loader(&self, _slot: Slot, _version: &str, _update: &Update) {}

   fn route(&self, _request: &remote::Request) -> Option<remote::Reply> {
      None
   }

   fn routes(&self) -> &'static str {
      ""
   }

   fn about(&self) -> Vec<(&'static str, String)> {
      Vec::new()
   }

   fn mount_button(
      &self,
      _plugin: &str,
      _slot: MountSlot,
      _id: u64,
      _button: &ButtonSpec,
   ) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn update_button(&self, _id: u64, _button: &ButtonSpec) {}

   fn unmount(&self, _id: u64) {}

   fn set_folder_icon(&self, _id: u64, _folder: u64, _url: &str) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn add_shortcut(&self, _id: u64, _shortcut: ShortcutSpec) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn remove_shortcut(&self, _id: u64) {}

   fn user_panels(&self) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn show_user_panel(&self, _id: u64, _panel: Option<&PanelSpec>) {}

   fn remove_user_panel(&self, _id: u64) {}

   fn open_page(&self, _id: u64, _page: &PageSpec) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn update_page(&self, _id: u64, _page: &PageSpec) {}

   fn close_page(&self, _id: u64) {}

   fn here(&self) -> Here {
      Here::default()
   }

   fn insert_composer(&self, _text: &str) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn command_added(&self, _command: &WasmCommand) -> Result<(), CommandRefusal> {
      Err(CommandRefusal::NotOnThisPlatform)
   }

   fn command_removed(&self, _id: u64) {}

   fn copy(&self, _text: &str) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn open_url(&self, _url: &str) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn take(&self, _plugin: &str, _tweak: Tweak) -> Result<Holding, UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn hide(&self, _plugin: &str, _id: &str) -> Result<Holding, UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn let_go(&self, _holding: Holding) {}

   fn set_blurred(&self, _message: u64, _blurred: bool) {}

   fn set_picker(&self, _active: bool) -> bool {
      false
   }

   fn show_picked_areas(&self, _shown: bool) {}

   fn set_image_zoom(&self, _lens: Option<ZoomLens>) -> bool {
      false
   }

   fn image_zoom_lens(&self) -> Option<ZoomLens> {
      None
   }

   fn set_volume_boost(&self, _factor: f32) -> bool {
      false
   }


   fn clear_picked_areas(&self) {}

   fn double_taps(&self, _on: bool) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn voice_joins(&self, _on: bool) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn list_abilities(&self, _list: crate::lists::SideList) -> crate::lists::Abilities {
      crate::lists::Abilities::default()
   }

   fn list_changed(&self, _list: crate::lists::SideList) {}

   fn dm_layouts(&self) -> bool {
      false
   }

   fn set_dm_layout(&self, _layout: crate::lists::DmLayout) -> Result<(), crate::lists::RuleError> {
      Ok(())
   }

   fn watch_dm_menus(&self, _on: bool) {}

   fn dm_menu_channel(&self) -> Option<u64> {
      None
   }

   fn composer_keys(&self, _on: bool) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn composer_pastes(&self, _on: bool) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn pickers(&self, _picker: Picker, _on: bool) {}

   fn themes(&self) -> Result<Vec<ThemeInfo>, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn set_look(&self, _id: u64, _look: &Look) -> Result<(), LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn drop_look(&self, _id: u64) {}

   fn open_themes_folder(&self) -> Result<(), LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn font_families(&self) -> Result<Vec<String>, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn edit_layout(&self, _pieces: &[ScreenPiece]) -> Result<Option<Vec<ScreenPiece>>, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn export_design(
      &self,
      _from: &Path,
      _name: &str,
      _design: &str,
      _pictures: &[String],
   ) -> Result<bool, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn import_design(&self, _into: &Path) -> Result<Option<ImportedDesign>, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn pick_picture(&self, _into: &Path) -> Result<Option<String>, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn import_font(&self, _plugin: &str) -> Result<bool, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn get_emoji_style(&self, _into: &Path) -> Result<u32, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn add_font(&self, _into: &Path, _link: &str) -> Result<String, LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn set_face(&self, _plugin: &str, _face: Face) -> Result<(), LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn restart(&self) -> Result<(), LookError> {
      Err(LookError::NotOnThisPlatform)
   }

   fn hide_from_capture(&self, _on: bool) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn window_focused(&self) -> Option<bool> {
      None
   }

   fn memory_use(&self) -> Option<MemoryUse> {
      None
   }

   fn trim_memory(&self) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn restart_in_background(&self) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn add_global_shortcut(&self, _id: u64, _shortcut: ShortcutSpec) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn remove_global_shortcut(&self, _id: u64) {}

   fn show_cover(&self, _id: u64, _look: CoverLook) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn close_cover(&self, _id: u64) {}

   fn stream_text(&self, _id: u64, _text: String) -> Result<(), StreamRefusal> {
      Err(StreamRefusal::Unavailable)
   }

   fn set_stream_key(&self, _id: u64, _key: String) {}

   fn end_text_stream(&self, _id: u64) {}

   fn bring_to_front(&self) {}

   fn window_minimized(&self) -> Option<bool> {
      None
   }

   fn idle_ms(&self) -> Option<u32> {
      None
   }

   fn running_programs(&self, _names: &[String]) -> Vec<String> {
      Vec::new()
   }

   fn native_query(&self, _what: &str) -> Option<String> {
      None
   }

   fn drawn_message(&self, _id: u64) -> Option<Arc<str>> {
      None
   }

   fn request_frames(&self) {}

   fn animate_frames(&self, _on: bool) -> bool {
      false
   }

   fn present_again(&self, _pace_with_display: bool) {}

   fn backdrop_changed(&self) {}

   fn choose(
      &self,
      _title: Option<&str>,
      _message: Option<&str>,
      _options: &[ChoiceSpec],
   ) -> Result<Option<u32>, UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn page_control(&self, _control: PageControl) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn profile_cards(&self) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn action_added(&self, _action: &WasmAction) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn action_removed(&self, _action: &WasmAction) {}

   fn gif_action_added(&self, _action: &WasmGifAction) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn gif_action_removed(&self, _action: &WasmGifAction) {}

   fn emoji_action_added(&self, _action: &WasmEmojiAction) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn emoji_action_removed(&self, _action: &WasmEmojiAction) {}

   fn sticker_action_added(&self, _action: &WasmStickerAction) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn sticker_action_removed(&self, _action: &WasmStickerAction) {}

   fn completions_added(&self, _completions: WasmCompletions) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn completions_removed(&self, _id: u64) {}

   fn decorator_added(&self, _decorator: &WasmDecorator) {}

   fn decorator_removed(&self, _decorator: &WasmDecorator) {}

   fn tab_added(&self, _tab: &WasmTab) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn tab_removed(&self, _tab: &WasmTab) {}

   fn show_tab(
      &self,
      _tab: &WasmTab,
      _user: u64,
      _id: u64,
      _page: &PageSpec,
   ) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn redecorate(&self, _decorator: &WasmDecorator, _id: Option<u64>) {}

   fn play_sound(&self, _plugin: &str, _sound: SoundSource, _volume: u8) -> Result<(), AudioRefusal> {
      Err(AudioRefusal::NotOnThisPlatform)
   }

   fn speak(&self, _plugin: &str, _text: &str, _volume: u8, _rate: i8) -> Result<(), AudioRefusal> {
      Err(AudioRefusal::NotOnThisPlatform)
   }

   fn stop_audio(&self, _plugin: &str) {}

   fn open_in_client(&self, _link: &str) -> Result<(), NavigationRefusal> {
      Err(NavigationRefusal::NotOnThisPlatform)
   }

   fn start_recording(
      &self,
      _plugin: &str,
      _seconds: u32,
      _microphone: bool,
   ) -> Result<(), RecordingRefusal> {
      Err(RecordingRefusal::NotOnThisPlatform)
   }

   fn record_microphone(&self, _plugin: &str, _on: bool) {}

   fn save_recording(&self, _plugin: &str) -> Result<String, RecordingRefusal> {
      Err(RecordingRefusal::NotOnThisPlatform)
   }

   fn stop_recording(&self, _plugin: &str) {}

   fn recordings_folder(&self) -> String {
      String::new()
   }

   fn pick_recordings_folder(&self) -> Result<String, RecordingRefusal> {
      Err(RecordingRefusal::NotOnThisPlatform)
   }

   fn screens(&self) -> Vec<(String, String)> {
      Vec::new()
   }

   fn front_window(&self) -> Option<String> {
      None
   }

   fn share_screen(&self, _source: &str) -> Result<(), ShareRefusal> {
      Err(ShareRefusal::NotOnThisPlatform)
   }

   fn stop_sharing(&self, _key: &str) -> Result<(), ShareRefusal> {
      Err(ShareRefusal::NotOnThisPlatform)
   }

   fn join_voice(&self, _channel: u64) -> Result<(), VoiceRefusal> {
      Err(VoiceRefusal::NotOnThisPlatform)
   }

   fn show_activity(
      &self,
      _plugin: &str,
      _application: u64,
      _activity: &serde_json::Value,
   ) -> Result<(), PresenceRefusal> {
      Err(PresenceRefusal::NotOnThisPlatform)
   }

   fn clear_activity(&self, _plugin: &str) {}

   fn keep_activity_first(&self, _plugin: &str, _on: bool) {}

   fn plugin_stopped(&self, _plugin: &str) {}
}
