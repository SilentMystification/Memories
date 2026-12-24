//! The shader must give exactly the coefficients of the CPU reference.

use memories_codec::jpeg::gpu::{Batch, EntropyDecoder, Failure, File, Options};
use memories_codec::jpeg::{entropy, Header};
use memories_gpu::Gpu;
use memories_testkit::photo::{jpeg, JpegSpec, Sampling};
use memories_testkit::Rng;

fn parse(file: &[u8]) -> Option<(Header, entropy::Scan)> {
    let header = Header::parse(file).ok()?;
    let scan = entropy::Scan::new(&header, file).ok()?;
    Some((header, scan))
}

fn run(
    decoder: &EntropyDecoder,
    gpu: &Gpu,
    files: &[(Header, entropy::Scan)],
    o: Options,
) -> Batch {
    let file = |(header, scan)| File {
        header,
        scan,
        keep: 64,
    };
    let files: Vec<File> = files.iter().map(|(h, s)| file((h, s))).collect();
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let batch = decoder.decode(gpu, &mut encoder, &files, o).unwrap();
    gpu.queue.submit([encoder.finish()]);
    batch
}

fn mixed_batch() -> Vec<(Header, entropy::Scan)> {
    let mut files = Vec::new();
    for sampling in [
        Sampling::S444,
        Sampling::S422,
        Sampling::S420,
        Sampling::Gray,
    ] {
        for restart_interval in [0, 1, 7] {
            for (width, height) in [(1, 1), (17, 33), (320, 200)] {
                files.push(jpeg(&JpegSpec {
                    width,
                    height,
                    sampling,
                    restart_interval,
                    seed: files.len() as u64,
                    quality: 60 + files.len() as u8,
                    ..Default::default()
                }));
            }
        }
    }
    files.iter().map(|file| parse(file).unwrap()).collect()
}

#[test]
fn matches_the_cpu_reference() {
    let Some(gpu) = Gpu::for_test() else { return };
    let decoder = EntropyDecoder::new(&gpu);
    let files = mixed_batch();
    // Tables are numbered with 8 bits, which allows about 60 files at a time.
    for subsequence_bits in [128, 1024, 4096] {
        let expected: Vec<_> = files
            .iter()
            .map(|(header, scan)| entropy::decode(header, scan, subsequence_bits).unwrap())
            .collect();
        let options = Options {
            subsequence_bits,
            sync_passes: expected.iter().map(|e| e.sync_passes).max().unwrap(),
        };
        let results = run(&decoder, &gpu, &files, options).read(&gpu);
        assert_eq!(results.len(), files.len());
        for (i, (expected, result)) in expected.iter().zip(results).enumerate() {
            assert!(
                result.as_ref() == Ok(&expected.blocks),
                "file {i}, {options:?}, {:?}",
                result.err()
            );
        }
    }
}

#[test]
fn one_bad_file_does_not_affect_its_batch() {
    let Some(gpu) = Gpu::for_test() else { return };
    let decoder = EntropyDecoder::new(&gpu);
    let original = jpeg(&JpegSpec {
        width: 200,
        height: 120,
        restart_interval: 5,
        ..Default::default()
    });
    let mut rng = Rng(4);
    let (mut good, mut bad) = (0, 0);
    for _ in 0..12 {
        let mut files = vec![parse(&original).unwrap()];
        while files.len() < 25 {
            let mut file = original.clone();
            let i = rng.below(file.len() as u64) as usize;
            file[i] = rng.next_u64() as u8;
            files.extend(parse(&file));
        }
        let options = Options {
            subsequence_bits: 512,
            sync_passes: 64,
        };
        let results = run(&decoder, &gpu, &files, options).read(&gpu);
        for ((header, scan), result) in files.iter().zip(results) {
            match entropy::decode(header, scan, 512) {
                Ok(expected) => {
                    assert!(result.as_ref() == Ok(&expected.blocks));
                    good += 1;
                }
                Err(_) => {
                    assert_eq!(result.err(), Some(Failure::Malformed));
                    bad += 1;
                }
            }
        }
    }
    assert!(good > 20 && bad > 20, "{good} good, {bad} bad");
}

#[test]
fn too_few_passes_are_reported() {
    let Some(gpu) = Gpu::for_test() else { return };
    let decoder = EntropyDecoder::new(&gpu);
    let file = parse(&jpeg(&JpegSpec::default())).unwrap();
    let options = Options {
        subsequence_bits: 32,
        sync_passes: 1,
    };
    let batch = run(&decoder, &gpu, &[file], options);
    assert_eq!(batch.read(&gpu)[0], Err(Failure::NotSynchronized));
}
