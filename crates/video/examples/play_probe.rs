//! Plays videos for some seconds and says what happened: `play_probe FILE...`

use memories_video::{Ask, Frame, Player};
use std::io::Write;
use std::time::{Duration, Instant};

fn main() {
    let mut out = std::io::stdout();
    for path in std::env::args_os().skip(1).map(std::path::PathBuf::from) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let own = path.clone();
        let start = Instant::now();
        let player = Player::start(|| {}, move |stage| memories_video::play(&own, stage)).unwrap();
        player.ask(Ask::Play(true));
        let (mut pictures, mut first, mut size, mut on_card) = (0, None, [0; 2], false);
        let mut state = Default::default();
        while start.elapsed() < Duration::from_secs(6) {
            if let Some(picture) = player.picture() {
                pictures += 1;
                first.get_or_insert(start.elapsed());
                (size, on_card) = match picture {
                    Frame::Pixels(own) => ([own.width, own.height], false),
                    Frame::OnCard(own) => ([own.width, own.height], true),
                    Frame::Carried(_) => continue,
                };
            }
            state = player.state().unwrap_or(state);
            if state.error.is_some() || state.ended {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = writeln!(
            out,
            "{name}: {pictures} pictures of {size:?}, on the card: {on_card}, first after {first:?}\n    {state:?}"
        );
        drop(player);
        let still = memories_video::picture(&path, 320, &|| false);
        let still = still.map(|picture| (picture.width, picture.height));
        let _ = writeln!(out, "    thumbnail: {still:?}");
    }
}
