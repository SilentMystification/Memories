//! Tells the system which threads work in the background. Without that, an import on a computer
//! with few processors takes them from the window and from other programs.

/// How the present thread counts for the system.
pub(crate) struct Urgency {
    usual: bool,
}

impl Default for Urgency {
    /// A new thread.
    fn default() -> Self {
        Self { usual: true }
    }
}

impl Urgency {
    /// Asks the system only if that changes. It may refuse, and then nothing is different.
    pub fn set(&mut self, usual: bool) {
        if self.usual != usual {
            self.usual = usual;
            tell(usual);
        }
    }
}

#[cfg(windows)]
fn tell(usual: bool) {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
    };
    let priority = match usual {
        true => THREAD_PRIORITY_NORMAL,
        false => THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: it changes only the thread that calls it.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), priority) };
}

/// The class "utility" is for long work that the user knows of, and uses the small cores too.
#[cfg(target_vendor = "apple")]
fn tell(usual: bool) {
    let class = match usual {
        true => libc::qos_class_t::QOS_CLASS_USER_INITIATED,
        false => libc::qos_class_t::QOS_CLASS_UTILITY,
    };
    // SAFETY: it changes only the thread that calls it.
    unsafe { libc::pthread_set_qos_class_self_np(class, 0) };
}

/// Here a thread is only lowered if it may come back, which Android allows, and most other
/// systems do not.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn tell(usual: bool) {
    static MAY_RETURN: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: the system fills the place that it is given.
        let known = unsafe { libc::getrlimit(libc::RLIMIT_NICE, &mut limit) } == 0;
        // 20 stands for the usual 0, and more for less.
        known && limit.rlim_cur >= 20
    });
    if *MAY_RETURN {
        // SAFETY: 0 is the thread that calls it.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, if usual { 0 } else { 5 }) };
    }
}

#[cfg(not(any(
    windows,
    target_vendor = "apple",
    target_os = "linux",
    target_os = "android"
)))]
fn tell(_: bool) {}
