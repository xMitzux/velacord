use crate::{
   FromJson,
   velacord::plugin::{
      http::{
         FetchError,
         Method,
         Request,
         fetch,
      },
      log::{
         Level,
         write,
      },
   },
};

pub const PAGE_SIZE: usize = 50;
pub const MOST_PAGES: usize = 4;

pub fn escaped(text: &str) -> String {
   let mut out = String::with_capacity(text.len() * 2);
   for byte in text.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

pub fn note_missing_page(service: &str, reason: &str) {
   write(
      Level::Info,
      &format!("gif-provider-switcher: {service} sent only a part of the results: {reason}"),
   );
}

pub async fn read<T: FromJson>(address: &str, parameters: &[(&str, &str)]) -> Result<T, String> {
   let query = parameters
      .iter()
      .map(|(name, value)| format!("{name}={}", escaped(value)))
      .collect::<Vec<_>>()
      .join("&");
   let request = Request {
      method:  Method::Get,
      url:     format!("{address}?{query}"),
      headers: Vec::new(),
      body:    None,
   };
   let response = fetch(request).await.map_err(|err| {
      match err {
         FetchError::BadUrl => "the address was refused",
         FetchError::Timeout => "no answer in time",
         FetchError::TooLarge => "the answer was too large",
         FetchError::Network(_) => "no connection",
      }
      .to_owned()
   })?;
   if response.status != 200 {
      return Err(format!("status {}", response.status));
   }
   T::parse(&String::from_utf8_lossy(&response.body)).ok_or_else(|| "the answer could not be read".to_owned())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn escapes_everything_that_means_something_in_an_address() {
      assert_eq!(escaped("cat & dog?"), "cat%20%26%20dog%3F");
      assert_eq!(escaped("äh_1-2.3~"), "%C3%A4h_1-2.3~");
   }
}
