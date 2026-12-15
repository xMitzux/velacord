
use crate::velacord::plugin::json::Value;

pub fn role_color(role: &Value) -> u32 {
   let plain = role.get("color").and_then(|color| color.unsigned()).unwrap_or(0);
   let primary = role
      .get("colors")
      .and_then(|colors| colors.get("primary_color"))
      .and_then(|color| color.unsigned())
      .unwrap_or(0);
   u32::try_from(if plain != 0 { plain } else { primary }).unwrap_or(0) & 0x00FF_FFFF
}

