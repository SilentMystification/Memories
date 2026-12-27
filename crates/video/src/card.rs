//! Pictures of videos that stay on the graphics card.
//!
//! The decoder and the window use the card through different systems (Direct3D 11, and Vulkan
//! or Direct3D 12), but both can open the same texture. So the processor never touches a
//! picture. There are a few textures in turn: one is written while another is still drawn.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, PoisonError};

/// The card that draws, by the numbers of its maker and its model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub vendor: u32,
    pub device: u32,
}

static DRAWS: Mutex<Option<Card>> = Mutex::new(None);

/// Tells which card draws the windows, if it can open textures of others. Videos that are
/// opened from now on are decoded on it.
pub fn draw_with(card: Option<Card>) {
    *DRAWS.lock().unwrap_or_else(PoisonError::into_inner) = card;
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn that_draws() -> Option<Card> {
    *DRAWS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A texture in BGRA with 8 bits, that others can open.
#[derive(Debug)]
pub struct Shared {
    /// Never used for another one.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    /// A handle of the system, which belongs to this.
    pub handle: isize,
    taken: AtomicBool,
    #[cfg(windows)]
    pub(crate) texture: crate::windows::Texture,
}

impl Shared {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn new(
        [width, height]: [u32; 2],
        handle: isize,
        #[cfg(windows)] texture: crate::windows::Texture,
    ) -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Arc::new(Self {
            id: NEXT.fetch_add(1, Relaxed),
            width,
            height,
            handle,
            taken: AtomicBool::new(false),
            #[cfg(windows)]
            texture,
        })
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        #[cfg(windows)]
        crate::windows::close(self.handle);
    }
}

/// One picture. Its texture is not written again before this is dropped, so keep it until the
/// card has drawn it.
#[derive(Debug)]
pub struct OnCard(Arc<Shared>);

impl OnCard {
    /// `None` if it is still in use.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn take(shared: &Arc<Shared>) -> Option<Self> {
        let free = shared.taken.compare_exchange(false, true, AcqRel, Relaxed);
        free.is_ok().then(|| Self(shared.clone()))
    }
}

impl std::ops::Deref for OnCard {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.0
    }
}

impl Drop for OnCard {
    fn drop(&mut self) {
        self.0.taken.store(false, Release);
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn nobody_writes_what_is_still_drawn() {
        let shared = Shared::new([4, 2], 0);
        let first = OnCard::take(&shared).unwrap();
        assert!(OnCard::take(&shared).is_none());
        drop(first);
        assert!(OnCard::take(&shared).is_some());
        assert_ne!(Shared::new([4, 2], 0).id, shared.id);
    }
}
