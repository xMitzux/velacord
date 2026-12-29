use velacord_sdk::rights::{
   Named,
   named,
};

pub const ADMINISTRATOR: u32 = 3;
pub const VIEW_CHANNELS: u32 = 10;
pub const READ_HISTORY: u32 = 16;

pub const GROUPS: [(&str, &[Named]); 3] =
   [("General", &GENERAL), ("Text", &TEXT), ("Voice", &VOICE)];

const GENERAL: [Named; 19] = named([
   VIEW_CHANNELS,
   4,
   28,
   43,
   30,
   7,
   19,
   41,
   29,
   5,
   0,
   26,
   27,
   1,
   2,
   40,
   44,
   33,
   ADMINISTRATOR,
]);

const TEXT: [Named; 20] = named([
   11,
   38,
   35,
   36,
   14,
   15,
   6,
   18,
   37,
   17,
   13,
   51,
   52,
   34,
   READ_HISTORY,
   12,
   46,
   49,
   31,
   50,
]);

const VOICE: [Named; 13] = named([20, 21, 9, 39, 42, 45, 25, 8, 22, 23, 24, 48, 32]);

pub fn all() -> impl Iterator<Item = Named> {
   GROUPS
      .into_iter()
      .flat_map(|(_, names)| names.iter().copied())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_permission_has_one_name() {
      let mut bits = all().map(|(bit, _)| bit).collect::<Vec<_>>();
      let count = bits.len();
      bits.sort_unstable();
      bits.dedup();
      assert_eq!((count, bits.len()), (52, 52));
      assert!(bits.iter().all(|bit| *bit < 64));
   }
}
