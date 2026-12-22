use base64::Engine as _;

pub const KEYS: [[u8; 32]; 2] = [
   [
      0x13, 0x2A, 0x8F, 0x81, 0x65, 0xB5, 0x35, 0x6A, 0x1D, 0x75, 0x01, 0xB9, 0x8C, 0x84, 0xAD,
      0x22, 0xD1, 0x76, 0x1A, 0xAB, 0x9A, 0x00, 0x4E, 0xC7, 0x3D, 0xDE, 0xC3, 0xF9, 0x71, 0xDC,
      0x9D, 0xFB,
   ],
   [
      0x5C, 0xC3, 0xC6, 0x68, 0xC7, 0xDB, 0x34, 0xA6, 0xFE, 0x02, 0x36, 0x23, 0xD2, 0xC7, 0xBB,
      0xF8, 0x21, 0xB5, 0x5E, 0x05, 0x3B, 0x57, 0x9D, 0x00, 0x43, 0x72, 0x5E, 0xFF, 0x75, 0xBA,
      0xA3, 0x2E,
   ],
];

pub fn signed_by(keys: &[[u8; 32]], body: &[u8], signature: &[u8]) -> Result<(), String> {
   let text = std::str::from_utf8(signature)
      .map_err(|_| "version.sig is not text".to_owned())?
      .trim();
   let raw = base64::engine::general_purpose::STANDARD
      .decode(text)
      .map_err(|_| "version.sig is not base64".to_owned())?;
   let raw: [u8; 64] = raw
      .try_into()
      .map_err(|_| "version.sig has the wrong length".to_owned())?;
   let signature = ed25519_dalek::Signature::from_bytes(&raw);
   let trusted = keys.iter().any(|key| {
      ed25519_dalek::VerifyingKey::from_bytes(key)
         .is_ok_and(|key| key.verify_strict(body, &signature).is_ok())
   });
   if trusted {
      Ok(())
   } else {
      Err("version.json is not signed by Velacord".to_owned())
   }
}
