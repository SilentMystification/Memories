//! A library of any size, without photo files, as if their disk was not connected. Also used
//! by the example `large_library` of the crate `ui`.

use memories_catalog::{backup::CATALOG, Catalog, NewPhoto};
use memories_core::{PhotoId, ThumbSize};
use memories_testkit::catalog::synthetic_catalog;
use memories_testkit::Rng;
use memories_thumbdb::{level_len, stored_sizes, Options, ThumbDb};
use std::path::Path;

pub fn make(count: usize, data: &Path) {
    let catalog = Catalog::open(&data.join(CATALOG)).expect("a new catalog");
    let folder = catalog.add_folder("/no/such/disk".into()).wait().unwrap();
    let mut thumbs = ThumbDb::open(&data.join("thumbs"), Options::default()).unwrap();
    let mut rng = Rng(7);
    let photos = synthetic_catalog(count, 12, 1);
    for chunk in photos.chunks(10_000) {
        let new = chunk.iter().map(|p| NewPhoto {
            serial: None,
            path: format!("{}/IMG_{:07}.jpg", p.taken / 86_400, p.id),
            raw: None,
            file_size: 5_000_000 + p.id % 1000,
            modified: p.taken,
            taken: Some(p.taken),
            device: Some(format!("Camera {}", p.device)),
            // Half of them, as often as people are somewhere else.
            location: (p.id % 2 == 0).then(|| {
                let mut place = Rng(p.taken as u64 / 86_400 / 3);
                let degrees = |from: i32, n: u64| from * 1_000_000 + n as i32;
                [
                    degrees(38, place.below(14_000_000)),
                    degrees(-5, place.below(25_000_000)),
                ]
            }),
            width: p.width,
            height: p.height,
            duration: 0,
            shot: Default::default(),
            lens: None,
            caption: None,
        });
        let ids = catalog.put_photos(folder, new.collect()).wait().unwrap();
        let snapshot = catalog.snapshot();
        let mut hashes = Vec::new();
        for (&id, p) in ids.iter().zip(chunk) {
            let key = snapshot.photos.source_key[snapshot.photos.position(id).unwrap()];
            let mut hash = [0; 16];
            hash[..8].copy_from_slice(&(id.0 + 1).to_le_bytes());
            hashes.push((id, key, hash));
            let sizes = stored_sizes(p.width, p.height, ThumbSize::MIN);
            let levels: Vec<Vec<u8>> = sizes
                .map(|size| 0..level_len(p.width, p.height, size))
                .map(|bytes| bytes.map(|_| rng.below(256) as u8).collect())
                .collect();
            let levels: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
            thumbs
                .put(id, key, (p.width, p.height), ThumbSize::MIN, &levels)
                .unwrap();
        }
        catalog.set_hashes(hashes).wait().unwrap();
        thumbs.commit().unwrap();
    }
    let ids: Vec<PhotoId> = catalog.snapshot().photos.id.iter().copied().collect();
    let some = |nth: usize| ids.iter().step_by(nth).copied().collect::<Vec<_>>();
    catalog.assign(some(9), "Rating", "★★★").wait().unwrap();
    catalog
        .assign(some(50), "Keyword", "Family")
        .wait()
        .unwrap();
    catalog.set_folder_offline(folder, true).wait().unwrap();
}
