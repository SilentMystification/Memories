//! Playing a video. Each one that is open has a thread of its own, which decodes and keeps
//! the time. Whoever shows it only takes the latest picture, and never waits.

use crate::{OnCard, Picture};
use memories_faults::Kind;
use std::any::Any;

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

/// How it goes. Times are in milliseconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub position: u32,
    /// 0 while it is not known.
    pub duration: u32,
    pub playing: bool,
    /// It has reached its end. Playing begins from the start then.
    pub ended: bool,
    /// Without it, there is nothing to turn up or down.
    pub has_sound: bool,
    /// The kind of sound that is left out, because this computer cannot decode it.
    pub unheard: Option<&'static str>,
    /// What decodes, for the log.
    pub decoder: &'static str,
    /// Why it cannot go on, for people.
    pub error: Option<String>,
}

/// What a player is told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Play(bool),
    /// To this time in milliseconds.
    Seek(u32),
    /// From 0 to 1.
    Volume(f32),
    /// The longest side that is shown, in pixels. More would be decoded for nothing.
    Longest(u32),
    /// The card that draws cannot open the textures. Pictures come as pixels from now on.
    Pixels,
}

/// What there is to see.
#[derive(Debug)]
pub enum Frame {
    /// In the memory of the processor.
    Pixels(Picture),
    /// It never left the graphics card.
    OnCard(OnCard),
    /// What a [`Carry`] made of the pixels.
    Carried(Box<dyn Any + Send>),
}

/// Brings pixels to where they are shown. Runs on the thread that decodes, because it takes
/// milliseconds that whoever shows them does not have.
pub type Carry = Box<dyn Fn(Picture) -> Frame + Send + Sync>;

struct Common {
    state: Mutex<State>,
    picture: Mutex<Option<Frame>>,
    carry: OnceLock<Carry>,
    /// Nobody wants it any more.
    closed: AtomicBool,
    /// Dropped last, when the thread has ended as well.
    kept: Mutex<Kept>,
    /// Called for each new picture and state.
    wake: Box<dyn Fn() + Send + Sync>,
}

/// The side of whoever shows the video. It ends when this is dropped.
pub struct Player {
    asks: Sender<Ask>,
    common: Arc<Common>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Player")
    }
}

impl Player {
    /// `run` gets a thread of its own, and works until [`Stage::next`] says so.
    pub fn start(
        wake: impl Fn() + Send + Sync + 'static,
        run: impl FnOnce(&mut Stage) -> Result<(), String> + Send + 'static,
    ) -> Result<Self, String> {
        let common = Arc::new(Common {
            state: Mutex::default(),
            picture: Mutex::default(),
            carry: OnceLock::new(),
            kept: Mutex::default(),
            closed: AtomicBool::new(false),
            wake: Box::new(wake),
        });
        let (asks, inbox) = channel();
        let mut stage = Stage {
            inbox,
            common: common.clone(),
        };
        let thread = std::thread::Builder::new().name("video".into());
        let started = thread.spawn(move || {
            let result = memories_scheduler::isolate("a video", || {
                let _others = memories_faults::fall::others();
                run(&mut stage)
            });
            let crashed = result.as_ref().is_err_and(|own| own.kind == Kind::Crash);
            if crashed {
                // What is kept learns of it here, because it is dropped on this thread.
                stage.common.kept().give_up();
            }
            let text = match crashed {
                true => "it makes the decoder crash",
                false => "it is damaged",
            };
            if let Err(error) = result.unwrap_or_else(|_| Err(text.into())) {
                stage.tell(|state| {
                    state.error = Some(error);
                    state.playing = false;
                });
            }
        });
        started.map_err(|error| error.to_string())?;
        Ok(Self { asks, common })
    }

    /// Keeps this for as long as the player is there.
    pub fn keep(&self, what: Box<dyn std::any::Any + Send + Sync>) {
        let mut kept = self.common.kept();
        if kept.crashed {
            memories_faults::fall::note();
            return;
        }
        kept.what = Some(what);
    }

    /// From now on, for all pictures that come as pixels. Only the first call counts.
    pub fn carry_with(&self, carry: Carry) {
        let _ = self.common.carry.set(carry);
    }

    pub fn ask(&self, ask: Ask) {
        // If the thread has ended, the state says why.
        let _ = self.asks.send(ask);
    }

    /// `None` if it is being changed right now. Then the last one is good enough.
    pub fn state(&self) -> Option<State> {
        Some(self.common.state.try_lock().ok()?.clone())
    }

    /// The latest picture, if there is a new one.
    pub fn picture(&self) -> Option<Frame> {
        self.common.picture.try_lock().ok()?.take()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Not waited for: it can take a moment until a decoder ends.
        self.common.closed.store(true, Relaxed);
    }
}

/// What is dropped together with a player, or as soon as its decoder has crashed.
#[derive(Default)]
struct Kept {
    what: Option<Box<dyn Any + Send + Sync>>,
    crashed: bool,
}

impl Kept {
    fn give_up(&mut self) {
        self.crashed = true;
        drop(self.what.take());
    }
}

impl Common {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The side of the thread that decodes.
pub struct Stage {
    inbox: Receiver<Ask>,
    common: Arc<Common>,
}

/// What a decoder does next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next {
    Ask(Ask),
    /// The time to wait has passed.
    Time,
    /// Nobody watches any more.
    End,
}

impl Stage {
    /// Waits for what comes next, but not longer than this.
    pub fn next(&self, longest: Duration) -> Next {
        let ask = match longest.is_zero() {
            true => self.inbox.try_recv().map_err(|error| match error {
                TryRecvError::Empty => RecvTimeoutError::Timeout,
                TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
            }),
            false => self.inbox.recv_timeout(longest),
        };
        match ask {
            _ if self.common.closed.load(Relaxed) => Next::End,
            Ok(ask) => Next::Ask(ask),
            Err(RecvTimeoutError::Timeout) => Next::Time,
            Err(RecvTimeoutError::Disconnected) => Next::End,
        }
    }
    /// Nobody watches any more, so long work can end.
    pub fn is_over(&self) -> bool {
        self.common.closed.load(Relaxed)
    }

    pub fn show(&self, picture: Picture) {
        self.show_frame(Frame::Pixels(picture));
    }

    pub fn show_frame(&self, picture: Frame) {
        let picture = match (picture, self.common.carry.get()) {
            (Frame::Pixels(picture), Some(carry)) => carry(picture),
            (picture, _) => picture,
        };
        let mut latest = self
            .common
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // The one before is given back after the lock.
        let before = latest.replace(picture);
        drop(latest);
        drop(before);
        (self.common.wake)();
    }

    pub fn tell(&self, change: impl FnOnce(&mut State)) {
        let mut state = self
            .common
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let before = state.clone();
        change(&mut state);
        let changed = *state != before;
        drop(state);
        if changed {
            (self.common.wake)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(300), "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_player_that_fails_says_so() {
        let player = Player::start(|| {}, |_| panic!("on purpose")).unwrap();
        until("the error", || {
            player.state().is_some_and(|state| state.error.is_some())
        });
    }

    #[test]
    fn asks_arrive_and_the_latest_picture_counts() {
        let player = Player::start(
            || {},
            |stage| loop {
                match stage.next(Duration::from_secs(5)) {
                    Next::Ask(Ask::Seek(at)) => {
                        stage.show(Picture {
                            width: at,
                            height: 1,
                            rgba: Vec::new(),
                        });
                        stage.tell(|state| state.position = at);
                    }
                    Next::Ask(Ask::Play(_)) => return Err("it is broken".into()),
                    Next::Ask(_) | Next::Time => {}
                    Next::End => return Ok(()),
                }
            },
        )
        .unwrap();
        player.ask(Ask::Seek(3));
        player.ask(Ask::Seek(7));
        let at = |ms| player.state().is_some_and(|state| state.position == ms);
        until("the position", || at(7));
        let latest = player.picture();
        assert!(matches!(latest, Some(Frame::Pixels(picture)) if picture.width == 7));
        assert!(player.picture().is_none(), "only once");
        player.ask(Ask::Play(true));
        until("the error", || {
            player.state().is_some_and(|state| state.error.is_some())
        });
    }

    #[test]
    fn the_thread_ends_with_the_player() {
        let ended = Arc::new(AtomicBool::new(false));
        let told = ended.clone();
        let player = Player::start(
            || {},
            move |stage| {
                while stage.next(Duration::from_secs(60)) != Next::End {}
                told.store(true, Relaxed);
                Ok(())
            },
        );
        drop(player);
        until("the end", || ended.load(Relaxed));
    }
}
