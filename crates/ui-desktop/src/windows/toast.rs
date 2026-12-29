use std::{
   collections::HashMap,
   ffi::c_void,
   sync::{
      OnceLock,
      mpsc::{
         self,
         Sender,
      },
   },
};

use windows_sys::core::{
   GUID,
   HSTRING,
};

use super::{
   registry,
   winrt::{
      self,
      Failed,
      Object,
      Text,
      call,
      check,
      made,
   },
};
use crate::{
   Ask,
   NoticePowers,
   Progress,
   notices,
};

const APP: &str = "tools.velacord.Velacord";
const APP_KEY: &str = r"Software\Classes\AppUserModelId\tools.velacord.Velacord";
const GROUP: &str = "velacord";

const MANAGER: GUID = GUID::from_u128(0x50AC103F_D235_4598_BBEF_98FE4D1A3AD4);
const NOTIFIER_2: GUID = GUID::from_u128(0x354389C6_7C01_4BD5_9C20_604340CD2B74);
const TOAST_MAKER: GUID = GUID::from_u128(0x04124B20_82C6_4229_B109_FD9ED4662B53);
const TOAST_2: GUID = GUID::from_u128(0x9DFB9FD1_143A_490E_90BF_B9FBA7132DE7);
const TOAST_4: GUID = GUID::from_u128(0x15154935_28EA_4727_88E9_C58680E2D118);
const TOAST_DATA: GUID = GUID::from_u128(0x9FFD2312_9D6A_4AAF_B6AC_FF17F0C1F280);
const TEXTS_BY_NAME: GUID = GUID::from_u128(0xF6D1F700_49C2_52AE_8154_826F9908773C);
const XML: GUID = GUID::from_u128(0xF7F3A506_1E87_42D6_BCFB_B8C809FA5494);
const XML_LOADER: GUID = GUID::from_u128(0x6CD0E74E_EE65_4489_9EBF_CA43E87BA637);
const WHEN_CLICKED: GUID = GUID::from_u128(0xAB54DE2D_97D9_5528_B6AD_105AFE156530);
const CLICK: GUID = GUID::from_u128(0xE3BF92F3_C197_436F_8265_0625824F8DAC);

type Job = Box<dyn FnOnce(&mut Toasts) + Send>;

struct Toasts {
   notifier: Object,
   shown:    HashMap<String, (Object, bool)>,
   changes:  u32,
}

fn work<T: Send + 'static>(
   job: impl FnOnce(&mut Toasts) -> Result<T, Failed> + Send + 'static,
) -> Option<T> {
   static JOBS: OnceLock<Option<Sender<Job>>> = OnceLock::new();
   let jobs = JOBS.get_or_init(start).as_ref()?;
   let (answer, answered) = mpsc::channel();
   let job = move |toasts: &mut Toasts| {
      let done = job(toasts).inspect_err(|err| log::info!("notifications: {err}"));
      if answer.send(done.ok()).is_err() {
         log::info!("notifications: nobody waited for the answer");
      }
   };
   jobs.send(Box::new(job)).ok()?;
   answered.recv().ok()?
}

fn start() -> Option<Sender<Job>> {
   let (jobs, waiting) = mpsc::channel::<Job>();
   let (ready, is_ready) = mpsc::channel();
   crate::in_background("velacord-toast", move || {
      let toasts = Toasts::new().inspect_err(|err| log::info!("notifications: {err}"));
      let told = ready.send(toasts.is_ok());
      if let (Ok(mut toasts), Ok(())) = (toasts, told) {
         waiting.iter().for_each(|job| job(&mut toasts));
      }
   });
   is_ready.recv().unwrap_or(false).then_some(jobs)
}

pub fn caps() -> NoticePowers {
   static CAPS: OnceLock<NoticePowers> = OnceLock::new();
   *CAPS.get_or_init(|| {
      let progress = work(|toasts| Ok(toasts.notifier.wanted_as(&NOTIFIER_2).is_ok()));
      let caps = NoticePowers {
         actions:  progress.is_some(),
         progress: progress.unwrap_or(false),
      };
      log::info!("toast: {caps:?}");
      caps
   })
}

pub fn ask(ask: &Ask<'_>) -> bool {
   let tag = ask.tag.to_owned();
   let xml = page(
      &format!(
         "<text>{}</text><text>{}</text>",
         escaped(ask.title),
         escaped(ask.body)
      ),
      ask.buttons,
   );
   work(move |toasts| toasts.show(tag, &xml, None)).is_some()
}

pub fn progress(progress: &Progress<'_>) -> bool {
   let (tag, status) = (progress.tag.to_owned(), progress.status.to_owned());
   let value = format!("{:.3}", progress.share_done.clamp(0.0, 1.0));
   let xml = page(
      &format!(
         r#"<text>{}</text><progress value="{{progressValue}}" status="{{progressStatus}}"/>"#,
         escaped(progress.title)
      ),
      progress.button.as_slice(),
   );
   work(move |toasts| {
      let data = toasts.data(&value, &status)?;
      if toasts.shown.get(&tag).is_some_and(|&(_, moves)| moves) {
         toasts.move_on(&tag, &data)
      } else {
         toasts.show(tag, &xml, Some(&data))
      }
   })
   .is_some()
}

fn escaped(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   for letter in text.chars() {
      match letter {
         '&' => out.push_str("&amp;"),
         '<' => out.push_str("&lt;"),
         '>' => out.push_str("&gt;"),
         '"' => out.push_str("&quot;"),
         '\'' => out.push_str("&apos;"),
         _ => out.push(letter),
      }
   }
   out
}

fn page(content: &str, buttons: &[(&str, &str)]) -> String {
   let buttons = buttons
      .iter()
      .map(|(id, label)| {
         let (id, label) = (escaped(id), escaped(label));
         format!(r#"<action content="{label}" arguments="{id}" activationType="foreground"/>"#)
      })
      .collect::<String>();
   let actions = match buttons.as_str() {
      "" => String::new(),
      buttons => format!("<actions>{buttons}</actions>"),
   };
   format!(
      r#"<toast launch=""><visual><binding template="ToastGeneric">{content}</binding></visual>{actions}</toast>"#
   )
}

impl Toasts {
   fn new() -> Result<Self, Failed> {
      winrt::start()?;
      registry::write(APP_KEY, "DisplayName", "Velacord").map_err(|err| {
         log::info!("notifications: {err}");
         Failed::at("Registering Velacord")
      })?;
      let manager = Object::factory(
         "Windows.UI.Notifications.ToastNotificationManager",
         &MANAGER,
      )?;
      let app = Text::new(APP)?;
      let notifier = made("CreateToastNotifierWithId", |out| unsafe {
         call!(manager, 7, app.raw() => HSTRING, out => *mut *mut c_void)
      })?;
      Ok(Self {
         notifier,
         shown: HashMap::new(),
         changes: 0,
      })
   }

   fn data(&mut self, value: &str, status: &str) -> Result<Object, Failed> {
      let data =
         Object::new("Windows.UI.Notifications.NotificationData")?.wanted_as(&TOAST_DATA)?;
      let texts = made("Values", |out| unsafe {
         call!(data, 6, out => *mut *mut c_void)
      })?
      .wanted_as(&TEXTS_BY_NAME)?;
      for (name, text) in [("progressValue", value), ("progressStatus", status)] {
         let (name, text) = (Text::new(name)?, Text::new(text)?);
         let mut replaced = 0_u8;
         check("Insert", unsafe {
            call!(
               texts,
               10,
               name.raw() => HSTRING,
               text.raw() => HSTRING,
               &raw mut replaced => *mut u8
            )
         })?;
      }
      self.changes += 1;
      check("SequenceNumber", unsafe {
         call!(data, 8, self.changes => u32)
      })?;
      Ok(data)
   }

   fn show(&mut self, tag: String, xml: &str, data: Option<&Object>) -> Result<(), Failed> {
      let page = Object::new("Windows.Data.Xml.Dom.XmlDocument")?;
      page.wanted_as(&XML_LOADER)?.set_text("LoadXml", 6, xml)?;
      let page = page.wanted_as(&XML)?;
      let maker = Object::factory("Windows.UI.Notifications.ToastNotification", &TOAST_MAKER)?;
      let toast = made("CreateToastNotification", |out| unsafe {
         call!(maker, 6, page.raw() => *mut c_void, out => *mut *mut c_void)
      })?;

      let named = toast.wanted_as(&TOAST_2)?;
      named.set_text("Tag", 6, &tag)?;
      named.set_text("Group", 8, GROUP)?;
      if let Some(data) = data {
         let moving = toast.wanted_as(&TOAST_4)?;
         check("Data", unsafe {
            call!(moving, 7, data.raw() => *mut c_void)
         })?;
      }

      let clicked = {
         let tag = tag.clone();
         winrt::listener(WHEN_CLICKED, move |click| on_click(&tag, click))
      };
      let mut token = 0_i64;
      check("Activated", unsafe {
         call!(toast, 11, clicked.raw() => *mut c_void, &raw mut token => *mut i64)
      })?;
      check("Show", unsafe {
         call!(self.notifier, 6, toast.raw() => *mut c_void)
      })?;
      self.shown.insert(tag, (toast, data.is_some()));
      Ok(())
   }

   fn move_on(&self, tag: &str, data: &Object) -> Result<(), Failed> {
      let notifier = self.notifier.wanted_as(&NOTIFIER_2)?;
      let (tag, group) = (Text::new(tag)?, Text::new(GROUP)?);
      let mut outcome = 0_i32;
      check("UpdateWithTagAndGroup", unsafe {
         call!(
            notifier,
            6,
            data.raw() => *mut c_void,
            tag.raw() => HSTRING,
            group.raw() => HSTRING,
            &raw mut outcome => *mut i32
         )
      })
   }
}

fn on_click(tag: &str, click: *mut c_void) {
   let button = unsafe { Object::borrowed(click) }.and_then(|click| {
      let click = click.wanted_as(&CLICK).ok()?;
      let mut button = Text::new("").ok()?;
      check("Arguments", unsafe {
         call!(click, 6, button.place() => *mut HSTRING)
      })
      .ok()?;
      Some(button.to_string())
   });
   if let Some(button) = button.filter(|button| !button.is_empty()) {
      notices::pressed(tag, &button);
   }
}

#[cfg(test)]
mod tests {
   use super::page;

   #[test]
   fn texts_and_buttons_cannot_break_out_of_the_page() {
      let xml = page("<text>hi</text>", &[("a\"b", "Yes & <no>"), ("c", "it's")]);
      assert_eq!(
         xml,
         concat!(
            r#"<toast launch=""><visual><binding template="ToastGeneric"><text>hi</text></binding></visual>"#,
            r#"<actions><action content="Yes &amp; &lt;no&gt;" arguments="a&quot;b" activationType="foreground"/>"#,
            r#"<action content="it&apos;s" arguments="c" activationType="foreground"/></actions></toast>"#,
         )
      );
      assert!(!page("", &[]).contains("actions"));
   }
}
