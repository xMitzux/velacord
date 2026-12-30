use std::{
   io::{
      BufRead as _,
      BufReader,
      Write as _,
   },
   net::{
      TcpListener,
      TcpStream,
   },
   path::PathBuf,
   sync::OnceLock,
   time::Duration,
};

static PORT: OnceLock<Option<u16>> = OnceLock::new();

pub fn folder() -> PathBuf {
   std::env::temp_dir().join("velacord-images")
}

pub fn url(name: &str) -> Option<String> {
   let port = (*PORT.get_or_init(start))?;
   Some(format!("http://127.0.0.1:{port}/{name}"))
}

fn start() -> Option<u16> {
   let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
   let port = listener.local_addr().ok()?.port();
   std::thread::Builder::new()
      .name("velacord-images".to_owned())
      .spawn(move || {
         for stream in listener.incoming().flatten() {
            let _ = std::thread::Builder::new()
               .name("velacord-image".to_owned())
               .spawn(move || serve(stream));
         }
      })
      .ok()?;
   Some(port)
}

fn allowed(name: &str) -> bool {
   let is_plain = |byte: u8| matches!(byte, b'-' | b'.') || byte.is_ascii_alphanumeric();
   (1..80).contains(&name.len())
      && name.bytes().all(is_plain)
      && !name.starts_with('.')
      && !name.contains("..")
}

fn kind(name: &str) -> String {
   match name.rsplit('.').next() {
      Some("jpg") => "image/jpeg".to_owned(),
      Some(known @ ("png" | "jpeg" | "gif" | "webp" | "avif" | "bmp")) => format!("image/{known}"),
      _ => "application/octet-stream".to_owned(),
   }
}

fn serve(mut stream: TcpStream) {
   let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
   let Ok(clone) = stream.try_clone() else {
      return;
   };
   let mut reader = BufReader::new(clone);
   let mut line = String::new();
   if reader.read_line(&mut line).is_err() {
      return;
   }
   let path = line.split_whitespace().nth(1).unwrap_or_default();
   let name = path.trim_start_matches('/');
   let body = (line.starts_with("GET ") && allowed(name))
      .then(|| std::fs::read(folder().join(name)).ok())
      .flatten();
   let _ = match body {
      Some(body) => {
         let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: \
             max-age=31536000\r\nConnection: close\r\n\r\n",
            kind(name),
            body.len()
         );
         stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(&body))
      },
      None => {
         stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
      },
   };
}
