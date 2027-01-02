//! Stops a thread that crashes, and not the program.
//!
//! A panic can be caught. A decoder that reads memory which is not its own, or fills its stack,
//! makes the system end the whole process. Before that, the system asks a handler, on the thread
//! that has crashed. If the thread only works on a file of the user, ours notes that, and never
//! returns: the thread stays where it is, touches nothing any more, and whoever waited for it
//! goes on without a result. Its memory is lost, which is little, because the file is not opened
//! again.
//!
//! `memories_scheduler::isolate` uses this for everything that decodes. Crashes elsewhere end
//! the program, as they have to: nobody would know what is still right.
//!
//! Nothing can stop a process that finds its memory destroyed and ends itself. Then the
//! [`crate::Journal`] knows at the next start which files were open.

use crate::{Fault, Kind};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU8, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Once};

const WELL: u8 = 0;
/// One of its own threads has crashed.
const CRASHED: u8 = 1;
/// A thread that a library has started, and nobody else used such threads.
const HELPER_CRASHED: u8 = 2;
/// The same, but it may have belonged to something else.
const MAYBE: u8 = 3;
/// How much at once may use threads that are not ours.
const MOST: usize = 64;
/// What is noted if the system had no memory left.
const NO_MEMORY: u32 = 1;

/// Work that may crash. All threads that do it know of it.
#[derive(Debug, Default)]
pub struct Fall {
    how: AtomicU8,
    code: AtomicU32,
    /// Threads that may still read what was lent to this work.
    active: AtomicUsize,
}

/// Those whose libraries start threads that we do not know.
static WITH_OTHERS: [AtomicPtr<Fall>; MOST] = [const { AtomicPtr::new(null_mut()) }; MOST];

thread_local! {
    /// What this thread works on. Without anything to drop, so that the handler can read it.
    static CURRENT: Cell<*const Fall> = const { Cell::new(std::ptr::null()) };
    /// The program cannot go on without this thread.
    static NEEDED: Cell<bool> = const { Cell::new(false) };
    /// Work that this thread has waited for has crashed.
    static SEEN: Cell<bool> = const { Cell::new(false) };
}

impl Fall {
    /// For the thread that is going to do it, which counts from now on.
    pub fn new() -> Arc<Self> {
        static ONCE: Once = Once::new();
        ONCE.call_once(system::listen);
        let new = Self::default();
        new.active.store(1, SeqCst);
        Arc::new(new)
    }

    /// Runs this as a part of the work.
    pub fn within<T>(self: &Arc<Self>, run: impl FnOnce() -> T) -> T {
        struct Back(*const Fall);
        impl Drop for Back {
            fn drop(&mut self) {
                CURRENT.set(self.0);
            }
        }
        let _back = Back(CURRENT.replace(Arc::as_ptr(self)));
        run()
    }

    pub fn has_crashed(&self) -> bool {
        self.how.load(SeqCst) != WELL
    }

    /// Whether nobody reads any more what was lent to the work. Only after a crash.
    pub fn is_still(&self) -> bool {
        self.active.load(SeqCst) == 0
    }

    /// What to tell. The thread that asks is the one that waited, and its
    /// [`crate::Inside`] leaves the file out.
    pub fn fault(&self, what: &str) -> Fault {
        let code = self.code.load(SeqCst);
        let why = match code {
            NO_MEMORY => "there was not enough memory".to_owned(),
            code => format!("a decoder crashed ({code:#x})"),
        };
        log::error(&format!("contained: {what}: {why}"));
        if self.how.load(SeqCst) != MAYBE {
            note();
        }
        Fault::new(Kind::Crash, why)
    }
}

mod log {
    pub fn error(text: &str) {
        memories_log::error!("{text}");
    }
}

/// From now on, a file that this thread stops to read has crashed.
pub fn note() {
    SEEN.set(true);
}

pub(crate) fn take_note() -> bool {
    SEEN.replace(false)
}

/// The work that this thread is a part of.
pub fn current() -> Option<Arc<Fall>> {
    let own = CURRENT.get();
    if own.is_null() {
        return None;
    }
    // SAFETY: it comes from an `Arc` that `within` borrows for as long as it is there.
    unsafe {
        Arc::increment_strong_count(own);
        Some(Arc::from_raw(own))
    }
}

/// The program cannot go on without this thread, whatever happens to run at the same time.
pub fn needed() {
    NEEDED.set(true);
}

/// Another thread that helps with the work of this one. Made before it starts.
pub struct Helper(Option<Arc<Fall>>);

pub fn helper() -> Helper {
    let own = current();
    if let Some(own) = &own {
        own.active.fetch_add(1, SeqCst);
    }
    Helper(own)
}

impl Helper {
    pub fn run<T>(self, run: impl FnOnce() -> T) -> T {
        match &self.0 {
            Some(own) => own.within(run),
            None => run(),
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if let Some(own) = &self.0 {
            own.active.fetch_sub(1, SeqCst);
        }
    }
}

/// For as long as this thread only waits for its helpers. One of them may never come back.
pub struct Waiting(Option<Arc<Fall>>);

pub fn waiting() -> Waiting {
    let own = current();
    if let Some(own) = &own {
        own.active.fetch_sub(1, SeqCst);
    }
    Waiting(own)
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(own) = &self.0 {
            own.active.fetch_add(1, SeqCst);
        }
    }
}

/// For as long as a library runs that may start threads of its own. If one of these crashes, it
/// is taken for one of this work.
pub struct Others(Option<(usize, Arc<Fall>)>);

pub fn others() -> Others {
    let Some(own) = current() else {
        return Others(None);
    };
    let pointer = Arc::as_ptr(&own).cast_mut();
    let free = WITH_OTHERS.iter().position(|place| {
        let taken = place.compare_exchange(null_mut(), pointer, SeqCst, SeqCst);
        taken.is_ok()
    });
    Others(free.map(|place| (place, own)))
}

impl Drop for Others {
    fn drop(&mut self) {
        if let Some((place, _)) = &self.0 {
            WITH_OTHERS[*place].store(null_mut(), SeqCst);
        }
    }
}

/// Called on a thread that has crashed. Returns if that has to end the program. Everything in
/// here must work while memory and locks are in any state.
fn contained(code: u32, foreign: impl Fn() -> bool) -> bool {
    let own = CURRENT.try_with(Cell::get).unwrap_or(std::ptr::null());
    if !own.is_null() {
        // SAFETY: `within` holds it, and never gets to its end now.
        let own = unsafe { &*own };
        own.code.store(code, SeqCst);
        own.how.store(CRASHED, SeqCst);
        own.active.fetch_sub(1, SeqCst);
        return true;
    }
    if NEEDED.try_with(Cell::get).unwrap_or(true) || !foreign() {
        return false;
    }
    let all = || WITH_OTHERS.iter().map(|place| place.load(SeqCst));
    let count = all().filter(|own| !own.is_null()).count();
    for own in all().filter(|own| !own.is_null()) {
        // SAFETY: one that ends in this moment is dropped only after it has left its place. That
        // it does so between the two steps is far less likely than the crash itself.
        let own = unsafe { &*own };
        own.code.store(code, SeqCst);
        let how = if count == 1 { HELPER_CRASHED } else { MAYBE };
        let _ = own.how.compare_exchange(WELL, how, SeqCst, SeqCst);
    }
    count > 0
}

/// The memory of the program. If the system has none left for a decoder, that one stops, and
/// not everything.
pub struct Memory;

impl Memory {
    fn made(at: *mut u8) -> *mut u8 {
        if at.is_null() && contained(NO_MEMORY, || true) {
            system::stay();
        }
        at
    }
}

// SAFETY: everything is done by the allocator of the system. A thread that never returns breaks
// no promise.
unsafe impl GlobalAlloc for Memory {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as promised by whoever calls this. The same below.
        Self::made(unsafe { System.alloc(layout) })
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: see above.
        Self::made(unsafe { System.alloc_zeroed(layout) })
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: see above.
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: see above.
        Self::made(unsafe { System.realloc(at, layout, size) })
    }
}

#[cfg(windows)]
mod system {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::Diagnostics::Debug::{
        RtlCaptureStackBackTrace, SetUnhandledExceptionFilter, EXCEPTION_POINTERS,
        LPTOP_LEVEL_EXCEPTION_FILTER,
    };
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    use windows::Win32::System::Threading::Sleep;

    /// Who was asked before.
    static BEFORE: std::sync::OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = std::sync::OnceLock::new();

    pub fn listen() {
        // SAFETY: the function is there for as long as the program. The system asks it only if
        // nobody else has an answer, so libraries that expect such errors are not disturbed.
        let before = unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
        let _ = BEFORE.set(before);
    }

    pub fn stay() -> ! {
        loop {
            // SAFETY: no conditions.
            unsafe { Sleep(u32::MAX) };
        }
    }

    unsafe extern "system" fn crashed(about: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system gives valid pointers.
        let code = unsafe { (*(*about).ExceptionRecord).ExceptionCode.0 } as u32;
        if super::contained(code, is_of_others) {
            stay();
        }
        match BEFORE.get() {
            // SAFETY: it was the handler until we came.
            Some(Some(before)) => unsafe { before(about) },
            _ => 0,
        }
    }

    /// Whether this thread runs a decoder: one of Windows, or one in the program that has
    /// threads of its own. Drivers of graphics cards also run for the window, so their name alone
    /// says nothing.
    fn is_of_others() -> bool {
        let mut frames = [std::ptr::null_mut(); 62];
        // SAFETY: the place is as large as it says.
        let count = unsafe { RtlCaptureStackBackTrace(0, &mut frames, None) };
        let own = module_of(is_of_others as *const ());
        // The first are ours: this handler.
        let first = frames.iter().take(count as usize);
        let others = first.skip_while(|at| module_of(at.cast()) == own);
        let others = others.map(|at| module_of(at.cast()));
        others
            .flatten()
            .any(|module| Some(module) == own || is_media(module))
    }

    fn module_of(at: *const ()) -> Option<isize> {
        let mut module = HMODULE::default();
        let how =
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        // SAFETY: with these flags, the name is an address, which may be any.
        unsafe { GetModuleHandleExW(how, PCWSTR(at.cast()), &mut module) }.ok()?;
        Some(module.0 as isize)
    }

    fn is_media(module: isize) -> bool {
        let mut path = [0u16; 260];
        // SAFETY: the module is there, because it runs.
        let length = unsafe { GetModuleFileNameW(Some(HMODULE(module as _)), &mut path) };
        let path = &path[..length as usize];
        let name = path.rsplit(|letter| *letter == b'\\' as u16).next();
        let mut plain = [0u8; 32];
        let letters = name.unwrap_or_default().iter().zip(&mut plain);
        let small = |letter: &u16| (*letter).min(127) as u8;
        letters.for_each(|(from, to)| *to = small(from).to_ascii_lowercase());
        is_media_name(&plain)
    }

    fn is_media_name(name: &[u8]) -> bool {
        let starts: [&[u8]; 7] = [
            b"mf",
            b"rtworkq",
            b"msmpeg2",
            b"msvproc",
            b"msauddec",
            b"colorcnv",
            b"resampledmo",
        ];
        let has = |part: &[u8]| name.windows(part.len()).any(|own| own == part);
        starts.iter().any(|start| name.starts_with(start)) || has(b"decod") || has(b"mft")
    }

    #[test]
    fn decoders_of_windows_are_known_by_their_names() {
        for name in [
            "mfplat.dll",
            "msmpeg2vdec.dll",
            "hevcdecoder_store.dll",
            "msvp9dec_mft.dll",
        ] {
            assert!(is_media_name(name.as_bytes()), "{name}");
        }
        for name in ["nvwgf2umx.dll", "ntdll.dll", "d3d12.dll", "memories.exe"] {
            assert!(!is_media_name(name.as_bytes()), "{name}");
        }
    }
}

#[cfg(unix)]
mod system {
    use std::sync::OnceLock;

    const SIGNALS: [i32; 5] = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGABRT,
    ];

    /// Who was asked before, in the same order.
    static BEFORE: OnceLock<[libc::sigaction; 5]> = OnceLock::new();

    pub fn listen() {
        // SAFETY: all places are valid. The handler calls only what may be called in one.
        unsafe {
            let mut before: [libc::sigaction; 5] = std::mem::zeroed();
            for (signal, before) in SIGNALS.iter().zip(&mut before) {
                libc::sigaction(*signal, std::ptr::null(), before);
            }
            let _ = BEFORE.set(before);
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = crashed as *const () as usize;
            // On a stack of its own, because the usual one may be full.
            new.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigemptyset(&mut new.sa_mask);
            for signal in SIGNALS {
                libc::sigaction(signal, &new, std::ptr::null_mut());
            }
        }
    }

    pub fn stay() -> ! {
        loop {
            // SAFETY: no conditions.
            unsafe { libc::pause() };
        }
    }

    unsafe extern "C" fn crashed(
        signal: libc::c_int,
        _: *mut libc::siginfo_t,
        _: *mut libc::c_void,
    ) {
        if super::contained(signal as u32, || true) {
            stay();
        }
        let place = SIGNALS.iter().position(|own| *own == signal);
        if let Some((before, place)) = BEFORE.get().zip(place) {
            // SAFETY: as it was before. The thread does the same again after this, and then
            // the one before is asked.
            unsafe { libc::sigaction(signal, &before[place], std::ptr::null_mut()) };
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod system {
    pub fn listen() {}

    pub fn stay() -> ! {
        loop {
            std::thread::park();
        }
    }
}
