//! Which originals to load.
//!
//! The choice is made for where the camera is heading, not for what is on screen,
//! so that loading starts while the user zooms in. Decoding a photo takes long
//! and starting it again wastes what was done, so a request stays as it is until
//! it is answered or the photo is not headed for any more.

use crate::camera::Movement;
use memories_engine::PhotoId;
use std::collections::HashMap;

/// The photo that the view zooms in on is loaded from this share of its largest thumbnail on.
/// The user should zoom into the photo itself, and never see that there was a thumbnail: so it
/// has to be there while that still has a pixel for each one of the window. This is three
/// doublings before, and even a quick zoom takes longer for them than a slow drive for a
/// photo. It is only one photo at a time.
pub const LEAD: f32 = 0.125;
/// Most photos for which loading starts while the view moves.
const HEADED: usize = 2;

/// A photo in the view the camera is heading for.
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub photo: PhotoId,
    /// Pixels its longest side will cover.
    pub longest: f32,
    /// By how much more it will grow if the user goes on zooming like this.
    pub foreseen: f32,
    /// Pixels from what is zoomed in on to the photo, zero inside it.
    pub off: f32,
    /// Longest side of the photo itself.
    pub pixels: u32,
    /// Longest side of its largest stored thumbnail.
    pub stored: u32,
    /// Longest side of the original that is here or on its way, and whether it
    /// cannot get any sharper.
    pub have: Option<(u32, bool)>,
}

/// A request: the photo, how many pixels its longest side needs at least, and
/// its rank, lower first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub photo: PhotoId,
    pub px: u32,
    pub rank: u32,
}

/// What to ask for if the longest side of a photo needs `wanted` pixels and has `pixels`.
/// Decoders give a half, a quarter or an eighth, so one load lasts for many sizes.
pub fn step(pixels: u32, wanted: u32) -> u32 {
    let parts = [8, 4, 2].map(|part| pixels / part);
    let part = parts.into_iter().find(|part| *part >= wanted);
    part.unwrap_or(pixels).max(1)
}

/// `asked` are the requests of the last frame. `whole` loads all pixels, however
/// large the photo is shown. At most `most` photos are kept.
pub fn choose(
    candidates: &mut [Candidate],
    movement: Movement,
    whole: bool,
    window: [f32; 2],
    asked: &HashMap<PhotoId, u32>,
    most: usize,
) -> Vec<Request> {
    candidates.sort_by(|a, b| {
        a.off
            .total_cmp(&b.off)
            .then(b.longest.total_cmp(&a.longest))
    });
    let heading = matches!(movement, Movement::ZoomingIn | Movement::Flying);
    let screen = window[0].max(window[1]);
    let mut requests = Vec::new();
    // Photos before this one that could be loaded.
    let mut nearer = 0;
    for (i, c) in candidates.iter().enumerate() {
        let more = c.pixels > c.stored;
        let needed = whole || more && c.longest > c.stored as f32;
        let soon = c.longest * c.foreseen;
        let ahead = !needed && more && soon > c.stored as f32 * LEAD;
        if !(needed || ahead) {
            continue;
        }
        let place = nearer;
        nearer += 1;
        if requests.len() == most {
            break;
        }
        let has = |px: u32| c.have.is_some_and(|(longest, full)| full || longest >= px);
        let request = |px| Request {
            photo: c.photo,
            px,
            rank: place,
        };
        // A running load is kept, even if a sharper one would be better by now.
        if let Some(&px) = asked.get(&c.photo).filter(|px| !has(**px)) {
            if needed || movement != Movement::ZoomingOut {
                requests.push(request(px));
            }
            continue;
        }
        // Who goes on into a photo that is large already wants to see all of it. The one for
        // the window comes first, because it is there sooner.
        let deeper = movement == Movement::ZoomingIn
            && place == 0
            && c.have.is_some()
            && c.longest * c.foreseen >= screen * 0.5;
        let wanted = if whole || deeper {
            c.pixels
        } else {
            (c.longest as u32).clamp(1, c.pixels)
        };
        let allowed = match movement {
            Movement::Rest => needed,
            // Speculation only for the one that is zoomed in on.
            Movement::ZoomingIn => (place as usize) < HEADED && (needed || i == 0),
            Movement::Flying => (place as usize) < HEADED && needed,
            Movement::ZoomingOut | Movement::Panning => false,
        };
        if !allowed || has(wanted) {
            continue;
        }
        // Smaller decodes are hardly faster, so one that fills the window is
        // loaded at once for a photo that is about to be large.
        let large = heading && place == 0 || c.longest * 2.0 >= screen;
        let floor = if large { screen as u32 } else { 0 };
        requests.push(request(step(c.pixels, wanted.max(floor))));
    }
    requests
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: [f32; 2] = [1920.0, 1200.0];

    fn photo(id: u64, longest: f32, off: f32) -> Candidate {
        Candidate {
            photo: PhotoId(id),
            longest,
            foreseen: 1.0,
            off,
            pixels: 6000,
            stored: 512,
            have: None,
        }
    }

    fn choose_from(
        mut candidates: Vec<Candidate>,
        movement: Movement,
        asked: &[(u64, u32)],
    ) -> Vec<(u64, u32)> {
        let asked = asked.iter().map(|&(id, px)| (PhotoId(id), px)).collect();
        let requests = choose(&mut candidates, movement, false, WINDOW, &asked, 12);
        requests.iter().map(|r| (r.photo.0, r.px)).collect()
    }

    #[test]
    fn starts_before_the_thumbnail_runs_out_when_zooming_in() {
        use Movement::*;
        let small = |longest| vec![photo(1, longest, 0.0)];
        assert_eq!(choose_from(small(60.0), ZoomingIn, &[]), []);
        // One load that lasts, not one of the size that is needed right now.
        assert_eq!(choose_from(small(66.0), ZoomingIn, &[]), [(1, 3000)]);
        assert_eq!(choose_from(small(320.0), Rest, &[]), []);
        assert_eq!(choose_from(small(320.0), Flying, &[]), []);
        assert_eq!(choose_from(small(3000.0), Flying, &[]), [(1, 3000)]);
        // The faster the user zooms, the sooner.
        let mut quick = photo(1, 30.0, 0.0);
        quick.foreseen = 3.0;
        assert_eq!(choose_from(vec![quick], ZoomingIn, &[]), [(1, 3000)]);
        assert_eq!(choose_from(vec![quick], Rest, &[]), []);
        // More than a half of its pixels, so all of them.
        assert_eq!(choose_from(small(3100.0), Flying, &[]), [(1, 6000)]);
    }

    #[test]
    fn keeps_a_running_load() {
        use Movement::*;
        for longest in [320.0, 700.0, 2500.0, 40_000.0] {
            let one = vec![photo(1, longest, 0.0)];
            assert_eq!(choose_from(one, ZoomingIn, &[(1, 2048)]), [(1, 2048)]);
        }
        // Stopping short of the thumbnail's limit does not throw it away.
        let one = vec![photo(1, 400.0, 0.0)];
        assert_eq!(choose_from(one, Rest, &[(1, 2048)]), [(1, 2048)]);
        // Once it has arrived, a sharper one can follow.
        let mut arrived = photo(1, 5000.0, 0.0);
        arrived.have = Some((3000, false));
        let requests = choose_from(vec![arrived], ZoomingIn, &[(1, 2048)]);
        assert_eq!(requests, [(1, 6000)]);
        arrived.have = Some((6000, true));
        assert_eq!(choose_from(vec![arrived], ZoomingIn, &[(1, 6000)]), []);
    }

    #[test]
    fn all_pixels_follow_before_they_are_needed() {
        use Movement::*;
        let mut one = photo(1, 1000.0, 0.0);
        assert_eq!(choose_from(vec![one], ZoomingIn, &[]), [(1, 3000)]);
        one.have = Some((3000, false));
        assert_eq!(choose_from(vec![one], ZoomingIn, &[]), [(1, 6000)]);
        // Not while it is small, or if the user only looks at it.
        assert_eq!(choose_from(vec![one], Rest, &[]), []);
        one.longest = 700.0;
        assert_eq!(choose_from(vec![one], ZoomingIn, &[]), []);
        one.foreseen = 2.0;
        assert_eq!(choose_from(vec![one], ZoomingIn, &[]), [(1, 6000)]);
    }

    #[test]
    fn drops_what_is_not_headed_for_any_more() {
        use Movement::*;
        let one = vec![photo(1, 400.0, 0.0)];
        assert_eq!(choose_from(one, ZoomingOut, &[(1, 2048)]), []);
        // Still too large for its thumbnail.
        let one = vec![photo(1, 900.0, 0.0)];
        assert_eq!(choose_from(one, ZoomingOut, &[(1, 2048)]), [(1, 2048)]);
        // Out of the goal view it is not a candidate at all.
        assert_eq!(choose_from(Vec::new(), ZoomingIn, &[(1, 2048)]), []);
        let one = vec![photo(1, 900.0, 0.0)];
        assert_eq!(choose_from(one, ZoomingOut, &[]), []);
    }

    #[test]
    fn loads_only_a_few_while_moving() {
        use Movement::*;
        let many = || {
            (0..20)
                .map(|i| photo(i, 700.0, (19 - i) as f32 * 10.0))
                .collect::<Vec<_>>()
        };
        let ids = |movement| {
            let requests = choose_from(many(), movement, &[]);
            requests.iter().map(|r| r.0).collect::<Vec<_>>()
        };
        assert_eq!(ids(ZoomingIn), [19, 18], "the nearest to the cursor");
        assert_eq!(ids(Flying), [19, 18]);
        assert_eq!(ids(Panning), [0; 0]);
        assert_eq!(ids(Rest).len(), 12, "no more than can be kept");
        // Below the thumbnail's limit, only the one under the cursor.
        let below = vec![photo(1, 400.0, 0.0), photo(2, 400.0, 5.0)];
        assert_eq!(choose_from(below, ZoomingIn, &[]), [(1, 3000)]);
        // And not another one if that has nothing more to offer.
        let mut tiny = photo(1, 400.0, 0.0);
        tiny.pixels = 400;
        let below = vec![tiny, photo(2, 400.0, 5.0)];
        assert_eq!(choose_from(below, ZoomingIn, &[]), []);
    }
}
