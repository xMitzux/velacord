use std::{
   ffi::{
      CStr,
      c_void,
   },
   mem::offset_of,
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicPtr,
         Ordering,
      },
   },
};

use jni_sys::{
   _jmethodID,
   _jobject,
   JNI_FALSE,
   JNI_OK,
   JNI_TRUE,
   JNI_VERSION_1_6,
   JNIEnv,
   JNINativeInterface__1_6,
   JNINativeMethod,
   jboolean,
   jbyteArray,
   jclass,
   jint,
   jlong,
   jmethodID,
   jobject,
   jvalue,
};
use phoenix_hook::image::swap_words;

use crate::{
   bridge::{
      self,
      Action,
   },
   jvm::{
      CLASS,
      CLASS_LOADER,
      Class,
      SAVED,
      STRING,
      Table,
      class,
      clear_exception,
      env,
      jni,
      new_bytes,
      on_thread_stack,
      read_bytes,
      read_string,
      signature,
      table,
      vm,
   },
};

const FUNCTION0: Class = class!(kotlin::jvm::functions::Function0);
const WASM_RUNTIMES: [(Class, &CStr); 2] = [
   (
      class!(com::discord::nativeapp::leyline::bridge::WasmRuntime),
      c"Java_com_discord_nativeapp_leyline_bridge_WasmRuntime_nativeDispatch",
   ),
   (
      class!(com::discord::nativeapp::bridge::WasmRuntime),
      c"Java_com_discord_nativeapp_bridge_WasmRuntime_nativeDispatch",
   ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
   Other,
   ApplyOps,
   Invoke,
}

type DispatchFn = unsafe extern "system" fn(*mut JNIEnv, jclass, jlong, jbyteArray) -> jboolean;

static PATCH_LOCK: Mutex<()> = Mutex::new(());
static METHODS: Mutex<Vec<(usize, Method)>> = Mutex::new(Vec::new());
static GUEST_HOST: AtomicPtr<_jobject> = AtomicPtr::new(ptr::null_mut());
static INVOKE_METHOD: AtomicPtr<_jmethodID> = AtomicPtr::new(ptr::null_mut());
static NATIVES_BOUND: AtomicBool = AtomicBool::new(false);
static ORIGINAL_DISPATCH: OnceLock<DispatchFn> = OnceLock::new();
static ENQUEUE_METHOD: AtomicPtr<_jmethodID> = AtomicPtr::new(ptr::null_mut());
static ENQUEUE_CLASS: AtomicPtr<_jobject> = AtomicPtr::new(ptr::null_mut());
const ENQUEUE_DEFAULTS: jint = 0b110;
const WAKE_SENTINEL: &[u8] = b"\0\0\0\0PHXW";

pub fn attach() {
   if SAVED.get().is_some() {
      return;
   }
   let vm = vm();
   if vm.is_null() {
      return;
   }
   let mut raw_env: *mut c_void = ptr::null_mut();
   if unsafe { ((**vm).v1_2.GetEnv)(vm, &raw mut raw_env, JNI_VERSION_1_6) } != JNI_OK
      || raw_env.is_null()
   {
      return;
   }
   let env = raw_env.cast::<JNIEnv>();

   let _guard = PATCH_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
   if SAVED.get().is_some() {
      return;
   }
   let (functions, saved) = unsafe { (*env, (**env).v1_6) };
   if SAVED.set(Table(saved)).is_err() {
      return;
   }

   let base = functions as usize;
   let writes = [
      (
         base + offset_of!(JNINativeInterface__1_6, CallVoidMethodA),
         call_void_method_a as *const () as usize,
      ),
      (
         base + offset_of!(JNINativeInterface__1_6, CallObjectMethodA),
         call_object_method_a as *const () as usize,
      ),
   ];
   match unsafe { swap_words(&writes) } {
      Ok(_) => log::info!("bridge: JNI table patched"),
      Err(err) => log::warn!("bridge: JNI table patch failed: {err}"),
   }
}

pub fn invoke(frame: &[u8]) -> bool {
   on_thread_stack(|| invoke_here(frame)).unwrap_or(false)
}

fn invoke_here(frame: &[u8]) -> bool {
   let guest_host = GUEST_HOST.load(Ordering::Acquire);
   if guest_host.is_null() {
      return false;
   }
   let Some(env) = env() else {
      return false;
   };

   unsafe {
      let Some((array, _)) = new_bytes(env, frame) else {
         return false;
      };
      let method = INVOKE_METHOD.load(Ordering::Acquire);
      let result = jni!(
         env,
         CallObjectMethodA,
         guest_host,
         method,
         [jvalue { l: array }].as_ptr()
      );
      if !result.is_null() {
         jni!(env, DeleteLocalRef, result);
      }
      jni!(env, DeleteLocalRef, array);
      if clear_exception(env) {
         log::warn!("bridge: GuestHost.invoke threw on a phoenix frame");
         return false;
      }
   }
   true
}

pub fn wake() {
   let _ = inject(WAKE_SENTINEL);
}

pub fn inject(frame: &[u8]) -> bool {
   on_thread_stack(|| inject_here(frame)).unwrap_or(false)
}

fn inject_here(frame: &[u8]) -> bool {
   let guest_host = GUEST_HOST.load(Ordering::Acquire);
   let (Some(body), false) = (frame.strip_prefix(&[0; 4]), guest_host.is_null()) else {
      return false;
   };
   let Some(env) = env() else {
      return false;
   };
   unsafe {
      let mut method = ENQUEUE_METHOD.load(Ordering::Acquire);
      if method.is_null() {
         let Some((found, class)) = enqueue_method(env, guest_host) else {
            log::warn!("bridge: GuestHost has no d to queue frames");
            return false;
         };
         method = found;
         ENQUEUE_CLASS.store(class, Ordering::Release);
         ENQUEUE_METHOD.store(method, Ordering::Release);
      }
      let Some((array, _)) = new_bytes(env, body) else {
         return false;
      };
      let class = ENQUEUE_CLASS.load(Ordering::Acquire);
      if class.is_null() {
         jni!(
            env,
            CallVoidMethodA,
            guest_host,
            method,
            [jvalue { l: array }, jvalue { l: ptr::null_mut() }].as_ptr()
         );
      } else {
         let args = [
            jvalue { l: guest_host },
            jvalue { l: array },
            jvalue { l: ptr::null_mut() },
            jvalue { l: ptr::null_mut() },
            jvalue { i: ENQUEUE_DEFAULTS },
         ];
         jni!(env, CallStaticVoidMethodA, class, method, args.as_ptr());
      }
      jni!(env, DeleteLocalRef, array);
      !clear_exception(env)
   }
}

unsafe fn enqueue_method(env: *mut JNIEnv, guest_host: jobject) -> Option<(jmethodID, jobject)> {
   unsafe {
      if jni!(env, PushLocalFrame, 16) != JNI_OK {
         clear_exception(env);
         return None;
      }
      let class = jni!(env, GetObjectClass, guest_host);
      let instance = jni!(
         env,
         GetMethodID,
         class,
         c"d".as_ptr(),
         signature!(([byte], FUNCTION0) -> void).as_ptr()
      );
      clear_exception(env);
      let found = if instance.is_null() {
         static_enqueue(env, class).and_then(|method| {
            let global = jni!(env, NewGlobalRef, class);
            (!global.is_null()).then_some((method, global))
         })
      } else {
         Some((instance, ptr::null_mut()))
      };
      clear_exception(env);
      jni!(env, PopLocalFrame, ptr::null_mut());
      found
   }
}

unsafe fn static_enqueue(env: *mut JNIEnv, class: jclass) -> Option<jmethodID> {
   unsafe {
      let class_class = CLASS.find(env).ok()?;
      let declared = jni!(
         env,
         GetMethodID,
         class_class,
         c"getDeclaredMethods".as_ptr(),
         c"()[Ljava/lang/reflect/Method;".as_ptr()
      );
      if declared.is_null() {
         return None;
      }
      let methods = jni!(env, CallObjectMethodA, class, declared, ptr::null());
      if methods.is_null() || clear_exception(env) {
         return None;
      }
      let mut found = Vec::new();
      for index in 0..jni!(env, GetArrayLength, methods) {
         let method = jni!(env, GetObjectArrayElement, methods, index);
         let method_class = jni!(env, GetObjectClass, method);
         let to_string = jni!(
            env,
            GetMethodID,
            method_class,
            c"toString".as_ptr(),
            signature!(() -> STRING).as_ptr()
         );
         let text = if to_string.is_null() {
            None
         } else {
            let string = jni!(env, CallObjectMethodA, method, to_string, ptr::null());
            let read = read_string(env, string);
            jni!(env, DeleteLocalRef, string);
            read
         };
         jni!(env, DeleteLocalRef, method_class);
         if text.as_deref().is_some_and(is_static_enqueue) {
            found.push(jni!(env, FromReflectedMethod, method));
         }
         jni!(env, DeleteLocalRef, method);
      }
      jni!(env, DeleteLocalRef, methods);
      match found[..] {
         [method] if !method.is_null() => Some(method),
         _ => None,
      }
   }
}

fn is_static_enqueue(text: &str) -> bool {
   let Some((head, params)) = text.strip_suffix(')').and_then(|text| text.split_once('(')) else {
      return false;
   };
   let params = params.split(',').collect::<Vec<_>>();
   head.contains(" static void ")
      && head.rsplit_once('.').is_some_and(|(owner, _)| owner.ends_with(".GuestHost"))
      && matches!(
         params[..],
         [host, "byte[]", "kotlin.jvm.functions.Function0", _, "int"] if host.ends_with(".GuestHost")
      )
}

unsafe fn method_kind(env: *mut JNIEnv, obj: jobject, method: jmethodID) -> Method {
   let key = method as usize;
   let cached = METHODS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .find(|(id, _)| *id == key)
      .map(|&(_, kind)| kind);
   if let Some(kind) = cached {
      return kind;
   }

   let kind = unsafe {
      if jni!(env, PushLocalFrame, 8) != JNI_OK {
         clear_exception(env);
         return Method::Other;
      }
      let resolve = || -> Option<Method> {
         let class = jni!(env, GetObjectClass, obj);
         let reflected = jni!(env, ToReflectedMethod, class, method, JNI_FALSE);
         if reflected.is_null() {
            return None;
         }
         let reflected_class = jni!(env, GetObjectClass, reflected);
         let get_name = c"getName".as_ptr();
         let signature = signature!(() -> STRING).as_ptr();
         let method_name = jni!(env, GetMethodID, reflected_class, get_name, signature);
         if method_name.is_null() {
            return None;
         }
         let name = read_string(
            env,
            jni!(env, CallObjectMethodA, reflected, method_name, ptr::null()),
         )?;
         let class_class = CLASS.find(env).ok()?;
         let class_name = jni!(env, GetMethodID, class_class, get_name, signature);
         if class_name.is_null() {
            return None;
         }
         let owner = read_string(
            env,
            jni!(env, CallObjectMethodA, class, class_name, ptr::null()),
         )?;
         if !owner.contains("bridge.GuestHost") {
            return Some(Method::Other);
         }
         Some(match name.as_str() {
            "applyOps" => Method::ApplyOps,
            "invoke" => Method::Invoke,
            _ => Method::Other,
         })
      };
      let kind = resolve().unwrap_or(Method::Other);
      clear_exception(env);
      jni!(env, PopLocalFrame, ptr::null_mut());
      kind
   };

   let mut methods = METHODS.lock().unwrap_or_else(PoisonError::into_inner);
   if methods.len() < 64 {
      methods.push((key, kind));
   }
   kind
}

unsafe extern "system" fn call_void_method_a(
   env: *mut JNIEnv,
   obj: jobject,
   method: jmethodID,
   args: *const jvalue,
) {
   let watch = bridge::watching();
   unsafe {
      let original = table(env).CallVoidMethodA;
      let kind = if watch || !NATIVES_BOUND.load(Ordering::Acquire) {
         method_kind(env, obj, method)
      } else {
         Method::Other
      };
      if kind != Method::Other {
         bind_natives(env, obj);
      }
      if !watch || kind != Method::ApplyOps {
         return original(env, obj, method, args);
      }

      let batch = read_bytes(env, (*args).l, Some((*args.add(1)).i));
      let (action, _guard) = bridge::ops(&batch);
      match action {
         Action::Drop => {},
         Action::Pass => original(env, obj, method, args),
         Action::Replace(replaced) => {
            let Some((array, len)) = new_bytes(env, &replaced) else {
               return original(env, obj, method, args);
            };
            let replaced_args = [jvalue { l: array }, jvalue { i: len }];
            original(env, obj, method, replaced_args.as_ptr());
            jni!(env, DeleteLocalRef, array);
         },
      }
   }
}

unsafe extern "system" fn call_object_method_a(
   env: *mut JNIEnv,
   obj: jobject,
   method: jmethodID,
   args: *const jvalue,
) -> jobject {
   let watch = bridge::watching();
   unsafe {
      let original = table(env).CallObjectMethodA;
      let kind = if watch || !NATIVES_BOUND.load(Ordering::Acquire) {
         method_kind(env, obj, method)
      } else {
         Method::Other
      };
      if kind != Method::Other {
         bind_natives(env, obj);
      }
      if !watch || kind != Method::Invoke {
         return original(env, obj, method, args);
      }

      remember_guest_host(env, obj, method);
      let request = (*args).l;
      let head = read_bytes(env, request, Some(6));
      if !head.starts_with(&[0; 4]) {
         match bridge::host_call(&head, || read_bytes(env, request, None)) {
            Action::Pass => {},
            Action::Drop => return ptr::null_mut(),
            Action::Replace(replaced) => {
               if let Some((array, _)) = new_bytes(env, &replaced) {
                  let result = original(env, obj, method, [jvalue { l: array }].as_ptr());
                  jni!(env, DeleteLocalRef, array);
                  return result;
               }
            },
         }
         return original(env, obj, method, args);
      }
      let frame = read_bytes(env, request, None);
      let (action, _guard) = bridge::ops(&frame[4..]);
      match action {
         Action::Drop => ptr::null_mut(),
         Action::Pass => original(env, obj, method, args),
         Action::Replace(replaced) => {
            let mut replaced_frame = vec![0; 4];
            replaced_frame.extend_from_slice(&replaced);
            let Some((array, _)) = new_bytes(env, &replaced_frame) else {
               return original(env, obj, method, args);
            };
            let result = original(env, obj, method, [jvalue { l: array }].as_ptr());
            jni!(env, DeleteLocalRef, array);
            result
         },
      }
   }
}

pub fn guest_host() -> jobject {
   GUEST_HOST.load(Ordering::Acquire)
}

pub fn ready() -> bool {
   !guest_host().is_null()
}

unsafe fn remember_guest_host(env: *mut JNIEnv, obj: jobject, method: jmethodID) {
   let current = GUEST_HOST.load(Ordering::Acquire);
   if !current.is_null() && unsafe { jni!(env, IsSameObject, current, obj) } == JNI_TRUE {
      return;
   }
   INVOKE_METHOD.store(method, Ordering::Release);
   let global = unsafe { jni!(env, NewGlobalRef, obj) };
   GUEST_HOST.store(global, Ordering::Release);
   if !current.is_null() {
      log::info!("bridge: GuestHost replaced after the activity was recreated");
   }
}

unsafe extern "system" fn native_dispatch(
   env: *mut JNIEnv,
   class: jclass,
   handle: jlong,
   frame: jbyteArray,
) -> jboolean {
   attach();
   crate::themes::tick();
   let Some(&original) = ORIGINAL_DISPATCH.get() else {
      log::warn!("bridge: nativeDispatch bound without the original");
      return JNI_FALSE;
   };
   unsafe {
      for pending in bridge::take_deferred() {
         if let Some((array, _)) = new_bytes(env, &pending) {
            let _ = original(env, class, handle, array);
            jni!(env, DeleteLocalRef, array);
         }
      }

      let mut payload = read_bytes(env, frame, None);
      let mut stripped_wake = false;
      if payload == WAKE_SENTINEL {
         return JNI_TRUE;
      }
      if payload.first() == Some(&4)
         && let Ok(items) = phoenix_wire::decode_dispatch(&payload)
      {
         let wakes = items
            .iter()
            .filter(|item| &payload[item.offset..item.offset + item.len] == WAKE_SENTINEL)
            .map(|item| item.offset)
            .collect::<Vec<_>>();
         if !wakes.is_empty() {
            if wakes.len() == items.len() {
               return JNI_TRUE;
            }
            payload = phoenix_wire::without_frames(&payload, &wakes);
            stripped_wake = true;
         }
      }
      let replaced = match bridge::dispatched(&payload) {
         Action::Drop => return JNI_TRUE,
         Action::Pass => stripped_wake.then_some(payload),
         Action::Replace(rest) => Some(rest),
      };
      let Some(replaced) = replaced else {
         return original(env, class, handle, frame);
      };
      let Some((array, _)) = new_bytes(env, &replaced) else {
         return original(env, class, handle, frame);
      };
      let handled = original(env, class, handle, array);
      jni!(env, DeleteLocalRef, array);
      handled
   }
}

unsafe fn bind_natives(env: *mut JNIEnv, guest_host: jobject) {
   if NATIVES_BOUND.swap(true, Ordering::AcqRel) {
      return;
   }

   let original = unsafe {
      let handle = libc::dlopen(
         c"liblibdiscord_wasm_host.so".as_ptr(),
         libc::RTLD_NOW | libc::RTLD_NOLOAD,
      );
      if handle.is_null() {
         None
      } else {
         WASM_RUNTIMES.into_iter().find_map(|(class, export)| {
            let symbol = libc::dlsym(handle, export.as_ptr());
            (!symbol.is_null())
               .then(|| (class, std::mem::transmute::<*mut c_void, DispatchFn>(symbol)))
         })
      }
   };
   let Some((wasm_runtime, original)) = original else {
      log::warn!("bridge: nativeDispatch symbol not found");
      return;
   };
   if ORIGINAL_DISPATCH.set(original).is_err() {
      return;
   }

   unsafe {
      let Some(runtime) = load_class(env, guest_host, wasm_runtime) else {
         log::warn!("bridge: WasmRuntime class not found");
         return;
      };
      let entry = JNINativeMethod {
         name:      c"nativeDispatch".as_ptr().cast_mut(),
         signature: signature!((long, [byte]) -> boolean).as_ptr().cast_mut(),
         fnPtr:     (native_dispatch as *const ()).cast_mut().cast(),
      };
      if jni!(env, RegisterNatives, runtime, &raw const entry, 1) != JNI_OK {
         clear_exception(env);
         log::warn!("bridge: RegisterNatives failed for nativeDispatch");
         return;
      }
   }
   log::info!("bridge: nativeDispatch re-bound");
}

pub unsafe fn app_class(env: *mut JNIEnv, class: Class) -> Option<jclass> {
   let anchor = guest_host();
   (!anchor.is_null())
      .then(|| unsafe { load_class(env, anchor, class) })
      .flatten()
}

unsafe fn load_class(env: *mut JNIEnv, anchor: jobject, class: Class) -> Option<jclass> {
   unsafe {
      let anchor_class = jni!(env, GetObjectClass, anchor);
      let class_class = CLASS.find(env).ok()?;
      let get_loader = jni!(
         env,
         GetMethodID,
         class_class,
         c"getClassLoader".as_ptr(),
         signature!(() -> CLASS_LOADER).as_ptr(),
      );
      if get_loader.is_null() {
         clear_exception(env);
         return None;
      }
      let loader = jni!(
         env,
         CallObjectMethodA,
         anchor_class,
         get_loader,
         ptr::null()
      );
      if loader.is_null() {
         clear_exception(env);
         return None;
      }
      let loader_class = CLASS_LOADER.find(env).ok()?;
      let load = jni!(
         env,
         GetMethodID,
         loader_class,
         c"loadClass".as_ptr(),
         signature!((STRING) -> CLASS).as_ptr(),
      );
      let class_name = jni!(env, NewStringUTF, class.dotted().as_ptr());
      if load.is_null() || class_name.is_null() {
         clear_exception(env);
         return None;
      }
      let found = jni!(
         env,
         CallObjectMethodA,
         loader,
         load,
         [jvalue { l: class_name }].as_ptr()
      );
      (!clear_exception(env) && !found.is_null()).then_some(found)
   }
}
