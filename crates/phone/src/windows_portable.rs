//! Windows Portable Devices: what the Explorer shows under the name of a phone.

use super::{is_usable, Item, Phone, Phones};
use std::io::{self, Read};
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Devices::PortableDevices::{
    IPortableDevice, IPortableDeviceContent, IPortableDeviceManager, IPortableDeviceProperties,
    IPortableDeviceValues, PortableDeviceFTM, PortableDeviceManager, PortableDeviceValues,
    WPD_CLIENT_DESIRED_ACCESS, WPD_CLIENT_NAME, WPD_CONTENT_TYPE_FOLDER,
    WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT, WPD_DEVICE_OBJECT_ID, WPD_OBJECT_CONTENT_TYPE,
    WPD_OBJECT_DATE_MODIFIED, WPD_OBJECT_NAME, WPD_OBJECT_ORIGINAL_FILE_NAME, WPD_OBJECT_SIZE,
    WPD_RESOURCE_DEFAULT,
};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IStream, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Variant::VT_DATE;

/// Folders inside each other.
const DEEPEST: usize = 8;
/// More files and folders than this are not from a camera.
const MOST: usize = 200_000;

pub struct Portable;

fn text(error: windows::core::Error) -> String {
    error.message()
}

fn start() {
    // SAFETY: it stays like that until the thread ends. A thread that was set up in another
    // way before can be used too.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Takes over a string that Windows has made.
fn take(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: it ends with a zero, and belongs to whoever got it.
    unsafe {
        let out = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        out
    }
}

/// A device that is open for reading.
struct Open {
    content: IPortableDeviceContent,
    properties: IPortableDeviceProperties,
}

impl Open {
    fn new(id: &str) -> windows::core::Result<Self> {
        // SAFETY: all calls get valid values.
        unsafe {
            let client: IPortableDeviceValues =
                CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
            client.SetStringValue(&WPD_CLIENT_NAME, &HSTRING::from("Memories"))?;
            // Only to read.
            client.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, GENERIC_READ.0)?;
            let device: IPortableDevice =
                CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER)?;
            device.Open(&HSTRING::from(id), &client)?;
            let content = device.Content()?;
            let properties = content.Properties()?;
            Ok(Self {
                content,
                properties,
            })
        }
    }

    fn children(
        &self,
        parent: PCWSTR,
        go_on: &dyn Fn() -> bool,
    ) -> windows::core::Result<Vec<String>> {
        let mut out = Vec::new();
        // SAFETY: the parent ends with a zero, and the ids are taken over.
        unsafe {
            let all = self.content.EnumObjects(0, parent, None)?;
            while go_on() && out.len() < MOST {
                let mut some = [PWSTR::null(); 32];
                let mut count = 0;
                let result = all.Next(&mut some, &mut count);
                let count = (count as usize).min(some.len());
                out.extend(some[..count].iter().map(|id| take(*id)));
                result.ok()?;
                if count == 0 {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// After something failed: nothing, if the device is still there, so that only this one
    /// thing cannot be read.
    fn is_there(&self) -> Result<(), String> {
        match self.children(WPD_DEVICE_OBJECT_ID, &|| true) {
            Ok(storages) if !storages.is_empty() => Ok(()),
            _ => Err("the device does not answer any more".into()),
        }
    }

    /// The folders with photos at the top of each storage, with their names.
    fn tops(&self, go_on: &dyn Fn() -> bool) -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::new();
        // A locked phone may refuse even this.
        let storages = self.children(WPD_DEVICE_OBJECT_ID, go_on);
        for storage in storages.unwrap_or_default() {
            let storage = HSTRING::from(&*storage);
            let Ok(tops) = self.children(PCWSTR(storage.as_ptr()), go_on) else {
                self.is_there()?;
                continue;
            };
            for top in tops {
                match self.about(&top) {
                    Some((name, true, ..)) if holds_photos(&name) && is_usable(&name) => {
                        out.push((top, name));
                    }
                    Some(_) => {}
                    None => self.is_there()?,
                }
            }
        }
        Ok(out)
    }

    /// Name, whether it is a folder, size and time.
    fn about(&self, object: &str) -> Option<(String, bool, u64, i64)> {
        // SAFETY: all calls get valid values, and strings are taken over.
        unsafe {
            let values = self
                .properties
                .GetValues(&HSTRING::from(object), None)
                .ok()?;
            let name = values.GetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME);
            let name = name.or_else(|_| values.GetStringValue(&WPD_OBJECT_NAME));
            let kind: GUID = values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).ok()?;
            let folder =
                kind == WPD_CONTENT_TYPE_FOLDER || kind == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;
            let size = values.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE);
            let time = values.GetValue(&WPD_OBJECT_DATE_MODIFIED).ok();
            let time = time.and_then(|value| {
                let inner = &value.Anonymous.Anonymous;
                // Days since the end of 1899.
                (inner.vt == VT_DATE)
                    .then(|| ((inner.Anonymous.date - 25_569.0) * 86_400.0).round() as i64)
            });
            Some((
                take(name.ok()?),
                folder,
                size.unwrap_or(0),
                time.unwrap_or(0),
            ))
        }
    }
}

/// Where photos are on a device: in `DCIM`, or on an iPhone in folders that begin with the
/// year and month.
fn holds_photos(name: &str) -> bool {
    name.eq_ignore_ascii_case("DCIM")
        || (name.len() >= 6 && name.bytes().take(6).all(|b| b.is_ascii_digit()))
}

impl Phones for Portable {
    fn list(&self) -> Vec<Phone> {
        start();
        // SAFETY: the arrays have the sizes that are told, and the ids are taken over.
        let found = (|| unsafe {
            let manager: IPortableDeviceManager =
                CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER)?;
            let mut count = 0;
            manager.GetDevices(std::ptr::null_mut(), &mut count)?;
            let mut ids = vec![PWSTR::null(); count.min(64) as usize];
            let mut count = ids.len() as u32;
            if count > 0 {
                manager.GetDevices(ids.as_mut_ptr(), &mut count)?;
            }
            let mut out = Vec::new();
            for id in ids.into_iter().take(count as usize) {
                let id = take(id);
                // Drives such as memory cards are here too. They are found as drives.
                if !id.to_ascii_lowercase().contains("usb#") {
                    continue;
                }
                let mut name = [0u16; 256];
                let mut length = name.len() as u32;
                let to = PWSTR(name.as_mut_ptr());
                let named = manager.GetDeviceFriendlyName(&HSTRING::from(&*id), to, &mut length);
                let length = name.iter().position(|c| *c == 0).unwrap_or(0);
                let name = match named.is_ok() && length > 0 {
                    true => String::from_utf16_lossy(&name[..length]),
                    false => "Phone".into(),
                };
                out.push(Phone { id, name });
            }
            windows::core::Result::Ok(out)
        })();
        found.unwrap_or_default()
    }

    fn shows_photos(&self, id: &str) -> bool {
        start();
        let tops = Open::new(id).map_err(text).and_then(|o| o.tops(&|| true));
        tops.is_ok_and(|tops| !tops.is_empty())
    }

    fn files(&self, id: &str, go_on: &dyn Fn() -> bool) -> Result<Vec<Item>, String> {
        start();
        let open = Open::new(id).map_err(text)?;
        let mut out = Vec::new();
        let mut seen = 0;
        let tops = open.tops(go_on)?.into_iter().map(|(top, name)| {
            let path = match name.eq_ignore_ascii_case("DCIM") {
                true => "DCIM".to_owned(),
                false => format!("DCIM/{name}"),
            };
            (top, path, 0)
        });
        let mut pending: Vec<_> = tops.collect();
        while let Some((folder, path, depth)) = pending.pop() {
            let folder = HSTRING::from(&*folder);
            let Ok(children) = open.children(PCWSTR(folder.as_ptr()), go_on) else {
                open.is_there()?;
                continue;
            };
            for child in children {
                seen += 1;
                if seen > MOST {
                    return Err("there are too many files".into());
                }
                let Some((name, is_folder, size, modified)) = open.about(&child) else {
                    open.is_there()?;
                    continue;
                };
                if !is_usable(&name) || name.starts_with('.') {
                    continue;
                }
                let path = format!("{path}/{name}");
                if !is_folder {
                    out.push(Item {
                        object: child,
                        path,
                        size,
                        modified,
                    });
                } else if depth < DEEPEST {
                    pending.push((child, path, depth + 1));
                }
                if !go_on() {
                    break;
                }
            }
            if !go_on() {
                return Err("the search was stopped".into());
            }
        }
        Ok(out)
    }

    fn fetch(
        &self,
        id: &str,
        items: &[Item],
        take: &mut dyn FnMut(&Item, &mut dyn Read) -> bool,
    ) -> Result<(), String> {
        start();
        let open = Open::new(id).map_err(text)?;
        // SAFETY: no conditions.
        let resources = unsafe { open.content.Transfer() }.map_err(text)?;
        for item in items {
            let mut size = 0;
            let mut stream = None;
            // SAFETY: all pointers are valid for the call.
            let given = unsafe {
                resources.GetStream(
                    &HSTRING::from(&*item.object),
                    &WPD_RESOURCE_DEFAULT,
                    STGM_READ.0,
                    &mut size,
                    &mut stream,
                )
            };
            // The others may be fine.
            let go_on = match (given, stream) {
                (Ok(()), Some(stream)) => take(item, &mut Reader(stream)),
                (Ok(()), None) => take(item, &mut Refused("the device gave nothing".into())),
                (Err(error), _) => take(item, &mut Refused(text(error))),
            };
            if !go_on {
                break;
            }
        }
        Ok(())
    }
}

/// Stands for a file that the device does not give.
struct Refused(String);

impl Read for Refused {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other(self.0.clone()))
    }
}

struct Reader(IStream);

impl Read for Reader {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let count = u32::try_from(to.len()).unwrap_or(u32::MAX);
        let mut got = 0;
        // SAFETY: there is room for `count` bytes.
        let result = unsafe { self.0.Read(to.as_mut_ptr().cast(), count, Some(&mut got)) };
        result
            .ok()
            .map_err(|error| io::Error::other(error.message()))?;
        Ok((got as usize).min(to.len()))
    }
}
