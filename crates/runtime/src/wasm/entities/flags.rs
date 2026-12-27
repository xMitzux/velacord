use std::ops::BitOr;

use crate::wasm::bindings::velacord::plugin::entities::{
   AttachmentFlags,
   MessageFlags,
};

pub(super) struct Bits<F: 'static>(&'static [(u8, F)]);

impl<F: Copy + Default + PartialEq + BitOr<Output = F>> Bits<F> {
   pub(super) fn read(&self, number: u64) -> F {
      let mut flags = F::default();
      for &(bit, flag) in self.0 {
         if number >> bit & 1 == 1 {
            flags = flags | flag;
         }
      }
      flags
   }

   pub(super) fn write(&self, number: u64, flags: F) -> u64 {
      self.0.iter().fold(number, |number, &(bit, flag)| {
         let set = flags | flag == flags;
         number & !(1 << bit) | u64::from(set) << bit
      })
   }
}

pub(super) const MESSAGE: Bits<MessageFlags> = Bits(&[
   (0, MessageFlags::CROSSPOSTED),
   (1, MessageFlags::IS_CROSSPOST),
   (2, MessageFlags::SUPPRESS_EMBEDS),
   (3, MessageFlags::SOURCE_MESSAGE_DELETED),
   (4, MessageFlags::URGENT),
   (5, MessageFlags::HAS_THREAD),
   (6, MessageFlags::EPHEMERAL),
   (7, MessageFlags::LOADING),
   (8, MessageFlags::FAILED_TO_MENTION_SOME_ROLES_IN_THREAD),
   (9, MessageFlags::GUILD_FEED_HIDDEN),
   (10, MessageFlags::SHOULD_SHOW_LINK_NOT_DISCORD_WARNING),
   (12, MessageFlags::SUPPRESS_NOTIFICATIONS),
   (13, MessageFlags::IS_VOICE_MESSAGE),
   (14, MessageFlags::HAS_SNAPSHOT),
   (15, MessageFlags::IS_COMPONENTS_V2),
   (16, MessageFlags::SENT_BY_SOCIAL_LAYER_INTEGRATION),
   (17, MessageFlags::HIDDEN_SUSPENDED_USER),
   (18, MessageFlags::IS_FIRST_BOOSTER),
   (19, MessageFlags::IS_GUILD_OFFICIAL),
]);

pub(super) const ATTACHMENT: Bits<AttachmentFlags> = Bits(&[
   (0, AttachmentFlags::IS_CLIP),
   (1, AttachmentFlags::IS_THUMBNAIL),
   (2, AttachmentFlags::IS_REMIX),
   (3, AttachmentFlags::IS_SPOILER),
   (4, AttachmentFlags::CONTAINS_EXPLICIT_MEDIA),
   (5, AttachmentFlags::IS_ANIMATED),
   (6, AttachmentFlags::CONTAINS_GORE_CONTENT),
   (7, AttachmentFlags::CONTAINS_SELF_HARM_CONTENT),
]);

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn flags_survive_the_way_there_and_back() {
      for number in [0, 1, 4 | 1 << 12, 0x000F_F7FF] {
         assert_eq!(MESSAGE.write(0, MESSAGE.read(number)), number);
      }
      assert_eq!(ATTACHMENT.write(0, ATTACHMENT.read(0xFF)), 0xFF);
   }

   #[test]
   fn bits_without_a_name_stay_as_they_are() {
      let unknown = 1 << 11 | 1 << 40;
      let silent = MessageFlags::SUPPRESS_NOTIFICATIONS;
      assert_eq!(MESSAGE.write(unknown | 1, silent), unknown | 1 << 12);
      assert!(MESSAGE.read(unknown) == MessageFlags::default());
   }
}
