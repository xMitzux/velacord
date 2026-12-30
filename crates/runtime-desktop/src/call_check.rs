#[cfg(windows)]
pub fn is_calling() -> bool {
   #[link(name = "iphlpapi")]
   unsafe extern "system" {
      fn GetExtendedUdpTable(
         table: *mut u8,
         size: *mut u32,
         order: i32,
         family: u32,
         class: i32,
         reserved: u32,
      ) -> u32;
   }
   const OWNER_PID: i32 = 1;
   let pid = std::process::id();
   for (family, row, pid_at) in [(2_u32, 12_usize, 8_usize), (23, 28, 24)] {
      let mut size = 0_u32;
      unsafe { GetExtendedUdpTable(std::ptr::null_mut(), &raw mut size, 0, family, OWNER_PID, 0) };
      if size == 0 {
         continue;
      }
      let mut table = vec![0_u8; size as usize + 1024];
      let mut size = u32::try_from(table.len()).unwrap_or(u32::MAX);
      if unsafe { GetExtendedUdpTable(table.as_mut_ptr(), &raw mut size, 0, family, OWNER_PID, 0) }
         != 0
      {
         continue;
      }
      let Some(count) = table
         .get(..4)
         .map(|bytes| u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
      else {
         continue;
      };
      for index in 0..count as usize {
         let at = 4 + index * row + pid_at;
         let Some(bytes) = table.get(at..at + 4) else {
            break;
         };
         if u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) == pid {
            return true;
         }
      }
   }
   false
}
