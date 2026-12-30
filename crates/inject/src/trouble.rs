use std::{
   fmt,
   io,
   mem,
};

pub type Result<T> = std::result::Result<T, Trouble>;

#[derive(Debug)]
pub struct Trouble {
   headline: String,
   details:  Vec<String>,
}

impl Trouble {
   pub fn under(mut self, headline: impl Into<String>) -> Self {
      let before = mem::replace(&mut self.headline, headline.into());
      self.details.insert(0, before);
      self
   }

   pub fn for_people(&self) -> String {
      if self.details.is_empty() {
         return self.headline.clone();
      }
      format!("{}\n\nDetails: {}", self.headline, self.details.join(": "))
   }

   pub fn cause(&self) -> &str {
      self.details.last().unwrap_or(&self.headline)
   }
}

impl fmt::Display for Trouble {
   fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
      out.write_str(&self.headline)?;
      self
         .details
         .iter()
         .try_for_each(|detail| write!(out, ": {detail}"))
   }
}

impl From<String> for Trouble {
   fn from(headline: String) -> Self {
      Self {
         headline,
         details: Vec::new(),
      }
   }
}

impl From<&str> for Trouble {
   fn from(headline: &str) -> Self {
      headline.to_owned().into()
   }
}

impl From<io::Error> for Trouble {
   fn from(err: io::Error) -> Self {
      err.to_string().into()
   }
}

pub trait Explain<T> {
   fn explain(self, headline: impl FnOnce() -> String) -> Result<T>;
}

impl<T, E: Into<Trouble>> Explain<T> for std::result::Result<T, E> {
   fn explain(self, headline: impl FnOnce() -> String) -> Result<T> {
      self.map_err(|err| err.into().under(headline()))
   }
}

pub fn note<T>(result: Result<T>) -> Option<T> {
   result.inspect_err(|trouble| eprintln!("{trouble}")).ok()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn people_read_the_newest_line_first_and_the_cause_below() {
      let cause = || Err::<(), _>(io::Error::other("HTTP 404"));
      let trouble = cause()
         .explain(|| "fetching version.json".to_owned())
         .explain(|| "Velacord's files couldn't be downloaded.".to_owned())
         .unwrap_err();
      assert_eq!(
         trouble.for_people(),
         "Velacord's files couldn't be downloaded.\n\nDetails: fetching version.json: HTTP 404"
      );
      assert_eq!(
         trouble.to_string(),
         "Velacord's files couldn't be downloaded.: fetching version.json: HTTP 404"
      );
      assert_eq!(Trouble::from("one line").for_people(), "one line");
      assert_eq!(trouble.cause(), "HTTP 404");
      assert_eq!(Trouble::from("one line").cause(), "one line");
   }
}
