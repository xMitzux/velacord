use velacord_sdk::{
   FromJson,
   app,
   coding,
   web::{
      self,
      WebTrouble,
   },
};

pub const PER_PAGE: usize = 50;
pub const MOST_PAGES: usize = 4;

pub fn note_missing_page(service: &str, reason: &str) {
   app::note(&format!(
      "gif-provider-switcher: {service} sent only a part of the results: {reason}"
   ));
}

pub async fn read<T: FromJson>(address: &str, parameters: &[(&str, &str)]) -> Result<T, String> {
   let query = parameters
      .iter()
      .map(|(name, value)| format!("{name}={}", coding::percent(value)))
      .collect::<Vec<_>>()
      .join("&");
   let request = web::Request {
      method:  web::Method::Get,
      url:     format!("{address}?{query}"),
      headers: Vec::new(),
      body:    None,
   };
   let response = web::fetch(request).await.map_err(|err| {
      match err {
         WebTrouble::BadUrl => "this address isn't allowed",
         WebTrouble::TooSlow => "no answer in time",
         WebTrouble::TooBig => "the answer was too large",
         WebTrouble::Broken(_) => "no connection",
      }
      .to_owned()
   })?;
   if response.status != 200 {
      return Err(format!("status {}", response.status));
   }
   T::parse(&String::from_utf8_lossy(&response.body))
      .ok_or_else(|| "what came back can't be read".to_owned())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn escapes_everything_that_means_something_in_an_address() {
      assert_eq!(coding::percent("cat & dog?"), "cat%20%26%20dog%3F");
      assert_eq!(coding::percent("äh_1-2.3~"), "%C3%A4h_1-2.3~");
   }
}
