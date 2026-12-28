use std::{
   ffi::c_void,
   sync::Arc,
   thread,
};

#[cfg(any(x86_desktop, target_os = "macos"))]
use super::actions::Action;
use super::{
   fields::FORM,
   spec::{
      OnPress,
      OnText,
   },
   stage::{
      self,
      Content,
   },
   work::page_work,
};
#[cfg(any(x86_desktop, target_os = "macos"))]
use crate::detour::guarded;

#[derive(Clone)]
pub enum Status {
   Idle,
   Working(String),
   Failed(String),
}

impl Status {
   fn failed(text: &str) -> Self {
      Self::Failed(text.to_owned())
   }
}

#[derive(Clone)]
pub struct Form {
   pub title:      String,
   pub subtitle:   Option<String>,
   pub hint:       &'static str,
   pub button:     &'static str,
   pub is_new:     bool,
   pub status:     Status,
   pub unreadable: &'static str,
   pub submit:     OnText,
}

impl Form {
   const fn new(title: String, button: &'static str, submit: OnText) -> Self {
      Self {
         title,
         subtitle: None,
         hint: "",
         button,
         is_new: true,
         status: Status::Idle,
         unreadable: "Could not read the text field",
         submit,
      }
   }
}

#[derive(Clone)]
pub struct SettingField {
   pub title:  String,
   pub plugin: String,
   pub key:    String,
   pub then:   Option<OnPress>,
}

#[derive(Clone)]
pub struct Prompt {
   pub title:     String,
   pub on_submit: OnText,
}

pub fn submit(app: *mut c_void) {
   if let Some(Content::Form(form)) = stage::opened() {
      match FORM.text(app) {
         Some(text) => (form.submit)(text.trim().to_owned()),
         None => stage::show_status(Status::failed(form.unreadable)),
      }
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
pub fn submit_on_enter(app: *mut c_void) -> bool {
   let action = match stage::opened() {
      Some(Content::Form(form)) if !matches!(form.status, Status::Working(_)) => {
         Some(Action::Here(submit))
      },
      Some(Content::Page(page)) if !page.spec.holds_many_lines() => {
         let main = page.spec.footer().find(|button| button.primary);
         main.map(|button| Action::Press(Arc::clone(&button.on_press)))
      },
      _ => None,
   };
   let does_something = action.is_some();
   if let Some(action) = action {
      guarded(|| action.run(app));
   }
   does_something
}

fn close() {
   stage::close_if(|content| matches!(content, Content::Form(_)));
}

fn install(url: String) {
   if url.is_empty() {
      let what = "Enter an https:// link to a .wasm plugin file";
      return stage::show_status(Status::failed(what));
   }
   let what = "Downloading and installing plugin...";
   stage::show_status(Status::Working(what.to_owned()));
   thread::spawn(move || {
      match phoenix_runtime::install(&url) {
         Ok(installed) => {
            close();
            phoenix_ui_desktop::toast(&installed.to_string());
         },
         Err(phoenix_runtime::Error::Declined { .. }) => close(),
         Err(err) => stage::show_status(Status::Failed(err.to_string())),
      }
   });
}

pub fn open_install_url() {
   let title = "Install Plugin from URL".to_owned();
   let about = "Paste an https:// link to a .wasm plugin for Velacord.".to_owned();
   stage::show_alone(Content::Form(Form {
      subtitle: Some(about),
      hint: "https://example.com/plugin.wasm",
      unreadable: "Could not read URL field",
      ..Form::new(title, "Install Plugin", Arc::new(install))
   }));
}

pub fn open_setting_editor(field: SettingField) {
   let SettingField {
      title,
      plugin,
      key,
      then,
   } = field;
   let subtitle = Some(plugin.clone());
   let save = move |text| {
      phoenix_runtime::set_setting(&plugin, &key, phoenix_runtime::Chosen::Text(text));
      stage::close_open();
      if let Some(then) = then.clone() {
         page_work(move || then());
      }
   };
   stage::show_over_open_page(Content::Form(Form {
      subtitle,
      hint: "Leave empty to clear",
      ..Form::new(title, "Save", Arc::new(save))
   }));
}

pub fn open_prompt(prompt: Prompt) {
   let Prompt { title, on_submit } = prompt;
   let send = move |text: String| {
      if !text.is_empty() {
         stage::close_open();
         let on_submit = Arc::clone(&on_submit);
         thread::spawn(move || on_submit(text));
      }
   };
   stage::show_alone(Content::Form(Form::new(title, "Send", Arc::new(send))));
}
