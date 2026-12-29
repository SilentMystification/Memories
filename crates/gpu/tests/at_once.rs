//! Alone in its program: only the first look at the cards of a program can go wrong.

use memories_gpu::Gpu;
use std::sync::Barrier;

/// The driver of NVIDIA crashed when several threads looked for the first time at once.
#[test]
fn many_threads_look_for_the_cards_at_once() {
    const THREADS: usize = 12;
    let start = Barrier::new(THREADS);
    let look = || {
        start.wait();
        Gpu::cards()
    };
    let found: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS).map(|_| scope.spawn(look)).collect();
        threads.into_iter().map(|one| one.join().unwrap()).collect()
    });
    assert!(found.iter().all(|cards| *cards == found[0]));
}
