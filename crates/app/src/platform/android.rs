//! Android. Photos are read as files, for which one permission is enough.

use jni::objects::{JObject, JString, JValue};
use jni::{jni_sig, jni_str, Env, JavaVM};
use memories_engine::Album;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::platform::android::activity::AndroidApp;
use winit::window::{Window, WindowAttributes};

pub const ONE_WINDOW: bool = true;

static APP: OnceLock<AndroidApp> = OnceLock::new();

/// Called by the system on a thread of its own.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    std::panic::set_hook(Box::new(|info| log(&info.to_string())));
    let data_dir = app.internal_data_path();
    // The process can outlive the activity and start another one.
    if APP.set(app).is_err() {
        std::process::exit(0);
    }
    let result = match data_dir {
        Some(dir) => crate::window::run(dir.join("library"), Vec::new(), Vec::new(), true),
        None => Err("no place to keep the library".into()),
    };
    if let Err(message) = result {
        log(&message);
    }
    // Whatever static data there is, a new start should not see it.
    std::process::exit(0);
}

pub fn app() -> Option<&'static AndroidApp> {
    APP.get()
}

/// Shown by `adb logcat -s Memories`.
pub fn log(message: &str) {
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(
            priority: i32,
            tag: *const std::ffi::c_char,
            text: *const std::ffi::c_char,
        ) -> i32;
    }
    const ERROR: i32 = 6;
    let text = message.replace('\0', " ");
    if let Ok(text) = std::ffi::CString::new(text) {
        // SAFETY: both are strings that end with zero and outlive the call.
        unsafe { __android_log_write(ERROR, c"Memories".as_ptr(), text.as_ptr()) };
    }
}

pub fn window_attributes(_: Option<LogicalSize<f64>>) -> WindowAttributes {
    Window::default_attributes()
}

pub fn drawable_size(window: &Window) -> PhysicalSize<u32> {
    window.inner_size()
}

/// A window is always all of the screen here.
pub fn off_screen(_: &Window) -> [f32; 4] {
    [0.0; 4]
}

pub fn insets(window: &Window) -> [f32; 4] {
    let Some(app) = app() else { return [0.0; 4] };
    let (all, inside) = (window.inner_size(), app.content_rect());
    if inside.right <= inside.left || inside.bottom <= inside.top {
        return [0.0; 4];
    }
    [
        inside.left,
        inside.top,
        all.width as i32 - inside.right,
        all.height as i32 - inside.bottom,
    ]
    .map(|side| side.max(0) as f32)
}

/// Nothing is copied on phones.
pub fn usual_library() -> PathBuf {
    PathBuf::new()
}

pub fn pick_folder(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

pub fn pick_lightroom(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

/// Where cameras and other apps put pictures.
pub fn photo_folders() -> Vec<PathBuf> {
    ["DCIM", "Pictures"]
        .map(|name| PathBuf::from("/storage/emulated/0").join(name))
        .into_iter()
        .filter(|folder| folder.is_dir())
        .collect()
}

pub fn ask_for_photos(_: impl Fn() + Send + 'static) -> bool {
    let allowed = may_read_photos();
    if !allowed {
        with_activity(|env, activity| {
            let names = [permission()];
            let first = env.new_string(names[0])?;
            let list = env.new_object_array(1, jni_str!("java/lang/String"), &first)?;
            let arguments = [JValue::Object(&list), JValue::Int(1)];
            env.call_method(
                activity,
                jni_str!("requestPermissions"),
                jni_sig!("([Ljava/lang/String;I)V"),
                &arguments,
            )?;
            Ok(())
        });
    }
    allowed
}

pub fn may_read_photos() -> bool {
    let granted = with_activity(|env, activity| {
        let name: JString = env.new_string(permission())?;
        let result = env.call_method(
            activity,
            jni_str!("checkSelfPermission"),
            jni_sig!("(Ljava/lang/String;)I"),
            &[JValue::Object(&name)],
        )?;
        // PackageManager.PERMISSION_GRANTED
        Ok(result.i()? == 0)
    });
    granted.unwrap_or(false)
}

fn permission() -> &'static str {
    if AndroidApp::sdk_version() >= 33 {
        "android.permission.READ_MEDIA_IMAGES"
    } else {
        "android.permission.READ_EXTERNAL_STORAGE"
    }
}

/// `None` if there is no activity, or if Java threw an exception.
fn with_activity<T>(
    run: impl FnOnce(&mut Env, &JObject) -> Result<T, jni::errors::Error>,
) -> Option<T> {
    let app = app()?;
    // SAFETY: the pointer is that of the only Java machine of this process.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let result = vm.attach_current_thread(|env| {
        let activity = app.activity_as_ptr() as jni::sys::jobject;
        // SAFETY: a global reference, valid while `app` exists. The cast does
        // not take it over.
        let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
        run(env, &activity)
    });
    result
        .map_err(|error: jni::errors::Error| log(&error.to_string()))
        .ok()
}

/// Photos that are not files.
pub fn album() -> Option<Arc<dyn Album>> {
    None
}

/// Call before looking for a GPU.
pub fn prepare_gpu() {}
