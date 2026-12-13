use std::{
   ffi::{
      CStr,
      CString,
   },
   fs,
   path::{
      Path,
      PathBuf,
   },
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use jni_sys::{
   JNIEnv,
   jclass,
   jmethodID,
   jobject,
   jvalue,
};
use patcher::FontResolver;
use sha2::{
   Digest,
   Sha256,
};

use crate::{
   host::{
      Map,
      base_apk,
   },
   install::application,
   jvm::{
      CLASS,
      CLASS_LOADER,
      Class,
      STRING,
      class,
      clear_exception,
      env,
      jni,
      method,
      new_bytes,
      read_string,
      signature,
      static_method,
   },
   picker::pick_file,
};

const TYPEFACE: Class = class!(android::graphics::Typeface);
const BUILDER: Class = class!(android::graphics::Typeface.Builder);
const CONCURRENT_MAP: Class = class!(java::util::concurrent::ConcurrentHashMap);
const OBJECT: Class = class!(java::lang::Object);
const MAX_BYTES: usize = 16 << 20;
const CACHE_TYPE: &CStr = c"Ljava/util/concurrent/ConcurrentHashMap;";

static IO: Mutex<()> = Mutex::new(());
static RESOLVER: OnceLock<FontResolver> = OnceLock::new();

fn path(owner: &str) -> Result<PathBuf, String> {
   let home = &phoenix_runtime::state()
      .ok_or("Phoenix has not started")?
      .home;
   let file = phoenix_runtime::hex(&Sha256::digest(owner));
   Ok(home.join("fonts").join(format!("{file}.ttf")))
}

fn resolver() -> Result<&'static FontResolver, String> {
   if let Some(resolver) = RESOLVER.get() {
      return Ok(resolver);
   }
   let apk = base_apk().map_err(|err| err.to_string())?;
   let apk = Map::open(&apk).map_err(|err| err.to_string())?;
   let resolver = patcher::font_resolver(apk.bytes()).map_err(|err| err.to_string())?;
   let _ = RESOLVER.set(resolver.ok_or("This Discord build cannot import fonts")?);
   RESOLVER
      .get()
      .ok_or_else(|| "The Android font resolver is unavailable".to_owned())
}

pub fn import(owner: &str) -> Result<bool, String> {
   resolver()?;
   let Some((name, bytes)) = pick_file()? else {
      return Ok(false);
   };
   let extension = Path::new(&name)
      .extension()
      .and_then(|value| value.to_str());
   if !extension
      .is_some_and(|kind| kind.eq_ignore_ascii_case("ttf") || kind.eq_ignore_ascii_case("otf"))
      || !matches!(bytes.get(..4), Some(b"\0\x01\0\0" | b"OTTO"))
      || bytes.len() > MAX_BYTES
   {
      return Err("Choose a TTF or OTF font of at most 16 MiB".into());
   }
   let _lock = IO.lock().unwrap_or_else(PoisonError::into_inner);
   let path = path(owner)?;
   let temporary = path.with_extension("pending");
   let directory = path
      .parent()
      .ok_or("The private font directory is unavailable")?;
   fs::create_dir_all(directory).map_err(|err| err.to_string())?;
   let result = (|| {
      fs::write(&temporary, bytes).map_err(|err| err.to_string())?;
      java(|env| {
         unsafe { make_typeface(env, &temporary) }?;
         Ok(())
      })?;
      fs::rename(&temporary, path).map_err(|err| err.to_string())?;
      Ok(true)
   })();
   if result.is_err() {
      let _ = fs::remove_file(temporary);
   }
   result
}

#[derive(Clone, Copy)]
pub enum Face {
   System,
   Imported,
}

const WEIGHTS: [(&str, i32); 5] = [
   ("Normal", 400),
   ("Medium", 500),
   ("Semibold", 600),
   ("Bold", 700),
   ("ExtraBold", 800),
];

pub fn apply(owner: &str, face: Face) -> Result<(), String> {
   let resolver = resolver()?;
   let _lock = IO.lock().unwrap_or_else(PoisonError::into_inner);
   let imported = match face {
      Face::System => None,
      Face::Imported => {
         let path = path(owner)?;
         let bytes = fs::read(&path).map_err(|_| "Import a font first".to_owned())?;
         if bytes.len() > MAX_BYTES {
            return Err("The imported font is too large".into());
         }
         Some((path, bytes))
      },
   };
   java(|env| {
      unsafe {
         replace_ui_face(
            env,
            resolver,
            imported
               .as_ref()
               .map(|(path, bytes)| (path.as_path(), bytes.as_slice())),
         )
      }
   })
}

fn java<T>(run: impl FnOnce(*mut JNIEnv) -> Result<T, String>) -> Result<T, String> {
   let env = env().ok_or("The Android VM is unavailable")?;
   unsafe {
      if jni!(env, PushLocalFrame, 96) != 0 {
         clear_exception(env);
         return Err("The Android VM could not allocate a local frame".into());
      }
      let result = run(env);
      clear_exception(env);
      jni!(env, PopLocalFrame, ptr::null_mut());
      result
   }
}

unsafe fn make_typeface(env: *mut JNIEnv, path: &Path) -> Result<jobject, String> {
   let path = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|err| err.to_string())?;
   unsafe {
      let builder_class = BUILDER.find(env)?;
      let new = method(env, builder_class, c"<init>", signature!((STRING) -> void))?;
      let filename = checked(
         env,
         jni!(env, NewStringUTF, path.as_ptr()),
         "Invalid font path",
      )?;
      let builder = checked(
         env,
         jni!(
            env,
            NewObjectA,
            builder_class,
            new,
            [jvalue { l: filename }].as_ptr()
         ),
         "Could not open the font",
      )?;
      let build = method(env, builder_class, c"build", signature!(() -> TYPEFACE))?;
      checked(
         env,
         jni!(env, CallObjectMethodA, builder, build, ptr::null()),
         "Android could not read that font",
      )
   }
}

unsafe fn renderer_class(env: *mut JNIEnv, name: &str) -> Result<jclass, String> {
   let name = CString::new(name).map_err(|err| err.to_string())?;
   unsafe {
      let app = application(env)?;
      let app_class = jni!(env, GetObjectClass, app);
      let get_loader = method(
         env,
         app_class,
         c"getClassLoader",
         signature!(() -> CLASS_LOADER),
      )?;
      let loader = checked(
         env,
         jni!(env, CallObjectMethodA, app, get_loader, ptr::null()),
         "Could not find Discord's class loader",
      )?;
      let loader_class = CLASS_LOADER.find(env)?;
      let load = method(
         env,
         loader_class,
         c"loadClass",
         signature!((STRING) -> CLASS),
      )?;
      let name = checked(
         env,
         jni!(env, NewStringUTF, name.as_ptr()),
         "Invalid font class name",
      )?;
      checked(
         env,
         jni!(
            env,
            CallObjectMethodA,
            loader,
            load,
            [jvalue { l: name }].as_ptr()
         ),
         "Could not open Discord's font resolver",
      )
   }
}

unsafe fn replace_ui_face(
   env: *mut JNIEnv,
   resolver: &FontResolver,
   imported: Option<(&Path, &[u8])>,
) -> Result<(), String> {
   unsafe {
      let class = renderer_class(env, &resolver.class)?;
      check_keys(env, class, &resolver.lookup)?;
      let cache = static_object(env, class, &resolver.cache, "No typeface cache")?;
      let bytes_cache = static_object(env, class, &resolver.bytes_cache, "No font data cache")?;
      let put = method(
         env,
         CONCURRENT_MAP.find(env)?,
         c"put",
         signature!((OBJECT, OBJECT) -> OBJECT),
      )?;
      let face_class = TYPEFACE.find(env)?;
      let (base, data) = if let Some((path, bytes)) = imported {
         let (data, _) = new_bytes(env, bytes).ok_or("Could not store the font data")?;
         (make_typeface(env, path)?, Some(data))
      } else {
         let default = jni!(
            env,
            GetStaticFieldID,
            face_class,
            c"DEFAULT".as_ptr(),
            c"Landroid/graphics/Typeface;".as_ptr()
         );
         let default = checked(env, default, "No Android default face")?;
         let face = jni!(env, GetStaticObjectField, face_class, default);
         (checked(env, face, "No Android default face")?, None)
      };
      let create = static_method(
         env,
         face_class,
         c"create",
         signature!((TYPEFACE, int, boolean) -> TYPEFACE),
      )?;
      for (name, weight) in WEIGHTS {
         for italic in [false, true] {
            let key = CString::new(format!(
               "ggsans-{name}{}",
               if italic { "Italic" } else { "" }
            ))
            .map_err(|err| err.to_string())?;
            let key = checked(
               env,
               jni!(env, NewStringUTF, key.as_ptr()),
               "Invalid font key",
            )?;
            let face = checked(
               env,
               jni!(
                  env,
                  CallStaticObjectMethodA,
                  face_class,
                  create,
                  [jvalue { l: base }, jvalue { i: weight }, jvalue {
                     z: italic,
                  }]
                  .as_ptr()
               ),
               "Could not create the font style",
            )?;
            insert(env, cache, put, key, face)?;
            if let Some(data) = data {
               insert(env, bytes_cache, put, key, data)?;
            }
            jni!(env, DeleteLocalRef, key);
            jni!(env, DeleteLocalRef, face);
         }
      }
      Ok(())
   }
}

unsafe fn check_keys(env: *mut JNIEnv, class: jclass, lookup: &str) -> Result<(), String> {
   let lookup = CString::new(lookup).map_err(|err| err.to_string())?;
   unsafe {
      let lookup = static_method(env, class, &lookup, signature!((int, STRING) -> STRING))?;
      let family = checked(
         env,
         jni!(env, NewStringUTF, c"gg sans".as_ptr()),
         "Invalid font name",
      )?;
      let key = jni!(
         env,
         CallStaticObjectMethodA,
         class,
         lookup,
         [jvalue { i: 400 }, jvalue { l: family }].as_ptr()
      );
      let key = checked(env, key, "Discord's font lookup failed")?;
      if read_string(env, key).as_deref() != Some("ggsans-Normal") {
         return Err("This Discord build names its fonts differently".into());
      }
      Ok(())
   }
}

unsafe fn insert(
   env: *mut JNIEnv,
   map: jobject,
   put: jmethodID,
   key: jobject,
   value: jobject,
) -> Result<(), String> {
   unsafe {
      let previous = jni!(
         env,
         CallObjectMethodA,
         map,
         put,
         [jvalue { l: key }, jvalue { l: value }].as_ptr()
      );
      if clear_exception(env) {
         return Err("Could not update Discord's font cache".into());
      }
      if !previous.is_null() {
         jni!(env, DeleteLocalRef, previous);
      }
      Ok(())
   }
}

unsafe fn static_object(
   env: *mut JNIEnv,
   class: jclass,
   name: &str,
   missing: &str,
) -> Result<jobject, String> {
   unsafe {
      let field = field(env, class, name, CACHE_TYPE)?;
      checked(env, jni!(env, GetStaticObjectField, class, field), missing)
   }
}

unsafe fn field(
   env: *mut JNIEnv,
   class: jclass,
   name: &str,
   descriptor: &CStr,
) -> Result<jni_sys::jfieldID, String> {
   let name = CString::new(name).map_err(|err| err.to_string())?;
   let field = unsafe {
      jni!(
         env,
         GetStaticFieldID,
         class,
         name.as_ptr(),
         descriptor.as_ptr()
      )
   };
   unsafe { checked(env, field, "Discord's font cache has changed") }
}

unsafe fn checked<T>(env: *mut JNIEnv, result: *mut T, error: &str) -> Result<*mut T, String> {
   if unsafe { clear_exception(env) } || result.is_null() {
      return Err(error.into());
   }
   Ok(result)
}
