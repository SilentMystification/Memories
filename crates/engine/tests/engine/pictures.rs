use super::*;

/// The same library, imported with and without a GPU.
#[test]
fn a_gpu_makes_the_same_thumbnails() {
    if memories_gpu::Gpu::for_test().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..40 {
        write_photo(&photos.join(format!("{i:02}.jpg")), i, 1);
    }
    // Progressive files are beyond the GPU decoder, damaged ones beyond any.
    let progressive = jpeg(&JpegSpec {
        progressive: true,
        ..Default::default()
    });
    fs::write(photos.join("90.jpg"), progressive).unwrap();
    let mut damaged = fs::read(photos.join("05.jpg")).unwrap();
    let middle = damaged.len() / 2;
    damaged[middle..middle + 30].fill(0x55);
    fs::write(photos.join("91.jpg"), damaged).unwrap();

    let mut results = Vec::new();
    for gpus in [GpuImport::Off, GpuImport::Any] {
        let mut ui = Ui::with_gpus(&dir.path().join(format!("{gpus:?}")), gpus);
        ui.engine.add_folder(photos.clone());
        ui.until("thumbnails", |ui| {
            ui.progress.thumbs_done >= 41 && ui.progress.is_idle()
        });
        // The damaged file is recognized as a copy soon after the import.
        ui.until("scene", |ui| {
            ui.scene.snapshot.photos.len() == 42 && ui.scene.base.len() == 41
        });
        // Each GPU that imports says so, and there can be more than one.
        assert_eq!(
            ui.importer.is_empty(),
            gpus == GpuImport::Off,
            "{:?}",
            ui.importer
        );
        let ids = ui.scene.snapshot.photos.id.to_vec();
        let size = ThumbSize::new(256).unwrap();
        let wants = ids[..41].iter().map(|&id| want(id, Source::Thumb(size)));
        ui.engine.want(wants.collect());
        ui.until("images", |ui| ui.thumbs.len() == 41);
        let thumbs = ids[..41].iter().map(|id| ui.thumbs[id].clone());
        results.push(thumbs.collect::<Vec<_>>());
    }
    for (i, (cpu, gpu)) in results[0].iter().zip(&results[1]).enumerate() {
        assert_eq!((cpu.width, cpu.height), (gpu.width, gpu.height));
        let decode =
            |t: &memories_engine::Thumb| memories_codec::bc1::decode(&t.bc1, t.width, t.height);
        let (mean, _) = memories_duplicates::difference(&decode(cpu), &decode(gpu));
        assert!(mean < 3.0, "photo {i} differs by {mean}");
    }
}

/// How fast a new folder appears, before any thumbnail is made.
///
/// Run with: cargo test --release -p memories-engine -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_reading_headers() {
    const PHOTOS: usize = 16_000;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    write_photo(&photos.join("0.jpg"), 1, 1);
    let mut file = fs::read(photos.join("0.jpg")).unwrap();
    // Data after the image is ignored, but makes the header read full size.
    file.resize(200 << 10, 0);
    for i in 0..PHOTOS {
        let path = photos.join(format!("{}/{i}.jpg", i % 40));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Different sizes, or each would look like a moved copy of the others.
        file.push(0);
        fs::write(path, &file).unwrap();
    }
    let _ = std::process::Command::new("sync").status();
    let cold = fs::write("/proc/sys/vm/drop_caches", "3").is_ok();
    let mut ui = Ui::start(&data);
    let start = Instant::now();
    ui.engine.add_folder(photos);
    ui.until("the scan", |ui| ui.progress.files_left > 0);
    let scan = start.elapsed();
    // Reported ten times per second, while layouts come twice per second.
    ui.until("headers", |ui| ui.progress.files_left == 0);
    let speed = PHOTOS as f64 / (start.elapsed() - scan).as_secs_f64();
    println!("headers: scan {scan:?}, then {speed:.0} photos/s, cold cache: {cold}");
}

#[test]
#[ignore = "measurement"]
fn measure_importing_24_megapixel_photos() {
    const PHOTOS: u64 = 80;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    let mut file = jpeg(&JpegSpec {
        width: 6000,
        height: 4000,
        ..Default::default()
    });
    for i in 0..PHOTOS {
        file.push(0);
        fs::write(photos.join(format!("{i}.jpg")), &file).unwrap();
    }
    let _ = std::process::Command::new("sync").status();
    let cold = fs::write("/proc/sys/vm/drop_caches", "3").is_ok();
    let mut ui = Ui::start(&data);
    let start = Instant::now();
    ui.engine.add_folder(photos);
    ui.until("import", |ui| ui.progress.thumbs_done == PHOTOS as usize);
    let speed = PHOTOS as f64 / start.elapsed().as_secs_f64();
    println!("import: {speed:.1} photos/s, cold cache: {cold}");
}

/// Such a file has a JPEG for each eye. A camera often writes the first one as a file of
/// its own as well.
#[test]
fn photos_in_3d_are_shown_like_others() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    let eye = |seed, width| {
        jpeg(&JpegSpec {
            width,
            height: 480,
            seed,
            ..Default::default()
        })
    };
    fs::create_dir(&photos).unwrap();
    // The other eye is not what is shown, however large it is.
    let both = [eye(1, 640), eye(2, 900)].concat();
    fs::write(photos.join("HNI_0001.MPO"), both).unwrap();
    fs::write(photos.join("HNI_0001.JPG"), eye(1, 640)).unwrap();
    fs::write(
        photos.join("HNI_0002.MPO"),
        [eye(3, 640), eye(4, 640)].concat(),
    )
    .unwrap();
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 3);
    ui.until("the copy", |ui| ui.scene.base.len() == 2);
    assert_eq!(ui.scene.snapshot.photos.width.to_vec(), [640; 3]);
    assert!(ui.scene.troubles.is_empty());
    assert_eq!((ui.scene.numbers.photos, ui.scene.numbers.copies), (2, 0));
    let mut kinds: Vec<_> = (0..2).map(|index| ui.scene.kinds(index)).collect();
    kinds.iter_mut().for_each(|kinds| kinds.sort_unstable());
    kinds.sort_unstable();
    assert_eq!(kinds, [vec!["JPG", "MPO"], vec!["MPO"]]);
}

#[test]
fn raw_files_are_shown_and_found_again() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    write_photo(&photos.join("both.jpg"), 3, 1);
    let preview = jpeg(&JpegSpec {
        width: 1200,
        height: 800,
        ..Default::default()
    });
    let small = &preview[..0];
    let paired = raw::file(raw::Layout::Strip, small, &preview, 1);
    fs::write(photos.join("both.cr2"), &paired).unwrap();
    let alone = raw::file(raw::Layout::Cr3, small, &preview, 8);
    fs::write(photos.join("alone.cr3"), &alone).unwrap();

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 2);
    ui.until_imported(2);
    let known = ui.scene.snapshot.photos.clone();
    let row = (0..2)
        .find(|&row| known.width[row] == 800)
        .expect("the upright one");
    assert_eq!(known.height[row], 1200);
    let (single, both) = (known.id[row], known.id[1 - row]);
    ui.engine.want(vec![want(single, Source::Original(1200))]);
    ui.until("the preview", |ui| !ui.originals.is_empty());
    // As stored, with the turn that drawing applies.
    let preview = &ui.originals[0];
    assert_eq!((preview.width, preview.height), (1200, 800));
    assert!(preview.orientation == 8 && preview.full);

    // The RAW file of a pair is sorted into another folder. Give the engine a
    // moment, because it hashes such files only when it has nothing else to do.
    let mut found = false;
    for attempt in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        let catalog = memories_catalog::Catalog::open(&data.join("catalog.db")).unwrap();
        found = !catalog
            .same_raw_size(paired.len() as u64)
            .unwrap()
            .is_empty();
        if found {
            break;
        }
        assert!(attempt < 49, "the RAW file was never hashed");
    }
    assert!(found);
    fs::create_dir(photos.join("raw")).unwrap();
    fs::rename(photos.join("both.cr2"), photos.join("raw/renamed.cr2")).unwrap();
    fs::rename(photos.join("alone.cr3"), photos.join("raw/alone.cr3")).unwrap();
    for _ in 0..2 {
        ui.engine.rescan();
        ui.until("the scan", |ui| ui.progress.is_idle());
        std::thread::sleep(Duration::from_millis(300));
        ui.until("the end", |ui| ui.progress.is_idle());
    }
    let after = &ui.scene.snapshot.photos;
    assert_eq!(after.id, known.id, "no new photo appeared");
    assert_eq!(after.missing, [false, false]);
    ui.engine.locate(both);
    ui.until("the path", |ui| ui.located.contains_key(&both));
    assert_eq!(ui.with_raw, [both]);
}

#[test]
fn videos_are_shown_among_photos() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("1.jpg"), 1, 3);
    // They belong to other files of the same name neither as RAW nor as copies.
    let phone = Mp4 {
        rotation: 90,
        ..Default::default()
    };
    fs::write(photos.join("1.mp4"), mp4(&phone)).unwrap();
    fs::write(photos.join("again.mp4"), mp4(&phone)).unwrap();
    let pictures = [2, 3, 4].map(|seed| {
        let spec = JpegSpec {
            width: 300,
            height: 200,
            seed,
            ..Default::default()
        };
        jpeg(&spec)
    });
    fs::write(photos.join("2.AVI"), avi(&pictures, [300, 200], 500)).unwrap();
    fs::write(photos.join("broken.mov"), b"\0\0\0\x08moov").unwrap();
    let before = listing(&photos);

    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 4);
    ui.until_imported(3);
    assert_eq!(ui.progress.failed, 1);
    let numbers = &ui.scene.numbers;
    assert_eq!((numbers.photos, numbers.videos, numbers.copies), (1, 2, 1));
    let size: usize = before.iter().map(|(_, file)| file.len()).sum();
    assert_eq!(numbers.size, size as u64 - 8);

    let find = |ui: &Ui, kind| (0..3).find(|&i| ui.scene.kinds(i) == [kind]).unwrap();
    let (film, old) = (find(&ui, "MP4"), find(&ui, "AVI"));
    let scene = ui.scene.clone();
    assert!(scene.is_video(film) && !scene.is_video(find(&ui, "JPG")));
    assert_eq!((scene.duration(film), scene.duration(old)), (12_500, 1500));
    assert_eq!(scene.copies[film], 2);
    let row = |index| {
        let photos = &scene.snapshot.photos;
        let row = photos.position(scene.photo_id(index)).unwrap();
        [photos.width[row], photos.height[row]]
    };
    assert_eq!((row(film), row(old)), ([360, 640], [300, 200]));

    // The one with pictures shows the first of them, and the other a sign.
    let small = Source::Thumb(ThumbSize::new(64).unwrap());
    let [film, old] = [film, old].map(|index| scene.photo_id(index));
    let wants = vec![
        want(film, small),
        want(old, small),
        want(old, Source::Original(300)),
    ];
    ui.engine.want(wants);
    ui.until("pictures", |ui| {
        ui.thumbs.len() == 2 && ui.originals.len() == 1
    });
    let original = &ui.originals[0];
    assert_eq!(
        (original.photo, original.width, original.height),
        (old, 300, 200)
    );
    let expected = memories_codec::image::decode(&pictures[0]).unwrap();
    assert_eq!(
        original.rgba.as_chunks::<4>().0[777][..3],
        expected.rgb[777 * 3..][..3]
    );

    // Nothing is exported of them, and the photo still is.
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let all = (0..3).map(|i| scene.photo_id(i)).collect();
    ui.engine
        .export(all, memories_engine::ExportFormat::Png, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    assert_eq!((ui.exported[0].done, ui.exported[0].failed), (1, 0));
    assert_eq!(listing(&out).len(), 1);
    assert_eq!(ui.problems, Vec::<String>::new());
    drop(ui);
    assert_eq!(listing(&photos), before, "videos must not change");
}

#[test]
fn lenses_are_corrected_once_and_only_if_they_are_known() {
    use memories_engine::{Edit, EditChange};
    use memories_testkit::exif::Shot;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    for (i, lens) in ["FE 24-105mm F4 G OSS", "----"].into_iter().enumerate() {
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: 7 + i as u64,
            exif: Some(Exif {
                make: "SONY",
                model: "ILCE-7M4",
                taken: &format!("2024:07:0{} 12:00:00", i + 1),
                orientation: 1,
                gps: None,
                shot: Some(Shot {
                    time: [1, 250],
                    aperture: [4, 1],
                    iso: 100,
                    bias: [0, 1],
                    focal: 24,
                    bracket: false,
                    lens,
                }),
            }),
            ..Default::default()
        });
        fs::write(photos.join(format!("{i}.jpg")), file).unwrap();
    }
    // It has its own numbers.
    sony_photo(&photos.join("2.arw"), raw::Stored::Plain, 1);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let all: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    ui.engine.correct_lenses(all.clone());
    ui.until("the lenses", |ui| ui.lenses == [[1, 1, 1]]);
    let edits = |ui: &Ui| -> Vec<Edit> {
        let photos = &ui.scene.snapshot.photos;
        all.iter().map(|photo| photos.edit(*photo)).collect()
    };
    let corrected = |ui: &Ui| {
        let edits = edits(ui).into_iter();
        edits.filter(|edit| !edit.lens.known.is_none()).count()
    };
    ui.until("one that is corrected", |ui| corrected(ui) == 1);
    let known = edits(&ui).into_iter().find(|edit| !edit.is_none()).unwrap();
    // Pasting its changes to others leaves out what only fits this photo.
    let mut colors = known;
    colors.light.brightness = 20;
    ui.engine.edit(all.clone(), EditChange::Set(colors));
    ui.until("all are brighter", |ui| {
        edits(ui).iter().all(|edit| edit.light.brightness == 20)
    });
    assert_eq!(corrected(&ui), 1);
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the next start", |ui| ui.scene.base.len() == 3);
    assert!(edits(&ui).iter().any(|edit| edit.lens == known.lens));
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn raw_files_of_sony_are_developed() {
    use memories_engine::ExportFormat;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    sony_photo(&photos.join("a.arw"), raw::Stored::Blocks, 1);
    let upright = sony_photo(&photos.join("b.arw"), raw::Stored::Plain, 8);
    // The sensor data ends too early.
    fs::write(photos.join("c.arw"), &upright[..upright.len() / 2]).unwrap();
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 3);
    ui.until_imported(3);
    let known = ui.scene.snapshot.photos.clone();
    let find = |width: u32| (0..3).find(|&row| known.width[row] == width);
    let (a, b) = (find(1200).expect("a"), find(800).expect("b"));
    assert_eq!((known.height[a], known.height[b]), (800, 1200));
    let c = 3 - a - b;
    assert_eq!(known.width[c].max(known.height[c]), 300, "its preview");

    let original = |ui: &mut Ui, row: usize, px: u32| {
        let before = ui.originals.len();
        ui.engine
            .want(vec![want(known.id[row], Source::Original(px))]);
        ui.until("the photo", |ui| ui.originals.len() > before);
        let last = ui.originals.pop().unwrap();
        assert_eq!(last.photo, known.id[row]);
        last
    };
    // The preview is enough as long as it is small on the screen.
    let small = original(&mut ui, a, 300);
    assert_eq!((small.width, small.height, small.full), (300, 200, false));
    let large = original(&mut ui, a, 1200);
    assert_eq!((large.width, large.height, large.full), (1200, 800, true));
    let green = |x: usize, y: usize| large.rgba[(y * 1200 + x) * 4 + 1] as i32;
    let (bright, dark) = (green(30, 30), green(90, 30));
    assert!(
        (bright - 170).abs() < 14 && (dark - 89).abs() < 14,
        "{bright} {dark}"
    );
    // Sharp, which the preview is not.
    assert!((green(56, 30) - green(63, 30)).abs() > 60);
    let turned = original(&mut ui, b, 1200);
    assert_eq!((turned.width, turned.height), (1200, 800));
    assert_eq!(turned.orientation, 8);

    ui.engine
        .export(vec![known.id[b]], ExportFormat::Png, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    let size = memories_ingest::read_metadata(&out.join("b.png")).unwrap();
    assert_eq!((size.width, size.height), (800, 1200));
}

#[test]
fn a_large_photo_opens_as_it_is_in_its_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir(&photos).unwrap();
    // Large enough for the decoder that uses all processors, and a damaged one.
    let file = jpeg(&JpegSpec {
        width: 2700,
        height: 1800,
        seed: 3,
        ..Default::default()
    });
    fs::write(photos.join("a.jpg"), &file).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("the thumbnail", |ui| ui.progress.thumbs_done == 1);
    ui.until_imported(1);
    let photo = ui.scene.snapshot.photos.id[0];
    let expected = memories_codec::image::decode(&file).unwrap();
    let mean = |pixels: &[u8], step: usize| -> [f64; 3] {
        std::array::from_fn(|c| {
            let own = pixels.chunks(step).map(|pixel| pixel[c] as f64);
            own.sum::<f64>() / (pixels.len() / step) as f64
        })
    };
    for (px, size) in [(2700, (2700, 1800)), (1300, (1350, 900)), (600, (675, 450))] {
        ui.originals.clear();
        ui.engine.want(vec![want(photo, Source::Original(px))]);
        ui.until("the photo", |ui| !ui.originals.is_empty());
        let made = &ui.originals[0];
        assert_eq!((made.width, made.height), size);
        // No change of brightness or color is seen when one takes the place of the other.
        let (new, old) = (mean(&made.rgba, 4), mean(&expected.rgb, 3));
        for c in 0..3 {
            assert!((new[c] - old[c]).abs() < 0.6, "{px}: {new:?} and {old:?}");
        }
    }
}

#[test]
fn photos_are_changed_without_changing_their_files() {
    use memories_codec::{edit, image};
    use memories_engine::{Edit, EditChange, ExportFormat, Light};
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    let out = dir.path().join("out");
    fs::create_dir(&photos).unwrap();
    fs::create_dir(&out).unwrap();
    let sized = |seed, width, height, orientation| {
        jpeg(&JpegSpec {
            width,
            height,
            seed,
            exif: Some(Exif {
                make: "Test",
                model: "One",
                taken: "2024:06:03 12:00:00",
                orientation,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        })
    };
    // Stored on its side: 800 x 1200 as it is shown.
    let file = sized(3, 1200, 800, 6);
    fs::write(photos.join("a.jpg"), &file).unwrap();
    // The same picture, smaller, which is hidden behind it.
    let upright = image::decode(&file).unwrap().oriented(6);
    let small = memories_codec::encode::jpeg(&upright.shrunk(400, 600), 90, None).unwrap();
    fs::write(photos.join("a small.jpg"), small).unwrap();
    fs::write(photos.join("b.jpg"), sized(8, 900, 600, 1)).unwrap();
    let before = listing(&photos);

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("the import", |ui| ui.progress.thumbs_done == 3);
    ui.until_imported(2);
    let index = |ui: &Ui, whole| {
        let row = |i: &usize| ui.scene.layout.photos[*i].row as usize;
        let photos = &ui.scene.snapshot.photos;
        (0..2).find(|i| photos.whole(row(i)) == whole).unwrap()
    };
    let a = ui.scene.photo_id(index(&ui, (800, 1200)));
    let shown = |ui: &Ui| ui.scene.photo_size(index(ui, (800, 1200)));
    let files = ui.scene.copies_of(index(&ui, (800, 1200)));
    assert_eq!(files.len(), 2);

    ui.engine.edit(vec![a], EditChange::Turn(true));
    ui.until("the new shape", |ui| shown(ui) == (1200, 800));
    let light = Light {
        gray: true,
        brightness: 40,
        ..Default::default()
    };
    let changes = Edit {
        crop: [0, 0, 32_768, 32_768],
        light,
        ..Edit::default().turned(true)
    };
    ui.engine.edit(vec![a], EditChange::Set(changes));
    ui.until("the crop", |ui| shown(ui) == (600, 400));
    // All files of the picture are changed, because each may be shown one day.
    let edited = &ui.scene.snapshot.photos.edited;
    assert!(edited.len() == 2 && files.iter().all(|f| edited[f].edit == changes));

    // Thumbnail, photo and export show the same.
    let alone = |count: usize, run: &(dyn Fn(usize) + Sync)| (0..count).for_each(run);
    let expected = edit::apply(&upright, &changes, &alone);
    let close = |image: &image::Image, what: &str| {
        let (w, h) = (image.width.min(600), image.height.min(400));
        let (a, b) = (image.shrunk(w, h), expected.shrunk(w, h));
        let far = memories_duplicates::difference(&a, &b).0;
        assert!(far < 4.0, "{what}: {far}");
    };
    let size = ThumbSize::new(256).unwrap();
    let key = {
        let photos = &ui.scene.snapshot.photos;
        photos.picture_key(photos.position(a).unwrap())
    };
    ui.engine.want(vec![want(a, Source::Thumb(size))]);
    ui.until("the thumbnail", |ui| {
        ui.thumbs
            .get(&a)
            .is_some_and(|thumb| thumb.source_key == key)
    });
    let thumb = &ui.thumbs[&a];
    assert_eq!((thumb.width, thumb.height), (256, 171));
    let thumb = memories_codec::bc1::decode(&thumb.bc1, thumb.width, thumb.height);
    close(&thumb, "the thumbnail");
    ui.engine.want(vec![want(a, Source::Original(600))]);
    ui.until("the photo", |ui| !ui.originals.is_empty());
    let made = ui.originals.pop().unwrap();
    assert_eq!((made.width, made.height, made.orientation), (600, 400, 1));
    assert_eq!(made.key, key);
    let rgba = image::Rgba {
        width: made.width,
        height: made.height,
        pixels: made.rgba,
    };
    close(&rgba.to_rgb(), "the photo");
    let mut choices = ui.preferences.clone().unwrap();
    for plain in [false, true] {
        choices.export.plain = plain;
        ui.engine.set_preferences(choices.clone());
        ui.engine.export(vec![a], ExportFormat::Png, out.clone());
    }
    ui.until("the exports", |ui| ui.exported.len() == 2);
    let read = |name: &str| image::decode(&fs::read(out.join(name)).unwrap()).unwrap();
    close(&read("a.png"), "the export");
    assert_eq!(read("a (2).png"), upright);

    // For the editor, all of it.
    ui.engine.plain(a, 1200);
    ui.until("the whole photo", |ui| !ui.plain.is_empty());
    let plain = ui.plain[0].as_ref().unwrap();
    assert_eq!(
        (plain.width, plain.height, plain.orientation),
        (1200, 800, 6)
    );

    // Copies are still found by the photo itself.
    ui.until("no work", |ui| ui.progress.is_idle());
    ui.engine.find_duplicates();
    ui.until("the duplicates", |ui| ui.duplicates_found == [1]);
    ui.engine.show_all_photos();
    ui.engine.search("is:edited");
    ui.until("what is changed", |ui| {
        ui.scene.base.len() == 1 && !ui.scene.duplicates
    });
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 2);

    ui.engine.undo();
    // The setting of the export.
    ui.engine.undo();
    ui.until("undone", |ui| {
        shown(ui) == (1200, 800) || shown(ui) == (600, 400)
    });
    while shown(&ui) != (800, 1200) {
        let now = shown(&ui);
        ui.engine.undo();
        ui.until("one step back", |ui| shown(ui) != now);
    }
    ui.engine.redo();
    ui.until("turned again", |ui| shown(ui) == (1200, 800));
    ui.until("no work", |ui| ui.progress.is_idle());
    drop(ui);

    // It is remembered, with its thumbnails.
    let mut ui = Ui::start(&data);
    ui.until_imported(2);
    assert_eq!(shown(&ui), (1200, 800));
    assert_eq!(ui.progress.thumbs_done, 0);
    ui.engine.edit(vec![a], EditChange::Reset);
    ui.until("the original", |ui| shown(ui) == (800, 1200));
    assert!(ui.scene.snapshot.photos.edited.is_empty());
    assert_eq!(listing(&photos), before, "the files stay as they were");
}
