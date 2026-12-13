pub const SEARCH_ENTRY: &str = "search.entry";
pub const COMPOSER_EXPRESSIONS: &str = "composer.expressions";
pub const MESSAGE_ACTIONS: &str = "message.actions.root";
pub const MESSAGE_DELETE: &str = "message.actions.delete";
pub const MESSAGE_ROW: &str = "message-row";
pub const PROFILE_TAB_PAGES: &str = "profile-tab-pages";
pub const SUGGESTIONS: &str = "suggestions";
pub const AVATAR: &str = "Avatar";
pub const EMOJI_SHEET: &str = "xp-sheet";
pub const EXPRESSION_SEARCH: &str = "expression.search";
pub const GIF_TAB: &str = "xp-tabs-control:segment:1";
pub const MESSAGE_ROW_PREFIX: &str = "message.actions.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MessagePart {
   Content,
   Author,
   Avatar,
   Timestamp,
}

pub fn message_part(aid: &str) -> Option<(MessagePart, &str)> {
   let (part, id) = aid.strip_prefix("message.")?.split_once(':')?;
   let part = match part {
      "content" => MessagePart::Content,
      "author" => MessagePart::Author,
      "avatar" => MessagePart::Avatar,
      "timestamp" => MessagePart::Timestamp,
      _ => return None,
   };
   (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())).then_some((part, id))
}

pub fn message_id(aid: &str) -> Option<&str> {
   message_part(aid).map(|(_, id)| id)
}

pub const MEMBER_ROW_PREFIX: &str = "channel.details.member:";
pub const DM_ROW_PREFIX: &str = "dm.row:";

pub fn snowflake<'a>(aid: &'a str, prefix: &str) -> Option<&'a str> {
   let id = aid.strip_prefix(prefix)?;
   (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())).then_some(id)
}
