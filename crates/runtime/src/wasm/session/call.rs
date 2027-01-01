use std::{
   pin::Pin,
   sync::{
      Arc,
      mpsc::Sender,
   },
};

use wasmtime::component::Accessor;

use crate::{
   lists::DmEvent,
   wasm::{
      Exports,
      Guest,
      bindings::velacord::api::{
         base::Spot,
         glass::DiscordTheme,
         menus::Subject,
         options::Value,
         rest::Request,
         view::Touch,
      },
      calls::pass_along,
      data::Lease,
      lists::wish,
      ui::{
         Tree,
         redraw,
      },
   },
};

type Running<'call> = Pin<Box<dyn Future<Output = wasmtime::Result<()>> + Send + 'call>>;

pub type Job =
   Box<dyn for<'call> FnOnce(&'call Accessor<Guest>, Arc<Exports>) -> Running<'call> + Send>;

pub enum Picked {
   Message(Lease),
   Other(Subject),
}

pub enum Call {
   Account(u64),
   Answered {
      tag:     u32,
      request: Request,
      code:    u16,
      body:    Lease,
   },
   DmList(DmEvent),
   Heard {
      tag:   u32,
      event: String,
      data:  Lease,
   },
   Later {
      tag:   u32,
      about: u64,
   },
   MenuChosen {
      tag:   u32,
      child: Option<u32>,
      on:    Picked,
   },
   OptionChanged {
      key:   String,
      value: Value,
   },
   OptionPressed(String),
   Own(Job),
   Start,
   Stop(Sender<()>),
   Theme(DiscordTheme),
   Touched {
      tag:   u32,
      touch: Touch,
      spot:  Spot,
      page:  Option<Tree>,
   },
}

impl Call {
   pub(super) async fn make(
      self,
      accessor: &Accessor<Guest>,
      exports: Arc<Exports>,
   ) -> wasmtime::Result<()> {
      match self {
         Self::Account(user) => {
            if let Some(account) = &exports.account {
               account.call_account(accessor, user).await?;
            }
         },
         Self::Answered {
            tag,
            request,
            code,
            body,
         } => {
            if let Some(answer) = &exports.answer {
               let tree = pass_along(accessor, body.root())?;
               answer
                  .call_answered(accessor, tag, request, code, tree)
                  .await?;
            }
            body.end();
         },
         Self::DmList(event) => {
            if let Some(groups) = &exports.groups {
               match event {
                  DmEvent::Toggled { id, collapsed } => {
                     groups.call_folded(accessor, id, collapsed).await?;
                  },
                  DmEvent::Chosen { id, action } => {
                     groups.call_wished(accessor, id, wish(action)).await?;
                  },
               }
            }
         },
         Self::Heard { tag, event, data } => {
            if let Some(handler) = &exports.event {
               let tree = pass_along(accessor, data.root())?;
               let told = handler.call_heard(accessor, tag, event, tree).await;
               data.end();
               told?;
            }
         },
         Self::Later { tag, about } => exports.plugin.call_later(accessor, tag, about).await?,
         Self::MenuChosen { tag, child, on } => {
            let Some(menu) = &exports.menu else {
               return Ok(());
            };
            let (subject, message) = match on {
               Picked::Other(subject) => (subject, None),
               Picked::Message(message) => {
                  let tree = pass_along(accessor, message.root())?;
                  (Subject::Message(tree), Some(message))
               },
            };
            let done = menu.call_chosen(accessor, tag, child, subject).await;
            if let Some(message) = message {
               message.end();
            }
            done?;
         },
         Self::OptionChanged { key, value } => {
            accessor.with(|mut access| access.get().match_holds());
            if let Some(options) = &exports.options {
               options.call_changed(accessor, key, value).await?;
            }
         },
         Self::OptionPressed(key) => {
            if let Some(options) = &exports.options {
               options.call_pressed(accessor, key).await?;
            }
         },
         Self::Own(job) => job(accessor, exports).await?,
         Self::Start => {
            if let Err(why) = exports.plugin.call_start(accessor).await? {
               accessor.with(|mut access| access.get().refused = Some(why));
            }
         },
         Self::Stop(until_done) => {
            if let Some(stop) = &exports.stop {
               stop.call_stop(accessor).await?;
            }
            drop(until_done);
         },
         Self::Theme(now) => {
            if let Some(theme) = &exports.theme {
               theme.call_theme(accessor, now).await?;
            }
         },
         Self::Touched {
            tag,
            touch,
            spot,
            page,
         } => {
            if let Some(page) = page {
               redraw(&page);
            }
            if let Some(handler) = &exports.touch {
               handler.call_touched(accessor, tag, touch, spot).await?;
            }
         },
      }
      Ok(())
   }
}
