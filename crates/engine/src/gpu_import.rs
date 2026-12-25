//! Making thumbnails on GPUs, with the CPU as judge and as fallback.
//!
//! Each GPU is tried on the user's own photos first: the CPU makes a few of the
//! same thumbnails, and the GPU is used only if they look alike and it is
//! faster. So a driver bug cannot fill the library with broken images.
//!
//! Imports use their own device on each GPU, apart from the one that draws the
//! window, so submitting work never makes drawing wait for a lock.

use memories_codec::color::Profile;
use memories_codec::jpeg::gpu::Options;
use memories_codec::jpeg::thumbnail::{Photo, Thumbnailer};
use memories_codec::jpeg::{entropy::Scan, Header};
use memories_codec::{bc1, image::Image};
use memories_core::PhotoId;
use memories_gpu::Gpu;
use memories_log::{debug, warn};
use memories_profile::scope;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Batches in progress, so that one is prepared while another runs.
pub const PARALLEL_BATCHES: usize = 2;
pub const BATCH_PHOTOS: usize = 16;
/// Compressed bytes per batch, to limit memory and the length of a batch.
pub const BATCH_BYTES: u64 = 96 << 20;
/// Photos compared with the CPU before a GPU is trusted.
const TRIAL_PHOTOS: usize = 4;
/// A GPU needs a full load to show its speed.
const TIMED_PHOTOS: usize = BATCH_PHOTOS / 2;
/// Lowest similarity of a GPU thumbnail to that of the CPU, in decibels. Both
/// are compressed, which alone accounts for differences of 30 to 35.
const SIMILAR: f64 = 24.0;

/// Which GPUs may make thumbnails.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GpuImport {
    /// None. The CPU does everything.
    Off,
    /// Real ones, if they pass the trial.
    #[default]
    Real,
    /// Software GPUs too, whatever their speed. For tests.
    Any,
}

/// A photo parsed and ready for upload.
pub(crate) struct Prepared {
    pub photo: PhotoId,
    pub header: Header,
    pub scan: Scan,
    pub orientation: u16,
    pub profile: Option<Profile>,
    pub sizes: Vec<(u32, u32)>,
}

struct Importer {
    gpu: Gpu,
    thumbnailer: Thumbnailer,
    /// Passed the trial.
    trusted: AtomicBool,
    /// Failed it, or stopped working.
    given_up: AtomicBool,
}

pub(crate) struct Importers {
    mode: GpuImport,
    opened: OnceLock<Vec<Importer>>,
    /// Indices of GPUs free to take a batch.
    free: Mutex<Vec<usize>>,
    returned: Condvar,
    /// No GPU is left to use.
    off: AtomicBool,
    /// CPU workers, for judging whether a GPU is faster than all of them.
    workers: u32,
}

/// BC1 data of each size, or `None` if the CPU has to make them.
type Made = Vec<Option<Vec<Vec<u8>>>>;

/// How a trial ended.
enum Verdict {
    Trusted,
    /// Correct, but the batch was too small to measure the speed.
    Untimed,
    /// The CPU could not read these photos either.
    Unknown,
    Slower,
    Wrong,
}

impl Importers {
    pub fn new(mode: GpuImport, workers: usize) -> Self {
        Self {
            mode,
            opened: OnceLock::new(),
            free: Mutex::new(Vec::new()),
            returned: Condvar::new(),
            off: AtomicBool::new(mode == GpuImport::Off),
            workers: workers as u32,
        }
    }

    /// Whether preparing photos for a GPU makes sense.
    pub fn usable(&self) -> bool {
        !self.off.load(Relaxed)
    }

    fn open(&self) -> &[Importer] {
        self.opened.get_or_init(|| {
            let wanted = |gpu: &Gpu| self.mode == GpuImport::Any || !gpu.is_software();
            let importers: Vec<Importer> = Gpu::all()
                .into_iter()
                .filter(wanted)
                .take(PARALLEL_BATCHES)
                .filter_map(|gpu| {
                    // A shader that a driver does not accept panics in wgpu.
                    let made = catch_unwind(AssertUnwindSafe(|| Thumbnailer::new(&gpu)));
                    if made.is_err() {
                        warn!("{} does not accept the shaders for imports", gpu.info.name);
                    }
                    Some(Importer {
                        thumbnailer: made.ok()?,
                        gpu,
                        trusted: AtomicBool::new(false),
                        given_up: AtomicBool::new(false),
                    })
                })
                .collect();
            let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
            if importers.is_empty() {
                self.off.store(true, Relaxed);
            } else {
                // With a single GPU, one batch can queue behind the other.
                free.extend((0..PARALLEL_BATCHES).map(|i| i % importers.len()));
            }
            importers
        })
    }

    /// Makes thumbnails of a batch. `cpu` makes those of one photo for the
    /// trial. `report` receives news for the user.
    pub fn run(
        &self,
        photos: &[&Prepared],
        cpu: &dyn Fn(&Prepared) -> Option<Vec<Vec<u8>>>,
        report: &dyn Fn(String),
    ) -> Made {
        let nothing = || photos.iter().map(|_| None).collect();
        let importers = self.open();
        let Some(index) = self.take_turn(importers) else {
            return nothing();
        };
        let importer = &importers[index];
        let name = &importer.gpu.info.name;
        // wgpu reports a lost device or a rejected command by panicking.
        let result = catch_unwind(AssertUnwindSafe(|| {
            let made = importer.make(photos);
            let trusted = importer.trusted.load(Relaxed);
            let verdict = if trusted {
                Verdict::Trusted
            } else {
                self.judge(importer, photos, &made, cpu)
            };
            (made, verdict)
        }));
        let give_up = || importer.given_up.store(true, Relaxed);
        let made = match result {
            Ok((made, Verdict::Trusted)) => {
                if !importer.trusted.swap(true, Relaxed) {
                    report(format!("Thumbnails are made by {name}"));
                }
                made
            }
            Ok((made, Verdict::Untimed)) => made,
            Ok((_, Verdict::Unknown)) => nothing(),
            Ok((made, Verdict::Slower)) => {
                give_up();
                report(format!(
                    "Thumbnails are made by the processor, which is faster than {name}"
                ));
                made
            }
            Ok((_, Verdict::Wrong)) => {
                give_up();
                report(format!("{name} makes wrong thumbnails and is not used"));
                nothing()
            }
            Err(_) => {
                give_up();
                report(format!("{name} failed. The processor makes the thumbnails"));
                nothing()
            }
        };
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        free.push(index);
        drop(free);
        self.returned.notify_one();
        made
    }

    /// Waits for a GPU. `None` if there is none left to use.
    fn take_turn(&self, importers: &[Importer]) -> Option<usize> {
        let _scope = scope("wait for a free GPU");
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let index = loop {
            if !self.usable() {
                return None;
            }
            match free.pop() {
                Some(index) => break index,
                None => {
                    let waited = self.returned.wait(free);
                    free = waited.unwrap_or_else(PoisonError::into_inner);
                }
            }
        };
        // Turns of a GPU that was given up go to another one.
        let good = |i: &usize| !importers[*i].given_up.load(Relaxed);
        let found = Some(index).filter(good);
        let found = found.or_else(|| (0..importers.len()).find(good));
        if found.is_none() {
            self.off.store(true, Relaxed);
            self.returned.notify_all();
        }
        found
    }

    fn judge(
        &self,
        importer: &Importer,
        photos: &[&Prepared],
        made: &Made,
        cpu: &dyn Fn(&Prepared) -> Option<Vec<Vec<u8>>>,
    ) -> Verdict {
        let mut cpu_time = Duration::ZERO;
        let mut compared = 0;
        for (photo, made) in photos.iter().zip(made).take(TRIAL_PHOTOS) {
            let start = Instant::now();
            let Some(expected) = cpu(photo) else { continue };
            cpu_time += start.elapsed();
            compared += 1;
            let Some(made) = made else { continue };
            for ((&(w, h), a), b) in photo.sizes.iter().zip(made).zip(&expected) {
                let similar = similarity(&bc1::decode(a, w, h), &bc1::decode(b, w, h));
                // Tiny images hold too few pixels to judge.
                if w.max(h) >= 32 && similar < SIMILAR {
                    return Verdict::Wrong;
                }
            }
        }
        if compared == 0 {
            return Verdict::Unknown;
        }
        if self.mode == GpuImport::Any {
            return Verdict::Trusted;
        }
        if photos.len() < TIMED_PHOTOS {
            return Verdict::Untimed;
        }
        // Once more for the time: the first run includes compiling shaders.
        let start = Instant::now();
        importer.make(photos);
        let gpu = start.elapsed() / photos.len() as u32;
        if gpu < cpu_time / compared / self.workers {
            Verdict::Trusted
        } else {
            Verdict::Slower
        }
    }
}

impl Importer {
    fn make(&self, photos: &[&Prepared]) -> Made {
        let _scope = scope("GPU: make thumbnails").of(photos.len());
        let batch: Vec<Photo> = photos
            .iter()
            .map(|p| Photo {
                header: &p.header,
                scan: &p.scan,
                orientation: p.orientation,
                profile: p.profile.as_ref(),
                sizes: &p.sizes,
            })
            .collect();
        let pending = self
            .thumbnailer
            .submit(&self.gpu, &batch, Options::default());
        match pending {
            Ok(pending) => {
                let results = pending.wait(&self.gpu).expect("the GPU still works");
                results.into_iter().map(Result::ok).collect()
            }
            Err(error) if photos.len() > 1 => {
                debug!("{} photos in two halves: {error:?}", photos.len());
                let (a, b) = photos.split_at(photos.len() / 2);
                let mut made = self.make(a);
                made.extend(self.make(b));
                made
            }
            Err(_) => vec![None],
        }
    }
}

/// Peak signal-to-noise ratio in decibels.
fn similarity(a: &Image, b: &Image) -> f64 {
    let squares = a.rgb.iter().zip(&b.rgb);
    let sum: f64 = squares.map(|(&a, &b)| (a as f64 - b as f64).powi(2)).sum();
    10.0 * (255.0f64.powi(2) / (sum / a.rgb.len() as f64).max(1e-3)).log10()
}
