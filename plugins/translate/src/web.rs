use crate::velacord::plugin::{
   http::{
      FetchError,
      Request,
      fetch,
   },
   json::Value,
};

pub struct Answer {
   pub status: u16,
   pub json:   Option<Value>,
}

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

pub async fn ask(request: Request) -> Result<Answer, String> {
   match fetch(request).await {
      Ok(response) => {
         let text = String::from_utf8_lossy(&response.body);
         Ok(Answer {
            status: response.status,
            json:   Value::parse(&text),
         })
      },
      Err(FetchError::BadUrl) => Err("the address was refused".to_owned()),
      Err(FetchError::Timeout) => Err("no answer in time".to_owned()),
      Err(FetchError::TooLarge) => Err("the answer was too large".to_owned()),
      Err(FetchError::Network(_)) => Err("no connection".to_owned()),
   }
}
