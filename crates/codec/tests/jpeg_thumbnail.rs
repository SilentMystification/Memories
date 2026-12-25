//! Thumbnails from the GPU must look like those from the CPU.

use memories_codec::bc1;
use memories_codec::color::Profile;
use memories_codec::image::{self, Image};
use memories_codec::jpeg::gpu::{Failure, Options};
use memories_codec::jpeg::thumbnail::{Photo, Thumbnailer};
use memories_codec::jpeg::{entropy::Scan, Header};
use memories_core::ThumbSize;
use memories_gpu::Gpu;
use memories_testkit::photo::{jpeg, JpegSpec, Sampling};

struct Input {
    name: String,
    header: Header,
    scan: Scan,
    orientation: u16,
    profile: Option<Profile>,
    sizes: Vec<(u32, u32)>,
    expected: Vec<Vec<u8>>,
}

fn input(spec: &JpegSpec, orientation: u16, max: u32) -> Input {
    with_profile(spec, orientation, max, None)
}

fn with_profile(spec: &JpegSpec, orientation: u16, max: u32, profile: Option<Profile>) -> Input {
    let file = jpeg(spec);
    let header = Header::parse(&file).unwrap();
    let scan = Scan::new(&header, &file).unwrap();
    let decoded = image::decode(&file).unwrap().oriented(orientation);
    let max = ThumbSize::new(max).unwrap();
    let mut sizes: Vec<_> = max
        .ladder()
        .map(|s| s.fit(decoded.width, decoded.height))
        .collect();
    sizes.dedup();
    Input {
        name: format!(
            "{}x{} {:?} orientation {orientation}",
            spec.width, spec.height, spec.sampling
        ),
        expected: image::thumbnails(&decoded, &sizes, profile.as_ref()),
        header,
        scan,
        orientation,
        profile,
        sizes,
    }
}

fn psnr(a: &Image, b: &Image) -> f64 {
    let squares = a.rgb.iter().zip(&b.rgb);
    let sum: f64 = squares.map(|(&a, &b)| (a as f64 - b as f64).powi(2)).sum();
    10.0 * (255.0f64.powi(2) / (sum / a.rgb.len() as f64).max(1e-3)).log10()
}

fn photo(input: &Input) -> Photo<'_> {
    Photo {
        header: &input.header,
        scan: &input.scan,
        orientation: input.orientation,
        profile: input.profile.as_ref(),
        sizes: &input.sizes,
    }
}

#[test]
fn matches_the_cpu() {
    let Some(gpu) = Gpu::for_test() else { return };
    let thumbnailer = Thumbnailer::new(&gpu);
    let mut inputs = Vec::new();
    for sampling in [
        Sampling::S444,
        Sampling::S422,
        Sampling::S420,
        Sampling::Gray,
    ] {
        // Decoded at 1/8, 1/4, 1/2 and full size, some with partial blocks.
        for (width, height) in [(2100, 1403), (1000, 750), (333, 501), (130, 90), (9, 5)] {
            let spec = JpegSpec {
                width,
                height,
                sampling,
                ..Default::default()
            };
            inputs.push(input(&spec, 1, 256));
        }
    }
    for orientation in 2..=8 {
        let spec = JpegSpec {
            width: 700,
            height: 420,
            restart_interval: 9,
            ..Default::default()
        };
        inputs.push(input(&spec, orientation, 128));
    }
    // Another color space, beside photos without one.
    let spec = JpegSpec {
        width: 800,
        height: 600,
        ..Default::default()
    };
    let plain = input(&spec, 1, 256);
    let adobe = with_profile(&spec, 1, 256, Profile::adobe_rgb());
    assert_ne!(plain.expected, adobe.expected);
    inputs.extend([adobe, plain]);
    let photos: Vec<Photo> = inputs.iter().map(photo).collect();
    let pending = thumbnailer.submit(&gpu, &photos, Options::default());
    let results = pending.unwrap().wait(&gpu).unwrap();
    assert_eq!(results.len(), inputs.len());
    let mut worst = f64::MAX;
    for (input, result) in inputs.iter().zip(results) {
        let images = result.unwrap();
        assert_eq!(images.len(), input.sizes.len());
        for ((&(w, h), actual), expected) in input.sizes.iter().zip(&images).zip(&input.expected) {
            assert_eq!(actual.len(), expected.len());
            let quality = psnr(&bc1::decode(actual, w, h), &bc1::decode(expected, w, h));
            println!("{}: {w}x{h} {quality:.1} dB", input.name);
            worst = worst.min(quality);
        }
    }
    println!("worst: {worst:.1} dB");
    assert!(worst > 28.0);
}

#[test]
fn a_damaged_photo_does_not_affect_others() {
    let Some(gpu) = Gpu::for_test() else { return };
    let thumbnailer = Thumbnailer::new(&gpu);
    let spec = JpegSpec::default();
    let good = input(&spec, 1, 256);
    let mut file = jpeg(&spec);
    let middle = file.len() / 2;
    file[middle..middle + 40].fill(0x55);
    let header = Header::parse(&file).unwrap();
    let scan = Scan::new(&header, &file).unwrap();
    let bad = Photo {
        header: &header,
        scan: &scan,
        orientation: 1,
        profile: None,
        sizes: &good.sizes,
    };
    let alone = thumbnailer.submit(&gpu, &[photo(&good)], Options::default());
    let alone = alone.unwrap().wait(&gpu).unwrap().remove(0).unwrap();
    let photos = [photo(&good), bad, photo(&good)];
    let batch = thumbnailer.submit(&gpu, &photos, Options::default());
    let results = batch.unwrap().wait(&gpu).unwrap();
    assert_eq!(results[0].as_ref(), Ok(&alone));
    assert!(matches!(results[1], Err(Failure::Malformed)));
    assert_eq!(results[2].as_ref(), Ok(&alone));
}
