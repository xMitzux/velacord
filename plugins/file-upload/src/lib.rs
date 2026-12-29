use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      PickedFile,
      Takes,
   },
   screen,
   web::{
      self,
      WebTrouble,
   },
};

const NEST_UPLOAD: &str = "https://nest.rip/api/files/upload";
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const NAME_LETTERS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Service {
   #[offer(value = "zipline", label = "Zipline")]
   Zipline,
   #[offer(value = "nest", label = "Nest")]
   Nest,
   #[offer(value = "webdav", label = "WebDAV")]
   WebDav,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "service",
      title = "Upload service",
      about = "Where /upload puts your files",
      usual = Service::Zipline
   )]
   service:         Service,
   #[option(
      key = "ziplineUrl",
      title = "Zipline address",
      about = "The address of your Zipline, like https://files.example.com",
      usual = ""
   )]
   zipline_url:     String,
   #[option(
      key = "ziplineToken",
      title = "Zipline token",
      about = "Found in your Zipline under Manage token",
      usual = "",
      secret
   )]
   zipline_token:   String,
   #[option(
      key = "nestToken",
      title = "Nest token",
      about = "Your Nest API token",
      usual = "",
      secret
   )]
   nest_token:      String,
   #[option(
      key = "webdavFolder",
      title = "WebDAV folder",
      about = "The folder address files are saved to, like https://cloud.example.com/remote.php/dav/files/me/uploads",
      usual = ""
   )]
   webdav_folder:   String,
   #[option(
      key = "webdavUser",
      title = "WebDAV user name",
      about = "Leave empty if no login is needed",
      usual = ""
   )]
   webdav_user:     String,
   #[option(
      key = "webdavPassword",
      title = "WebDAV password",
      about = "An app password works best",
      usual = "",
      secret
   )]
   webdav_password: String,
   #[option(
      key = "webdavPublic",
      title = "WebDAV public address",
      about = "Where others can open the files, like https://files.example.com. Empty uses the folder address",
      usual = ""
   )]
   webdav_public:   String,
   #[option(
      key = "randomName",
      title = "Give files a random name",
      about = "Hides the original file name, keeps the extension",
      usual = false
   )]
   random_name:     bool,
   #[option(
      key = "sendNow",
      title = "Send the link right away",
      about = "When off, the link goes into the message box so you can add text first",
      usual = false
   )]
   send_now:        bool,
}

#[derive(Clone)]
struct Setup {
   service:         Service,
   zipline_url:     String,
   zipline_token:   String,
   nest_token:      String,
   webdav_folder:   String,
   webdav_user:     String,
   webdav_password: String,
   webdav_public:   String,
   random_name:     bool,
   send_now:        bool,
}

impl From<Options> for Setup {
   fn from(options: Options) -> Self {
      Self {
         service:         options.service,
         zipline_url:     options.zipline_url.trim().trim_end_matches('/').to_owned(),
         zipline_token:   options.zipline_token.trim().to_owned(),
         nest_token:      options.nest_token.trim().to_owned(),
         webdav_folder:   options
            .webdav_folder
            .trim()
            .trim_end_matches('/')
            .to_owned(),
         webdav_user:     options.webdav_user.trim().to_owned(),
         webdav_password: options.webdav_password,
         webdav_public:   options
            .webdav_public
            .trim()
            .trim_end_matches('/')
            .to_owned(),
         random_name:     options.random_name,
         send_now:        options.send_now,
      }
   }
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static SETUP: RefCell<Option<Setup>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn setup() -> Setup {
   SETUP.with_borrow_mut(|cached| cached.get_or_insert_with(|| Options::load().into()).clone())
}

fn encode_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk.iter().enumerate().fold(0u32, |acc, (at, byte)| {
         acc | (u32::from(*byte) << (16 - 8 * at))
      });
      for at in 0..4 {
         if at <= chunk.len() {
            out.push(char::from(
               BASE64[((joined >> (18 - 6 * at)) & 0x3F) as usize],
            ));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn extension(name: &str) -> &str {
   name
      .rfind('.')
      .map(|dot| &name[dot..])
      .filter(|tail| {
         tail.len() > 1
            && tail.len() <= 12
            && tail[1..].bytes().all(|byte| byte.is_ascii_alphanumeric())
      })
      .unwrap_or("")
}

fn random_name(original: &str) -> String {
   let mut seed = app::clock() ^ 0x9E37_79B9_7F4A_7C15;
   let mut out = String::with_capacity(12);
   for _ in 0..10 {
      seed ^= seed << 13;
      seed ^= seed >> 7;
      seed ^= seed << 17;
      let index = usize::try_from(seed % 36).unwrap_or(0);
      out.push(char::from(NAME_LETTERS[index]));
   }
   out.push_str(extension(original));
   out
}

fn safe_name(name: &str) -> String {
   let cleaned = name
      .chars()
      .map(|letter| {
         if letter.is_alphanumeric() || matches!(letter, '.' | '-' | '_') {
            letter
         } else {
            '_'
         }
      })
      .collect::<String>();
   if cleaned.trim_matches('.').is_empty() {
      "file".to_owned()
   } else {
      cleaned
   }
}

fn encoded_path(name: &str) -> String {
   let mut out = String::with_capacity(name.len());
   for byte in name.bytes() {
      if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'~') {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

fn multipart(file: &PickedFile, name: &str) -> (String, Vec<u8>) {
   let boundary = format!(
      "----velacord{:016x}",
      app::clock().wrapping_mul(0x2545_F491_4F6C_DD1D)
   );
   let kind = if file.kind.is_empty() {
      "application/octet-stream"
   } else {
      file.kind.as_str()
   };
   let mut body = Vec::with_capacity(file.bytes.len() + 256);
   body.extend_from_slice(
      format!(
         "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {kind}\r\n\r\n",
         name.replace('"', "_")
      )
      .as_bytes(),
   );
   body.extend_from_slice(&file.bytes);
   body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
   (format!("multipart/form-data; boundary={boundary}"), body)
}

fn reason_for(err: &WebTrouble) -> &'static str {
   match err {
      WebTrouble::BadUrl => "The upload address in the settings doesn't look right.",
      WebTrouble::TooSlow => "The upload took too long.",
      WebTrouble::TooBig => "The file is too big to upload.",
      WebTrouble::Broken(_) => "Couldn't reach the upload service.",
   }
}

fn status_reason(status: u16) -> &'static str {
   match status {
      401 | 403 => "The service said no. Check your token or password.",
      404 => "The upload address wasn't found. Check the settings.",
      413 => "The file is too big for the service.",
      429 => "The service is busy. Try again in a moment.",
      500..=599 => "The service had a problem. Try again later.",
      _ => "The service didn't accept the file.",
   }
}

async fn post(
   url: String,
   token: &str,
   file: &PickedFile,
   name: &str,
) -> Result<web::Answer, &'static str> {
   let (kind, body) = multipart(file, name);
   let response = web::fetch(web::Request {
      method: web::Method::Post,
      url,
      headers: vec![
         ("Authorization".to_owned(), token.to_owned()),
         ("Content-Type".to_owned(), kind),
      ],
      body: Some(body),
   })
   .await
   .map_err(|err| reason_for(&err))?;
   if (200..300).contains(&response.status) {
      Ok(response)
   } else {
      Err(status_reason(response.status))
   }
}

fn parsed(response: &web::Answer) -> Option<Tree> {
   Tree::parse(&String::from_utf8_lossy(&response.body))
}

async fn to_zipline(setup: &Setup, file: &PickedFile, name: &str) -> Result<String, &'static str> {
   if setup.zipline_url.is_empty() || setup.zipline_token.is_empty() {
      return Err("Add your Zipline address and token in the plugin settings first.");
   }
   let response = post(
      format!("{}/api/upload", setup.zipline_url),
      &setup.zipline_token,
      file,
      name,
   )
   .await?;
   let first = parsed(&response)
      .and_then(|reply| reply.at("files"))
      .and_then(|files| files.items().into_iter().next());
   first
      .and_then(|entry| entry.as_text().or_else(|| entry.text("url")))
      .filter(|link| link.starts_with("http"))
      .ok_or("The service answered, but sent no link back.")
}

async fn to_nest(setup: &Setup, file: &PickedFile, name: &str) -> Result<String, &'static str> {
   if setup.nest_token.is_empty() {
      return Err("Add your Nest token in the plugin settings first.");
   }
   let response = post(NEST_UPLOAD.to_owned(), &setup.nest_token, file, name).await?;
   parsed(&response)
      .and_then(|reply| reply.at("fileURL").or_else(|| reply.at("url"))?.as_text())
      .filter(|link| link.starts_with("http"))
      .ok_or("The service answered, but sent no link back.")
}

async fn to_webdav(setup: &Setup, file: &PickedFile, name: &str) -> Result<String, &'static str> {
   if setup.webdav_folder.is_empty() {
      return Err("Add your WebDAV folder in the plugin settings first.");
   }
   let path = encoded_path(name);
   let mut headers = vec![(
      "Content-Type".to_owned(),
      if file.kind.is_empty() {
         "application/octet-stream".to_owned()
      } else {
         file.kind.clone()
      },
   )];
   if !setup.webdav_user.is_empty() {
      let login =
         encode_base64(format!("{}:{}", setup.webdav_user, setup.webdav_password).as_bytes());
      headers.push(("Authorization".to_owned(), format!("Basic {login}")));
   }
   let response = web::fetch(web::Request {
      method: web::Method::Put,
      url: format!("{}/{path}", setup.webdav_folder),
      headers,
      body: Some(file.bytes.clone()),
   })
   .await
   .map_err(|err| reason_for(&err))?;
   if !(200..300).contains(&response.status) {
      return Err(status_reason(response.status));
   }
   let base = if setup.webdav_public.is_empty() {
      &setup.webdav_folder
   } else {
      &setup.webdav_public
   };
   Ok(format!("{base}/{path}"))
}

fn shape() -> Form {
   Form::Fields(vec![Field {
      name: "file".to_owned(),
      about: "The file to upload".to_owned(),
      takes: Takes::File,
      needed: true,
      ..Default::default()
   }])
}

async fn run_upload(file: PickedFile) -> commands::Answer {
   let setup = setup();
   let name = if setup.random_name {
      random_name(&file.name)
   } else {
      safe_name(&file.name)
   };
   screen::toast("Uploading the file");
   let result = match setup.service {
      Service::Zipline => to_zipline(&setup, &file, &name).await,
      Service::Nest => to_nest(&setup, &file, &name).await,
      Service::WebDav => to_webdav(&setup, &file, &name).await,
   };
   let link = match result {
      Ok(link) => link,
      Err(reason) => {
         app::note(&format!("file-upload: {reason}"));
         screen::toast(&format!("Upload failed. {reason}"));
         return commands::Answer::Nothing;
      },
   };
   if setup.send_now {
      screen::toast("Uploaded, sending the link");
      return commands::Answer::Send(link);
   }
   match screen::write(&link) {
      Ok(()) => screen::toast("Uploaded, the link is in your message box"),
      Err(_) => {
         screen::copy(&link);
         screen::toast("Uploaded, the link was copied");
      },
   }
   commands::Answer::Nothing
}

struct FileUpload;

#[velacord_sdk::plugin(
   options: Options,
   description: "Uploads a file to your own Zipline, Nest or WebDAV storage with /upload and gives you the link",
   warning: "Sends the file you pick with /upload, and the token or password you entered, to the service you chose: your Zipline, nest.rip or your WebDAV storage. Use addresses that start with https, otherwise they travel unprotected",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for FileUpload {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         0u32,
         "upload",
         "Uploads a file to your own storage and gives you the link",
         None,
         &shape(),
      )
      .map_err(|_| "Couldn't add the /upload command".to_owned())?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      let file = invocation.given.into_iter().find_map(|argument| {
         match argument.1 {
            Given::File(file) => Some(file),
            _ => None,
         }
      });
      let Some(file) = file else {
         screen::toast("Pick a file to upload");
         return commands::Answer::Nothing;
      };
      if file.bytes.is_empty() {
         screen::toast("That file is empty");
         return commands::Answer::Nothing;
      }
      if BUSY.replace(true) {
         screen::toast("Still uploading the last file, please wait");
         return commands::Answer::Nothing;
      }
      let outcome = run_upload(file).await;
      BUSY.set(false);
      outcome
   }

   async fn changed(_key: OptionsKey, options: Options) {
      SETUP.set(Some(options.into()));
      screen::toast("Saved");
   }
}
