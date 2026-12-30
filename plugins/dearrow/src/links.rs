const ID_LENGTH: usize = 11;
const FOLDERS_WITH_ID: [&str; 4] = ["shorts", "live", "embed", "v"];

fn checked(id: &str) -> Option<String> {
   let fits = id.len() == ID_LENGTH
      && id
         .bytes()
         .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
   fits.then(|| id.to_owned())
}

pub fn id_of_video(link: &str) -> Option<String> {
   let address = link
      .strip_prefix("https://")
      .or_else(|| link.strip_prefix("http://"))?;
   let address = address.split('#').next()?;
   let (address, query) = address.split_once('?').unwrap_or((address, ""));
   let (host, path) = address.split_once('/')?;
   let host = host.to_ascii_lowercase();
   let site = ["www.", "m.", "music."]
      .iter()
      .find_map(|prefix| host.strip_prefix(prefix))
      .unwrap_or(&host);
   let mut folders = path.split('/');
   let first = folders.next()?;
   match site {
      "youtu.be" => checked(first),
      "youtube.com" | "youtube-nocookie.com" if first == "watch" => {
         query
            .split('&')
            .find_map(|pair| pair.strip_prefix("v="))
            .and_then(checked)
      },
      "youtube.com" | "youtube-nocookie.com" if FOLDERS_WITH_ID.contains(&first) => {
         checked(folders.next()?)
      },
      _ => None,
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn finds_the_video_in_every_kind_of_link() {
      for link in [
         "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
         "https://m.youtube.com/watch?list=abc&v=dQw4w9WgXcQ&t=3",
         "https://youtu.be/dQw4w9WgXcQ?si=x",
         "http://youtube.com/shorts/dQw4w9WgXcQ",
         "https://music.youtube.com/watch?v=dQw4w9WgXcQ#top",
         "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
      ] {
         assert_eq!(id_of_video(link).as_deref(), Some("dQw4w9WgXcQ"), "{link}");
      }
   }

   #[test]
   fn leaves_other_links_alone() {
      for link in [
         "https://www.youtube.com/@channel",
         "https://www.youtube.com/watch?v=short",
         "https://youtube.com.example.org/watch?v=dQw4w9WgXcQ",
         "https://example.org/dQw4w9WgXcQ",
         "ftp://youtu.be/dQw4w9WgXcQ",
      ] {
         assert_eq!(id_of_video(link), None, "{link}");
      }
   }
}
