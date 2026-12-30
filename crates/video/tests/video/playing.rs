//! Needs Media Foundation, so it only runs on Windows.
#![cfg(windows)]

use memories_video::{play, Ask, Player, State, WITHOUT_DOLBY};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// Plays it to its end. Returns how many pictures came.
fn watch(name: &str) -> (usize, State) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    let player = Player::start(|| {}, move |stage| play(&path, stage)).unwrap();
    player.ask(Ask::Play(true));
    let (start, mut pictures) = (Instant::now(), 0);
    loop {
        pictures += player.picture().is_some() as usize;
        let state = player.state();
        if let Some(state) = state.filter(|state| state.ended || state.error.is_some()) {
            return (pictures, state);
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{:?}",
            player.state()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// As on computers with Windows 11 that came without a decoder for Dolby Digital.
#[test]
fn a_sound_that_windows_cannot_decode_is_decoded_by_us() {
    WITHOUT_DOLBY.store(true, Relaxed);
    // So that the log says how far the sound came.
    memories_log::init(None);
    memories_log::set_levels(memories_log::Levels {
        console: memories_log::LevelFilter::Info,
        file: memories_log::LevelFilter::Off,
    });
    let (pictures, state) = watch("camera.mts");
    memories_log::flush();
    assert_eq!(state.error, None);
    // A machine of GitHub has nothing to play sound with, and then it says that there is
    // none. Whether it can be heard has to be tried where there are speakers.
    assert_eq!(state.has_sound, state.unheard.is_none(), "{state:?}");
    assert!(state.duration > 1000, "{state:?}");
    assert!(pictures > 5, "{pictures}: {state:?}");
}
