use super::*;

#[test]
fn finds_identical_and_converted_copies() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..6 {
        write_photo(&photos.join(format!("{i}.jpg")), i * 31 + 1, 1 + i as u32);
    }
    fs::create_dir(photos.join("copies")).unwrap();
    fs::copy(photos.join("1.jpg"), photos.join("copies/same.jpg")).unwrap();
    // The third photo, saved again as a smaller PNG without its metadata.
    let original = memories_codec::image::decode(&fs::read(photos.join("3.jpg")).unwrap());
    let small = original.unwrap().shrunk(200, 133);
    let mut encoder = png::Encoder::new(
        fs::File::create(photos.join("copies/other.png")).unwrap(),
        200,
        133,
    );
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&small.rgb).unwrap();
    writer.finish().unwrap();

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 8);
    ui.until("the import", |ui| {
        ui.scene.base.len() == 6 && ui.progress.is_idle()
    });
    ui.engine.find_duplicates();
    ui.until("duplicates", |ui| ui.scene.duplicates);
    assert_eq!(ui.duplicates_found, [2]);
    let mut labels = ui.scene.labels.clone();
    labels.sort();
    assert_eq!(labels, ["Converted", "Duplicates", "Identical"]);
    let shown: Vec<PhotoId> = (0..ui.scene.base.len())
        .map(|i| ui.scene.photo_id(i))
        .collect();
    shown.iter().for_each(|&photo| ui.engine.locate(photo));
    ui.until("paths", |ui| ui.located.len() == 4);
    let mut paths: Vec<_> = ui.located.values().cloned().collect();
    paths.sort();
    let expected = ["1.jpg", "3.jpg", "copies/other.png", "copies/same.jpg"];
    assert_eq!(paths, expected.map(|path| photos.join(path)));

    ui.engine.show_all_photos();
    ui.until("all photos", |ui| !ui.scene.duplicates);
    assert_eq!(ui.scene.base.len(), 6, "every picture is shown once");

    // Finding none is a result as well, not a problem.
    ui.engine.remove_folder(ui.scene.snapshot.folders[0].id);
    ui.engine.find_duplicates();
    ui.until("no duplicates", |ui| ui.duplicates_found == [2, 0]);
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn exposures_of_the_same_scene_are_one_picture() {
    use memories_testkit::exif::Shot;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    write_photo(&photos.join("0.jpg"), 3, 1);
    // From the middle to both sides, as cameras do it.
    let shots = [(250, 0), (500, -1), (125, 1), (1000, -2), (60, 2)];
    for (i, (time, bias)) in shots.into_iter().enumerate() {
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: 7,
            exif: Some(Exif {
                make: "SONY",
                model: "ILCE-7M4",
                taken: &format!("2024:07:01 12:00:0{}", i / 3),
                orientation: 1,
                gps: None,
                shot: Some(Shot {
                    time: [1, time],
                    aperture: [8, 1],
                    iso: 100,
                    bias: [bias, 1],
                    focal: 24,
                    bracket: true,
                    lens: "FE 24-105mm F4 G OSS",
                }),
            }),
            ..Default::default()
        });
        fs::write(photos.join(format!("DSC0100{i}.jpg")), file).unwrap();
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("one picture for all five", |ui| {
        ui.scene.snapshot.photos.len() == 6 && ui.scene.base.len() == 2 && ui.progress.is_idle()
    });
    assert_eq!(ui.scene.brackets.len(), 1);
    assert!(ui.scene.bursts.is_empty());
    let (shown, all) = ui.scene.brackets.iter().next().unwrap();
    let (shown, all) = (*shown, all.clone());
    let columns = &ui.scene.snapshot.photos;
    let biases: Vec<i16> = all
        .iter()
        .map(|photo| columns.shot[columns.position(*photo).unwrap()].bias)
        .collect();
    assert_eq!(biases, [-200, -100, 0, 100, 200]);
    assert_eq!(shown, all[2]);
    let lens = columns.lens[columns.position(shown).unwrap()];
    let lenses = &ui.scene.snapshot.lenses;
    assert!(lenses
        .iter()
        .any(|known| known.id == lens && known.name.starts_with("FE 24")));

    // They look the same here, and still nobody is asked whether they are.
    ui.until("thumbnails on the disk", |ui| {
        let prints = &ui.scene.snapshot.photos.fingerprint;
        prints.iter().all(|print| *print != 0)
    });
    ui.engine.find_duplicates();
    ui.until("the search", |ui| ui.duplicates_found == [0]);
    assert!(ui.scene.snapshot.photos.pairs.is_empty());
    // The user picks another one.
    ui.engine.assign(vec![all[4]], "Flag", "Picked");
    ui.until("the picked one", |ui| {
        ui.scene.brackets.contains_key(&all[4])
    });
    assert_eq!(ui.scene.base.len(), 2);
}

#[test]
fn merged_exposures_are_shown_instead_of_the_photo() {
    use memories_codec::{encode, image::decode, image::Image};
    use memories_engine::{EditChange, Rgba};
    use memories_testkit::exif::Shot;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    let rgb = memories_testkit::photo::rgb_pixels(600, 400, 5);
    for (i, steps) in [0, -2, 2].into_iter().enumerate() {
        let mut image = Image::new(600, 400);
        for (to, from) in image.rgb.iter_mut().zip(&rgb) {
            let light = (*from as f32 / 255.0).powf(2.2) * 2f32.powi(steps);
            *to = (light.min(1.0).powf(1.0 / 2.2) * 255.0) as u8;
        }
        let exif = Exif {
            make: "SONY",
            model: "ILCE-7M4",
            taken: "2024:07:01 12:00:00",
            orientation: 1,
            gps: None,
            shot: Some(Shot {
                time: [1, 1000 >> (steps + 2)],
                aperture: [8, 1],
                iso: 100,
                bias: [steps, 1],
                focal: 24,
                bracket: true,
                lens: "FE 24-105mm F4 G OSS",
            }),
        };
        let exif = exif.to_app1();
        let file = encode::jpeg(&image, 92, None).unwrap();
        let length = (exif.len() as u16 + 2).to_be_bytes();
        let parts = [&[0xFF, 0xD8, 0xFF, 0xE1], &length[..], &exif, &file[2..]];
        fs::write(photos.join(format!("DSC0100{i}.jpg")), parts.concat()).unwrap();
    }
    let files = || -> Vec<Vec<u8>> {
        let read = |i| fs::read(photos.join(format!("DSC0100{i}.jpg"))).unwrap();
        (0..3).map(read).collect()
    };
    let before = files();

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("the series", |ui| {
        ui.scene.brackets.len() == 1 && ui.progress.thumbs_done == 3 && ui.progress.is_idle()
    });
    let shown = *ui.scene.brackets.keys().next().unwrap();
    let look = |ui: &mut Ui| {
        ui.originals.clear();
        ui.engine.want(vec![want(shown, Source::Original(600))]);
        ui.until("original", |ui| !ui.originals.is_empty());
        ui.engine.want(Vec::new());
        ui.originals.pop().unwrap().rgba.clone()
    };
    // How much of it is white or black.
    let lost = |rgba: &[u8]| {
        let pixels = rgba.as_chunks::<4>().0;
        let ends = pixels.iter().filter(|[r, g, b, _]| {
            [r, g, b].iter().all(|v| **v >= 250) || [r, g, b].iter().all(|v| **v < 12)
        });
        ends.count() * 1000 / pixels.len()
    };
    let plain = look(&mut ui);
    ui.engine.merge(vec![shown]);
    let merged = |ui: &Ui| ui.scene.snapshot.photos.edit(shown).merged;
    ui.until("the merged picture", |ui| {
        merged(ui) && ui.progress.is_idle()
    });
    assert_eq!(ui.problems, Vec::<String>::new());
    assert_eq!(ui.scene.base.len(), 1, "still one picture");
    let first = look(&mut ui);
    assert!(first != plain && first.len() == plain.len());
    assert!(
        lost(&first) <= lost(&plain),
        "{} {}",
        lost(&first),
        lost(&plain)
    );
    assert_eq!(fs::read_dir(data.join("merged")).unwrap().count(), 1);

    // It can be changed like any photo, and exported.
    ui.engine.edit(vec![shown], EditChange::Turn(true));
    ui.until("it is turned", |ui| {
        ui.scene.snapshot.photos.edit(shown).turns == 1
    });
    assert!(merged(&ui));
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let format = memories_engine::ExportFormat::Jpeg;
    ui.engine.export(vec![shown], format, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    let file = fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
    let exported = decode(&fs::read(file).unwrap()).unwrap();
    assert_eq!((exported.width, exported.height), (400, 600));
    let back = Rgba::from(&exported.oriented(8));
    let far = |other: &[u8]| {
        let all = back.pixels.iter().zip(other);
        all.map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() / other.len() as u64
    };
    assert!(
        far(&first) < 6 && far(&first) < far(&plain),
        "{} {}",
        far(&first),
        far(&plain)
    );

    // Undone and done again, and still there after the next start.
    ui.engine.undo();
    ui.engine.undo();
    ui.until("the photo itself", |ui| !merged(ui));
    assert_eq!(look(&mut ui), plain);
    ui.engine.edit(vec![shown], EditChange::Merged(true));
    ui.until("merged again", merged);
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the next start", |ui| ui.scene.base.len() == 1);
    assert!(merged(&ui));
    assert_eq!(look(&mut ui), first);
    assert!(files() == before, "no file was changed");
}

#[test]
fn the_user_decides_about_what_may_be_the_same_picture() {
    use memories_codec::image::{decode, Image};
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    let path = |name: &str| photos.join(name);
    for i in 0..5 {
        write_photo(&path(&format!("IMG_000{i}.jpg")), i * 31 + 1, 1 + i as u32);
    }
    let original = |i: u32| decode(&fs::read(path(&format!("IMG_000{i}.jpg"))).unwrap()).unwrap();
    // A part of the second one, and the fourth one turned. Neither says anything about itself.
    let whole = original(1);
    let mut part = Image::new(270, 180);
    for (y, row) in part.rgb.chunks_mut(270 * 3).enumerate() {
        let from = ((y + 12) * 300 + 20) * 3;
        row.copy_from_slice(&whole.rgb[from..from + 270 * 3]);
    }
    write_png(&path("IMG_0001-edited.png"), &part);
    write_png(&path("turned.png"), &original(3).oriented(6));

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails on the disk", |ui| {
        let prints = &ui.scene.snapshot.photos.fingerprint;
        prints.len() == 7 && prints.iter().all(|print| *print != 0)
    });
    ui.engine.find_duplicates();
    ui.until("the search", |ui| {
        ui.duplicates_found == [0] && !ui.scene.snapshot.photos.pairs.is_empty()
    });
    let pairs = ui.scene.snapshot.photos.pairs.clone();
    for photo in ui.scene.snapshot.photos.id.iter() {
        ui.engine.locate(*photo);
    }
    ui.until("paths", |ui| ui.located.len() == 7);
    let id = |ui: &Ui, name: &str| {
        let mut all = ui.located.iter();
        *all.find(|(_, own)| **own == path(name)).unwrap().0
    };
    let ordered = |a: PhotoId, b: PhotoId| (a.min(b), a.max(b));
    let cropped = ordered(id(&ui, "IMG_0001.jpg"), id(&ui, "IMG_0001-edited.png"));
    let turned = ordered(id(&ui, "IMG_0003.jpg"), id(&ui, "turned.png"));
    let mut expected = [cropped, turned];
    expected.sort();
    assert_eq!(pairs.keys().copied().collect::<Vec<_>>(), expected);
    assert!(pairs.values().all(|pair| pair.likely > 80), "{pairs:?}");
    // Nothing was joined by itself.
    assert_eq!(ui.scene.base.len(), 7);

    for (a, b) in [cropped, turned, (cropped.0, turned.1)] {
        ui.engine.compare([a, b]);
    }
    ui.until("the differences", |ui| ui.compared.len() == 3);
    let find = |(a, b)| ui.compared.iter().find(|c| c.photos == [a, b]).unwrap();
    let light = |pair| {
        let image = find(pair).negative.clone().unwrap();
        let sum: u64 = image.pixels.iter().map(|v| *v as u64).sum();
        sum / image.pixels.len() as u64
    };
    let what = |pair| {
        let seen = find(pair);
        (seen.turned, seen.mirrored, seen.cropped)
    };
    assert_eq!(
        (what(cropped), what(turned)),
        ((false, false, true), (true, false, false))
    );
    let all = [cropped, turned, (cropped.0, turned.1)].map(light);
    assert!(all[0] > 240 && all[1] > 240 && all[2] < 225, "{all:?}");

    ui.engine.tell_same([turned.0, turned.1], Some(false));
    ui.engine.tell_same([cropped.0, cropped.1], Some(true));
    ui.until("they are copies", |ui| ui.scene.base.len() == 6);
    let photos = &ui.scene.snapshot.photos;
    let picture = |photo| photos.picture[photos.position(photo).unwrap()];
    assert!(picture(cropped.0) != 0 && picture(cropped.0) == picture(cropped.1));
    assert_eq!((picture(turned.0), picture(turned.1)), (0, 0));
    // Another search asks nothing again.
    ui.engine.find_duplicates();
    ui.until("the second search", |ui| ui.duplicates_found == [0, 1]);
    let told = |ui: &Ui| {
        let pairs = ui.scene.snapshot.photos.pairs.clone();
        pairs.values().map(|pair| pair.same).collect::<Vec<_>>()
    };
    assert_eq!(told(&ui).len(), 2);
    assert!(told(&ui).iter().all(Option::is_some));
    ui.engine.show_all_photos();
    // It can be taken back.
    ui.engine.tell_same([cropped.0, cropped.1], None);
    ui.until("they are apart", |ui| {
        !ui.scene.duplicates && ui.scene.base.len() == 7
    });
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn identical_files_are_shown_once() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..4 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1);
    }
    for name in ["x.jpg", "y.jpg"] {
        fs::copy(photos.join("2.jpg"), photos.join(name)).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 6);
    ui.until("one of each", |ui| {
        ui.scene.base.len() == 4 && ui.scene.copies.contains(&3) && ui.progress.is_idle()
    });
    let index = (0..4)
        .find(|&i| ui.scene.copies[i] == 3)
        .expect("one with copies");
    assert_eq!(ui.scene.copies.iter().sum::<u32>(), 6);
    let copies = ui.scene.copies_of(index);
    assert_eq!(copies.len(), 3);
    assert_eq!(ui.scene.photo_id(index), copies[0]);

    // All of them can be seen in a view, and one takes the place of another.
    let view = View {
        title: "Copies".into(),
        photos: copies.clone(),
        value: None,
        criteria: Vec::new(),
    };
    ui.engine.open_view(1, view);
    ui.until("the copies", |ui| {
        ui.views.get(&1).is_some_and(|v| v.base.len() == 3)
    });
    ui.engine.locate(copies[0]);
    ui.until("the path", |ui| ui.located.contains_key(&copies[0]));
    fs::remove_file(&ui.located[&copies[0]]).unwrap();
    ui.engine.rescan();
    ui.until("the next copy", |ui| {
        ui.scene.copies.iter().sum::<u32>() == 5 && ui.scene.base.len() == 4
    });
}

#[test]
fn the_best_version_of_a_picture_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..4 {
        write_photo(&photos.join(format!("{i}.jpg")), 40 + i, 1 + i as u32);
    }
    let decode = |name: &str| {
        let file = fs::read(photos.join(name)).unwrap();
        memories_codec::image::decode(&file).unwrap()
    };
    // Photo 1 as a larger picture that lost its date, as after editing, and
    // photo 2 as a smaller one.
    let small = decode("1.jpg");
    let mut large = memories_codec::image::Image::new(small.width * 2, small.height * 2);
    for (i, pixel) in large.rgb.chunks_mut(3).enumerate() {
        let (x, y) = (
            i as u32 % (small.width * 2) / 2,
            i as u32 / (small.width * 2) / 2,
        );
        let at = ((y * small.width + x) * 3) as usize;
        pixel.copy_from_slice(&small.rgb[at..at + 3]);
    }
    let save = |name: &str, image: &memories_codec::image::Image| {
        let file = fs::File::create(photos.join(name)).unwrap();
        let mut encoder = png::Encoder::new(file, image.width, image.height);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&image.rgb).unwrap();
        writer.finish().unwrap();
    };
    save("large.png", &large);
    save("small.png", &decode("2.jpg").shrunk(150, 100));

    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 6);
    // Without being asked.
    ui.until("one of each", |ui| ui.scene.base.len() == 4);
    let mut shown = Vec::new();
    for index in 0..4 {
        let copies = ui.scene.copies_of(index);
        assert_eq!(copies.len() as u32, ui.scene.copies[index]);
        assert_eq!(copies[0], ui.scene.photo_id(index));
        if copies.len() == 2 {
            assert!(!ui.scene.is_identical(index));
            shown.push(ui.scene.photo_size(index));
            ui.engine.locate(copies[0]);
        }
    }
    shown.sort_unstable();
    assert_eq!(shown, [(300, 200), (600, 400)]);
    ui.until("the paths", |ui| ui.located.len() == 2);
    let mut names: Vec<_> = ui
        .located
        .values()
        .map(|p| p.file_name().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["2.jpg", "large.png"]);
    // The large one took the date of its copy, so no group is without one.
    assert!(!ui
        .scene
        .labels
        .iter()
        .any(|label| label.contains("Unknown")));

    // Without the best version the other one is back.
    fs::remove_file(photos.join("large.png")).unwrap();
    ui.engine.rescan();
    ui.until("the smaller one", |ui| {
        ui.scene.base.len() == 4 && ui.scene.copies.iter().sum::<u32>() == 5
    });
    assert!((0..4).all(|index| ui.scene.photo_size(index) == (300, 200)));
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn damaged_files_give_way_to_the_next_best() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    three_versions(&photos);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("one picture", |ui| {
        ui.scene.base.len() == 1 && ui.scene.copies[0] == 3
    });
    assert_eq!(ui.scene.photo_size(0), (600, 400));
    assert_eq!(trouble(&ui), None);

    // Nobody knows about the damage until the photo is opened. The next best
    // file is shown at once, and takes its place.
    let break_png = |file: &mut Vec<u8>| {
        let middle = file.len() / 2;
        file[middle..middle + 40].fill(0x55);
    };
    let best = ui.scene.photo_id(0);
    damage(&photos.join("large.png"), break_png);
    ui.engine.want(vec![want(best, Source::Original(600))]);
    ui.until("the substitute", |ui| !ui.originals.is_empty());
    let shown = &ui.originals[0];
    assert_eq!((shown.photo, shown.substitute), (best, true));
    assert_eq!((shown.width, shown.height), (450, 300));
    ui.until("the middle one", |ui| ui.scene.photo_size(0) == (450, 300));
    assert_eq!(trouble(&ui), Some(Trouble::OtherDamaged));
    assert_eq!(ui.scene.copies, [3], "all are still known");

    // Damage that a scan notices. The file is still known as the same picture.
    let middle = photos.join("middle.png");
    let mut file = fs::read(&middle).unwrap();
    break_png(&mut file);
    file.push(0);
    fs::write(&middle, file).unwrap();
    ui.engine.rescan();
    ui.until("the small one", |ui| ui.scene.photo_size(0) == (300, 200));
    assert_eq!(ui.scene.copies, [3]);

    // Not even its header is left, which nobody has to open to find out.
    fs::write(&middle, b"broken").unwrap();
    ui.engine.rescan();
    ui.until("the scan", |ui| ui.progress.failed > 0);
    assert_eq!(ui.scene.photo_size(0), (300, 200));

    // The last one is gone too. What was seen before stays visible.
    let last = ui.scene.photo_id(0);
    fs::remove_file(photos.join("small.png")).unwrap();
    ui.originals.clear();
    ui.engine.want(vec![want(last, Source::Original(300))]);
    ui.until("nothing left", |ui| ui.unreadable.contains(&last));
    ui.until("a damaged one", |ui| ui.scene.photo_size(0) == (600, 400));
    assert_eq!(trouble(&ui), Some(Trouble::Damaged));
    assert!(ui.originals.is_empty());
    let shown = ui.scene.photo_id(0);
    let thumb = want(shown, Source::Thumb(ThumbSize::new(256).unwrap()));
    ui.engine.want(vec![thumb]);
    ui.until("a thumbnail", |ui| ui.thumbs.contains_key(&shown));
    assert_eq!(ui.problems, Vec::<String>::new(), "no messages about it");
}

#[test]
fn a_repaired_file_is_the_best_again() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    three_versions(&photos);
    let large = photos.join("large.png");
    let good = fs::read(&large).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("one picture", |ui| {
        ui.scene.base.len() == 1 && ui.scene.copies[0] == 3
    });
    let best = ui.scene.photo_id(0);
    damage(&large, |file| file.truncate(file.len() / 2));
    ui.engine.want(vec![want(best, Source::Original(600))]);
    ui.until("the middle one", |ui| ui.scene.photo_size(0) == (450, 300));
    // Restored from a backup, with the date it had.
    damage(&large, |file| file.clone_from(&good));
    ui.engine.rescan();
    ui.until("the large one", |ui| ui.scene.photo_size(0) == (600, 400));
    assert_eq!(trouble(&ui), None);

    // A file without a readable header is noticed by the scan.
    fs::write(&large, b"broken").unwrap();
    ui.engine.rescan();
    ui.until("the middle one", |ui| ui.scene.photo_size(0) == (450, 300));
    assert_eq!(trouble(&ui), Some(Trouble::OtherDamaged));
    fs::write(&large, &good).unwrap();
    ui.engine.rescan();
    ui.until("the large one", |ui| ui.scene.photo_size(0) == (600, 400));

    // Missing files are noticed when they are opened, too.
    fs::remove_file(&large).unwrap();
    ui.engine.want(Vec::new());
    ui.engine.want(vec![want(best, Source::Original(600))]);
    ui.until("the middle one", |ui| ui.scene.photo_size(0) == (450, 300));
    assert_eq!(trouble(&ui), Some(Trouble::LargerMissing));
    // Another search does not forget what it was.
    ui.engine.find_duplicates();
    ui.until("the search", |ui| ui.scene.duplicates);
    assert_eq!(ui.scene.base.len(), 2, "only files that exist");
    ui.engine.show_all_photos();
    ui.until("all photos", |ui| !ui.scene.duplicates);
    assert_eq!(trouble(&ui), Some(Trouble::LargerMissing));
}

#[test]
fn damage_that_decoders_ignore_is_found_among_copies() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 5, 1);
    let mut file = fs::read(photos.join("a.jpg")).unwrap();
    // Only the lowest rows. With more, it would hardly be the same picture.
    let start = file.len() * 97 / 100;
    file[start..start + 60].fill(0);
    // The damaged one is older in the catalog, and otherwise just as good.
    fs::rename(photos.join("a.jpg"), photos.join("b.jpg")).unwrap();
    fs::write(photos.join("a.jpg"), file).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("the good one", |ui| {
        ui.scene.base.len() == 1 && trouble(ui) == Some(Trouble::OtherDamaged) && ui.damaged == [1]
    });
    let shown = ui.scene.photo_id(0);
    ui.engine.locate(shown);
    ui.until("the path", |ui| ui.located.contains_key(&shown));
    assert_eq!(ui.located[&shown], photos.join("b.jpg"));
}

#[test]
fn a_copy_that_gets_damaged_is_still_known_as_one() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 5, 1);
    fs::copy(photos.join("a.jpg"), photos.join("b.jpg")).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("the import", |ui| {
        ui.scene.base.len() == 1 && ui.scene.snapshot.photos.picture.iter().all(|p| *p != 0)
    });
    let shown = ui.scene.photo_id(0);
    ui.engine.locate(shown);
    ui.until("the path", |ui| ui.located.contains_key(&shown));
    // Half of the picture is lost, so by its looks it is another one now.
    let path = &ui.located[&shown];
    let file = fs::read(path).unwrap();
    fs::write(path, &file[..file.len() / 2]).unwrap();
    ui.engine.rescan();
    ui.until("the other one", |ui| {
        ui.scene.photo_id(0) != shown && trouble(ui) == Some(Trouble::OtherDamaged)
    });
    assert_eq!((ui.scene.base.len(), ui.scene.copies[0]), (1, 2));
}

#[test]
fn shots_of_the_same_second_are_no_copies() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir_all(&photos).unwrap();
    // The same picture each time, as two shots can look on a tripod.
    let write = |name: &str, width: u16, quality: u8| {
        let file = jpeg(&JpegSpec {
            width,
            height: width * 2 / 3,
            seed: 5,
            quality,
            exif: Some(Exif {
                make: "Sony",
                model: "A7",
                taken: "2024:06:03 12:00:01",
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        fs::write(photos.join(name), file).unwrap();
    };
    write("DSC1.jpg", 900, 95);
    write("DSC2.jpg", 900, 94);
    // A smaller copy of the first, as a messenger makes it.
    let first = fs::read(photos.join("DSC1.jpg")).unwrap();
    let small = memories_codec::image::decode(&first)
        .unwrap()
        .shrunk(450, 300);
    let small = memories_codec::encode::jpeg(&small, 80, None).unwrap();
    fs::write(photos.join("small.jpg"), small).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| {
        ui.progress.thumbs_done == 3 && ui.progress.is_idle()
    });
    ui.engine.find_duplicates();
    ui.until("the search", |ui| ui.duplicates_found == [1]);
    ui.engine.show_all_photos();
    ui.until("two pictures", |ui| {
        !ui.scene.duplicates && ui.scene.base.len() == 2
    });
    let mut copies = ui.scene.copies.clone();
    copies.sort();
    assert_eq!(copies, [1, 2], "the small one belongs to one of the two");
}
