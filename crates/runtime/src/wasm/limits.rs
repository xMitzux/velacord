use wasmtime::ResourceLimiter;

use super::Guest;

pub const MEMORY_CAP: usize = 256 << 20;
pub(crate) const TABLE_CAP: usize = 1 << 20;
const FIRST_REPORT: usize = 2 << 20;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Growth {
   Allowed { report: Option<usize> },
   Refused { wanted: usize, first: bool },
}

pub(crate) struct Limits {
   cap:      usize,
   in_use:   usize,
   peak:     usize,
   reported: usize,
   refused:  bool,
}

impl Limits {
   pub(crate) const fn new(cap: usize) -> Self {
      Self {
         cap,
         in_use: 0,
         peak: 0,
         reported: FIRST_REPORT / 2,
         refused: false,
      }
   }

   pub(crate) const fn peak(&self) -> usize {
      self.peak
   }

   pub(crate) fn grow(&mut self, current: usize, desired: usize) -> Growth {
      let wanted = self.in_use.saturating_add(desired.saturating_sub(current));
      if wanted > self.cap {
         let first = !self.refused;
         self.refused = true;
         return Growth::Refused { wanted, first };
      }
      self.in_use = wanted;
      self.peak = self.peak.max(wanted);
      let mut report = None;
      while self.peak >= self.reported.saturating_mul(2) {
         self.reported = self.reported.saturating_mul(2);
         report = Some(self.peak);
      }
      Growth::Allowed { report }
   }
}

const fn megabytes(bytes: usize) -> usize {
   bytes.div_ceil(1 << 20)
}

impl ResourceLimiter for Guest {
   fn memory_growing(
      &mut self,
      current: usize,
      desired: usize,
      _maximum: Option<usize>,
   ) -> wasmtime::Result<bool> {
      let name = &self.plugin.name;
      match self.limits.grow(current, desired) {
         Growth::Allowed { report } => {
            self
               .plugin
               .memory_peak
               .fetch_max(self.limits.peak(), std::sync::atomic::Ordering::Relaxed);
            if let Some(peak) = report {
               log::info!("[{name}] memory peak {} MB", megabytes(peak));
            }
            Ok(true)
         },
         Growth::Refused { wanted, first } => {
            if first {
               log::warn!(
                  "[{name}] wanted {} MB of memory, the limit is {} MB",
                  megabytes(wanted),
                  megabytes(MEMORY_CAP)
               );
            }
            Ok(false)
         },
      }
   }

   fn table_growing(
      &mut self,
      _current: usize,
      desired: usize,
      _maximum: Option<usize>,
   ) -> wasmtime::Result<bool> {
      Ok(desired <= TABLE_CAP)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn growth_below_the_cap_is_allowed_and_counted() {
      let mut limits = Limits::new(64 << 20);
      assert!(matches!(limits.grow(0, 1 << 20), Growth::Allowed { .. }));
      assert!(matches!(
         limits.grow(1 << 20, 3 << 20),
         Growth::Allowed { .. }
      ));
      assert_eq!(limits.peak(), 3 << 20);
   }

   #[test]
   fn growth_past_the_cap_is_refused_and_leaves_usage_alone() {
      let mut limits = Limits::new(8 << 20);
      assert!(matches!(limits.grow(0, 6 << 20), Growth::Allowed { .. }));
      assert_eq!(limits.grow(6 << 20, 9 << 20), Growth::Refused {
         wanted: 9 << 20,
         first:  true,
      });
      assert_eq!(limits.grow(6 << 20, 10 << 20), Growth::Refused {
         wanted: 10 << 20,
         first:  false,
      });
      assert_eq!(limits.peak(), 6 << 20);
      assert!(matches!(
         limits.grow(6 << 20, 8 << 20),
         Growth::Allowed { .. }
      ));
   }

   #[test]
   fn every_memory_of_a_plugin_counts_against_one_cap() {
      let mut limits = Limits::new(8 << 20);
      assert!(matches!(limits.grow(0, 5 << 20), Growth::Allowed { .. }));
      assert!(matches!(limits.grow(0, 4 << 20), Growth::Refused { .. }));
      assert!(matches!(limits.grow(0, 3 << 20), Growth::Allowed { .. }));
      assert_eq!(limits.peak(), 8 << 20);
   }

   #[test]
   fn peaks_are_reported_once_per_doubling() {
      let mut limits = Limits::new(MEMORY_CAP);
      assert_eq!(limits.grow(0, 1 << 20), Growth::Allowed { report: None });
      assert_eq!(limits.grow(1 << 20, 2 << 20), Growth::Allowed {
         report: Some(2 << 20),
      });
      assert_eq!(limits.grow(2 << 20, 3 << 20), Growth::Allowed {
         report: None,
      });
      assert_eq!(limits.grow(3 << 20, 17 << 20), Growth::Allowed {
         report: Some(17 << 20),
      });
      assert_eq!(limits.grow(17 << 20, 20 << 20), Growth::Allowed {
         report: None,
      });
   }
}
