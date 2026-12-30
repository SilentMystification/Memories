//! Android. Photos are read as files, for which one permission is enough, except on cards.

use jni::objects::{JObject, JObjectArray, JString, JValue};
use jni::{jni_sig, jni_str, Env, JavaVM};
use memories_engine::Album;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::sync::OnceLock;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::platform::android::activity::{AndroidApp, WindowManagerFlags};
use winit::window::{Window, WindowAttributes};

pub const ONE_WINDOW: bool = true;

/// Android's own would need Java code. The program draws one instead.
pub const HAS_DIALOGS: bool = false;

const DEVICE: &str = "/storage/emulated/0";

/// The storage of the device, and of all memory cards, also those in a reader.
pub fn storage() -> Vec<PathBuf> {
    let mut places = vec![PathBuf::from(DEVICE)];
    for card in cards().into_iter().chain(connected()) {
        if !places.contains(&card) {
            places.push(card);
        }
    }
    places
}

/// Opens the page of the system where the user allows access to all files, if there is a card
/// that needs it. Once, so that everything else can be used without.
pub fn ask_for_cards() -> bool {
    static ASKED: AtomicBool = AtomicBool::new(false);
    // Before Android 11 there is no such thing, and cards are read like photos.
    if AndroidApp::sdk_version() < 30 || sees_all_files() || connected().is_empty() {
        return false;
    }
    if ASKED.swap(true, Relaxed) {
        return false;
    }
    let page = "android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION";
    start_activity(page, "package:app.memories")
}

/// Asks the system for a program that does this with that address.
fn start_activity(action: &str, address: &str) -> bool {
    let opened = with_activity(|env, activity| {
        let address: JString = env.new_string(address)?;
        let address = env
            .call_static_method(
                jni_str!("android/net/Uri"),
                jni_str!("parse"),
                jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&address)],
            )?
            .l()?;
        let action: JString = env.new_string(action)?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
            &[JValue::Object(&action), JValue::Object(&address)],
        )?;
        env.call_method(
            activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    });
    opened.is_some()
}

fn sees_all_files() -> bool {
    let sees = with_activity(|env, _| {
        env.call_static_method(
            jni_str!("android/os/Environment"),
            jni_str!("isExternalStorageManager"),
            jni_sig!("()Z"),
            &[],
        )?
        .z()
    });
    sees.unwrap_or(false)
}

/// All cards and drives that are connected, also in a reader at the USB port, for which
/// [`cards`] has nothing. Only from Android 11 on.
fn connected() -> Vec<PathBuf> {
    if AndroidApp::sdk_version() < 30 {
        return Vec::new();
    }
    let found = with_activity(|env, activity| {
        let service: JString = env.new_string("storage")?;
        let manager = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&service)],
            )?
            .l()?;
        let volumes = env
            .call_method(
                &manager,
                jni_str!("getStorageVolumes"),
                jni_sig!("()Ljava/util/List;"),
                &[],
            )?
            .l()?;
        let count = env
            .call_method(&volumes, jni_str!("size"), jni_sig!("()I"), &[])?
            .i()?;
        let mut found = Vec::new();
        for i in 0..count {
            let volume = env
                .call_method(
                    &volumes,
                    jni_str!("get"),
                    jni_sig!("(I)Ljava/lang/Object;"),
                    &[JValue::Int(i)],
                )?
                .l()?;
            // That of the device.
            if env
                .call_method(&volume, jni_str!("isPrimary"), jni_sig!("()Z"), &[])?
                .z()?
            {
                continue;
            }
            let state = env
                .call_method(
                    &volume,
                    jni_str!("getState"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            let state = env.cast_local::<JString>(state)?.try_to_string(env)?;
            if !state.starts_with("mounted") {
                continue;
            }
            let id = env
                .call_method(
                    &volume,
                    jni_str!("getUuid"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            let id = match id.is_null() {
                true => None,
                false => Some(env.cast_local::<JString>(id)?.try_to_string(env)?),
            };
            let folder = env
                .call_method(
                    &volume,
                    jni_str!("getDirectory"),
                    jni_sig!("()Ljava/io/File;"),
                    &[],
                )?
                .l()?;
            let folder = match folder.is_null() {
                true => None,
                false => {
                    let path = env
                        .call_method(
                            &folder,
                            jni_str!("getAbsolutePath"),
                            jni_sig!("()Ljava/lang/String;"),
                            &[],
                        )?
                        .l()?;
                    Some(env.cast_local::<JString>(path)?.try_to_string(env)?)
                }
            };
            found.push((folder, id));
        }
        Ok(found)
    });
    let all = found.unwrap_or_default().into_iter();
    all.filter_map(|(folder, id)| card_folder(folder, id))
        .collect()
}

/// Where a card can be read. Android has a folder for each at one of these places, and does not
/// always tell which one. If none can be read now, the likeliest.
fn card_folder(told: Option<String>, id: Option<String>) -> Option<PathBuf> {
    let told = told.filter(|path| path != "/dev/null");
    let usual = id.iter().flat_map(|id| {
        ["/storage", "/mnt/media_rw"].map(|place| PathBuf::from(place).join(id.as_str()))
    });
    let places: Vec<PathBuf> = told.map(PathBuf::from).into_iter().chain(usual).collect();
    let readable = places.iter().find(|place| std::fs::read_dir(place).is_ok());
    readable.or(places.first()).cloned()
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
    clear_up_package();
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

/// In the browser, which also downloads files.
pub fn open_page(address: &str) {
    if !start_activity("android.intent.action.VIEW", address) {
        memories_log::warn!("no program opens pages");
    }
}

/// Where a new version is downloaded to.
pub fn package() -> Option<PathBuf> {
    Some(app()?.internal_data_path()?.join("update.apk"))
}

/// Has the address of the package that the system was given, to take it away again.
fn package_note() -> Option<PathBuf> {
    Some(package()?.with_extension("address"))
}

/// Lets the system install what is at [`package`]. It asks the user, and ends this program.
/// Copying takes a moment, so not on the thread of the window.
pub fn install_package() {
    std::thread::spawn(|| {
        // Before Android 10 a program without Java code has no way to hand a file over.
        let handed = AndroidApp::sdk_version() >= 29 && hand_over().is_some();
        if !handed {
            memories_log::warn!("the new version cannot be handed to Android");
            open_page("https://github.com/SilentMystification/Memories/releases");
        }
    });
}

/// Puts the package among the downloads, where the system can read it, and opens it there.
fn hand_over() -> Option<()> {
    use std::os::fd::FromRawFd;
    forget_package();
    const KIND: &str = "application/vnd.android.package-archive";
    let (address, file) = with_activity(|env, activity| {
        let resolver = resolver(env, activity)?;
        let values = env.new_object(
            jni_str!("android/content/ContentValues"),
            jni_sig!("()V"),
            &[],
        )?;
        for (name, value) in [
            ("_display_name", "Memories update.apk"),
            ("mime_type", KIND),
        ] {
            let (name, value): (JString, JString) = (env.new_string(name)?, env.new_string(value)?);
            env.call_method(
                &values,
                jni_str!("put"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
                &[JValue::Object(&name), JValue::Object(&value)],
            )?;
        }
        let downloads = parse_address(env, "content://media/external/downloads")?;
        let address = env
            .call_method(
                &resolver,
                jni_str!("insert"),
                jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;"),
                &[JValue::Object(&downloads), JValue::Object(&values)],
            )?
            .l()?;
        if address.is_null() {
            return Ok(None);
        }
        let mode: JString = env.new_string("w")?;
        let file = env
            .call_method(
                &resolver,
                jni_str!("openFileDescriptor"),
                jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;"),
                &[JValue::Object(&address), JValue::Object(&mode)],
            )?
            .l()?;
        if file.is_null() {
            return Ok(None);
        }
        let file = env
            .call_method(&file, jni_str!("detachFd"), jni_sig!("()I"), &[])?
            .i()?;
        let text = env
            .call_method(
                &address,
                jni_str!("toString"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        let text = env.cast_local::<JString>(text)?.try_to_string(env)?;
        Ok(Some((text, file)))
    })??;
    let copied = || -> std::io::Result<()> {
        // SAFETY: the system has just given it away, and nobody else closes it.
        let mut to = unsafe { std::fs::File::from_raw_fd(file) };
        let none = || std::io::Error::other("no folder");
        std::fs::write(package_note().ok_or_else(none)?, &address)?;
        let mut from = std::fs::File::open(package().ok_or_else(none)?)?;
        std::io::copy(&mut from, &mut to)?;
        to.sync_all()
    };
    if let Err(error) = copied() {
        memories_log::error!("the new version cannot be copied: {error}");
        return None;
    }
    with_activity(|env, activity| {
        let address = parse_address(env, &address)?;
        let action: JString = env.new_string("android.intent.action.VIEW")?;
        let kind: JString = env.new_string(KIND)?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&action)],
        )?;
        env.call_method(
            &intent,
            jni_str!("setDataAndType"),
            jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&address), JValue::Object(&kind)],
        )?;
        // FLAG_GRANT_READ_URI_PERMISSION: whoever installs it may read this one file.
        env.call_method(
            &intent,
            jni_str!("addFlags"),
            jni_sig!("(I)Landroid/content/Intent;"),
            &[JValue::Int(1)],
        )?;
        env.call_method(
            activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })
}

/// Takes away the package that was handed over, which is only needed until it is installed.
/// Nothing but that: its address is that of a file which this program has made.
fn forget_package() {
    let Some(note) = package_note() else { return };
    let Ok(address) = std::fs::read_to_string(&note) else {
        return;
    };
    let _ = std::fs::remove_file(&note);
    with_activity(|env, activity| {
        let resolver = resolver(env, activity)?;
        let address = parse_address(env, &address)?;
        let none = JObject::null();
        env.call_method(
            &resolver,
            jni_str!("delete"),
            jni_sig!("(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I"),
            &[
                JValue::Object(&address),
                JValue::Object(&none),
                JValue::Object(&none),
            ],
        )?;
        Ok(())
    });
}

/// At the start: what the last update has left.
fn clear_up_package() {
    std::thread::spawn(|| {
        forget_package();
        if let Some(file) = package() {
            let _ = std::fs::remove_file(file);
        }
    });
}

fn resolver<'a>(env: &mut Env<'a>, activity: &JObject) -> Result<JObject<'a>, jni::errors::Error> {
    env.call_method(
        activity,
        jni_str!("getContentResolver"),
        jni_sig!("()Landroid/content/ContentResolver;"),
        &[],
    )?
    .l()
}

fn parse_address<'a>(env: &mut Env<'a>, address: &str) -> Result<JObject<'a>, jni::errors::Error> {
    let address: JString = env.new_string(address)?;
    env.call_static_method(
        jni_str!("android/net/Uri"),
        jni_str!("parse"),
        jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
        &[JValue::Object(&address)],
    )?
    .l()
}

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

/// The text that was copied last, here or in another app.
pub fn paste() -> Result<String, String> {
    let pasted = with_activity(|env, activity| {
        let service: JString = env.new_string("clipboard")?;
        let clipboard = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&service)],
            )?
            .l()?;
        let clip = env
            .call_method(
                &clipboard,
                jni_str!("getPrimaryClip"),
                jni_sig!("()Landroid/content/ClipData;"),
                &[],
            )?
            .l()?;
        if clip.is_null() {
            return Ok(String::new());
        }
        let item = env
            .call_method(
                &clip,
                jni_str!("getItemAt"),
                jni_sig!("(I)Landroid/content/ClipData$Item;"),
                &[JValue::Int(0)],
            )?
            .l()?;
        let text = env
            .call_method(
                &item,
                jni_str!("coerceToText"),
                jni_sig!("(Landroid/content/Context;)Ljava/lang/CharSequence;"),
                &[JValue::Object(activity)],
            )?
            .l()?;
        if text.is_null() {
            return Ok(String::new());
        }
        let text = env
            .call_method(
                &text,
                jni_str!("toString"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        env.cast_local::<JString>(text)?.try_to_string(env)
    });
    pasted.ok_or_else(|| "Android refused".into())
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
    // Not a card in a reader, which is there to import from.
    let places = std::iter::once(PathBuf::from(DEVICE)).chain(cards());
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

/// Asks the system not to switch the screen off, or lets it again. It counts only while the
/// app is in front, and needs no permission.
pub fn keep_awake(on: bool) {
    if let Some(app) = app() {
        let (flag, none) = (
            WindowManagerFlags::KEEP_SCREEN_ON,
            WindowManagerFlags::empty(),
        );
        let (add, remove) = if on { (flag, none) } else { (none, flag) };
        app.set_window_flags(add, remove);
    }
}
