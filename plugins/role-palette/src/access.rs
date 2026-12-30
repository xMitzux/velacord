use velacord_sdk::Tree;

pub fn color_of_role(role: &Tree) -> u32 {
   let plain = role.id("color").unwrap_or(0);
   let primary = role.id("colors/primary_color").unwrap_or(0);
   u32::try_from(if plain != 0 { plain } else { primary }).unwrap_or(0) & 0x00FF_FFFF
}
