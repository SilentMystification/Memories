//! Android. Photos are read as files, for which one permission is enough.

use jni::objects::{JObject, JObjectArray, JString, JValue};
use jni::{jni_sig, jni_str, Env, JavaVM};
use memories_engine::Album;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::platform::android::activity::AndroidApp;
use winit::window::{Window, WindowAttributes};

pub const ONE_WINDOW: bool = true;

/// Android's own would need Java code. The program draws one instead.
pub const HAS_DIALOGS: bool = false;

/// The storage of the device, and of the memory cards in it.
pub fn storage() -> Vec<PathBuf> {
    let mut places = vec![PathBuf::from("/storage/emulated/0")];
    places.extend(cards());
    places
}

/// An app may not look into `/storage` itself. Android tells of the cards by the
/// folder that each has for this app.
fn cards() -> Vec<PathBuf> {
    let found = with_activity(|env, activity| {
        let none = JObject::null();
        let folders = env
            .call_method(
                activity,
                jni_str!("getExternalFilesDirs"),
                jni_sig!("(Ljava/lang/String;)[Ljava/io/File;"),
                &[JValue::Object(&none)],
            )?
            .l()?;
        let folders = env.cast_local::<JObjectArray<JObject>>(folders)?;
        let mut paths = Vec::new();
        for i in 0..folders.len(env)? {
            let folder = folders.get_element(env, i)?;
            // One that is being taken out.
            if folder.is_null() {
                continue;
            }
            let path = env
                .call_method(
                    &folder,
                    jni_str!("getAbsolutePath"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            paths.push(env.cast_local::<JString>(path)?.try_to_string(env)?);
        }
        Ok(paths)
    });
    let roots = found.unwrap_or_default().into_iter().filter_map(|path| {
        let (root, _) = path.split_once("/Android/")?;
        (!root.starts_with("/storage/emulated/")).then(|| PathBuf::from(root))
    });
    roots.collect()
}

static APP: OnceLock<AndroidApp> = OnceLock::new();

/// Called by the system on a thread of its own.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let data_dir = app.internal_data_path();
    let log = data_dir.as_ref().map(|dir| dir.join(memories_log::FILE));
    memories_log::init(log);
    // The process can outlive the activity and start another one.
    if APP.set(app).is_err() {
        std::process::exit(0);
    }
    let result = match data_dir {
        Some(dir) => {
            let library = crate::window::Library {
                folder: dir.join("library"),
                missing: false,
                // No second program can open it: the system gives it to this one only.
                busy: false,
                held: None,
                usual: None,
            };
            crate::window::run(library, Vec::new(), Vec::new(), true)
        }
        None => Err("no place to keep the library".into()),
    };
    if let Err(message) = result {
        // Also without a log, or nobody would know why.
        memories_log::last_words(&message);
    }
    // Whatever static data there is, a new start should not see it.
    std::process::exit(0);
}

pub fn app() -> Option<&'static AndroidApp> {
    APP.get()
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
    // The bars of the system and the camera lie over the window, which the
    // content rectangle does not tell on newer versions.
    let (bars, content) = (system_bars(), content_insets(window));
    std::array::from_fn(|side| bars[side].max(content[side]))
}

fn system_bars() -> [f32; 4] {
    // `WindowInsets.Type` came with Android 11. Older ones keep the window clear.
    if AndroidApp::sdk_version() < 30 {
        return [0.0; 4];
    }
    let found = with_activity(|env, activity| {
        let window = env
            .call_method(
                activity,
                jni_str!("getWindow"),
                jni_sig!("()Landroid/view/Window;"),
                &[],
            )?
            .l()?;
        let view = env
            .call_method(
                &window,
                jni_str!("getDecorView"),
                jni_sig!("()Landroid/view/View;"),
                &[],
            )?
            .l()?;
        let all = env
            .call_method(
                &view,
                jni_str!("getRootWindowInsets"),
                jni_sig!("()Landroid/view/WindowInsets;"),
                &[],
            )?
            .l()?;
        // Not before the window is on the screen.
        if all.is_null() {
            return Ok([0.0; 4]);
        }
        let types = jni_str!("android/view/WindowInsets$Type");
        let bars = env
            .call_static_method(types, jni_str!("systemBars"), jni_sig!("()I"), &[])?
            .i()?;
        let cutout = env
            .call_static_method(types, jni_str!("displayCutout"), jni_sig!("()I"), &[])?
            .i()?;
        let insets = env
            .call_method(
                &all,
                jni_str!("getInsets"),
                jni_sig!("(I)Landroid/graphics/Insets;"),
                &[JValue::Int(bars | cutout)],
            )?
            .l()?;
        let mut sides = [0.0; 4];
        let names = [
            jni_str!("left"),
            jni_str!("top"),
            jni_str!("right"),
            jni_str!("bottom"),
        ];
        for (side, name) in sides.iter_mut().zip(names) {
            *side = env.get_field(&insets, name, jni_sig!("I"))?.i()? as f32;
        }
        Ok(sides)
    });
    found.unwrap_or_default()
}

fn content_insets(window: &Window) -> [f32; 4] {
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

/// Other apps cannot be asked yet.
pub fn open_file(_: &std::path::Path) {}

/// The menu does not offer it here.
pub fn show_file(_: &std::path::Path) {}

pub fn copy(text: String) -> Result<(), String> {
    let copied = with_activity(|env, activity| {
        let service: JString = env.new_string("clipboard")?;
        let clipboard = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&service)],
            )?
            .l()?;
        let text: JString = env.new_string(&text)?;
        let clip = env
            .call_static_method(
                jni_str!("android/content/ClipData"),
                jni_str!("newPlainText"),
                jni_sig!(
                    "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;"
                ),
                &[JValue::Object(&text), JValue::Object(&text)],
            )?
            .l()?;
        env.call_method(
            &clipboard,
            jni_str!("setPrimaryClip"),
            jni_sig!("(Landroid/content/ClipData;)V"),
            &[JValue::Object(&clip)],
        )?;
        Ok(())
    });
    copied.ok_or_else(|| "Android refused".into())
}

pub fn copy_files(_: &[std::path::PathBuf]) -> Result<(), String> {
    Err("not on this device".into())
}

/// Nothing is copied on phones.
pub fn usual_library() -> PathBuf {
    PathBuf::new()
}

pub fn pick_folder(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

pub fn pick_files(_: &Window, _: impl Fn(PathBuf) + Send + 'static) {}

pub fn pick_lightroom(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

pub fn pick_backup(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

/// Where cameras and other apps put pictures.
pub fn photo_folders() -> Vec<PathBuf> {
    let places = storage().into_iter();
    let folders = places.flat_map(|place| ["DCIM", "Pictures"].map(|name| place.join(name)));
    folders.filter(|folder| folder.is_dir()).collect()
}

pub fn ask_for_photos(_: impl Fn() + Send + 'static) -> bool {
    let allowed = may_read_photos();
    // Videos have a permission of their own, which is asked for together with it.
    let videos = AndroidApp::sdk_version() < 33 || granted(VIDEOS);
    if !allowed || !videos {
        with_activity(|env, activity| {
            let first = env.new_string(permission())?;
            let count = if AndroidApp::sdk_version() >= 33 {
                2
            } else {
                1
            };
            let list = env.new_object_array(count, jni_str!("java/lang/String"), &first)?;
            if count == 2 {
                let second = env.new_string(VIDEOS)?;
                list.set_element(env, 1, &second)?;
            }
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
    granted(permission())
}

const VIDEOS: &str = "android.permission.READ_MEDIA_VIDEO";

fn granted(permission: &str) -> bool {
    let granted = with_activity(|env, activity| {
        let name: JString = env.new_string(permission)?;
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
        .map_err(|error: jni::errors::Error| memories_log::error!("{error}"))
        .ok()
}

/// Photos that are not files.
pub fn album() -> Option<Arc<dyn Album>> {
    None
}

/// Call before looking for a GPU.
pub fn prepare_gpu() {}

/// The app is in front then, and Android keeps the screen on only for a while.
pub fn keep_awake(_: bool) {}
