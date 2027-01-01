//! Copies for other programs.

use super::*;

impl Context {
    pub(super) fn export(&self, photo: PhotoId, how: &Export) -> Result<(), String> {
        let path = self.catalog.photo_path(photo);
        let path = path.map_err(|error| error.to_string())?;
        let snapshot = self.catalog.snapshot();
        let row = snapshot.photos.position(photo);
        let taken = row.map(|row| snapshot.photos.taken[row]);
        let folders = snapshot.folders.iter().map(|folder| folder.path.as_path());
        let named = |error: String| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            format!("{name}: {error}")
        };
        if is_video_file(&path) {
            return Err(named("it is a video".into()));
        }
        if let Some(reason) = export::refusal(&how.folder, &path, folders) {
            return Err(reason);
        }
        let file = read_once(&path).ok_or_else(|| named("it cannot be opened".into()))?;
        let longest = match how.longest {
            0 => u32::MAX,
            pixels => pixels,
        };
        let edit = match how.plain {
            true => Edit::default(),
            false => snapshot.photos.edit(photo),
        };
        let whole = row.map_or((0, 0), |row| snapshot.photos.whole(row));
        let taken = taken.filter(|at| *at != NO_DATE);
        // A JPEG that stays as it is must not lose quality by being compressed again. Only
        // less quality than it has, to make it smaller, is a reason to.
        let fits = longest == u32::MAX || whole != (0, 0) && whole.0.max(whole.1) <= longest;
        let jpeg = file.starts_with(&[0xFF, 0xD8]);
        let smaller = quality_of_jpeg(&file).is_some_and(|has| how.quality < has);
        if how.format == ExportFormat::Jpeg && jpeg && edit.is_none() && fits && !smaller {
            return export::write_unchanged(&file, &path, how).map_err(named);
        }
        let longest = longest_for(&edit, whole, longest);
        let merged = edit.merged.then(|| self.merged(photo)).flatten();
        let decoded = merged.and_then(|merged| decode(&merged, longest));
        let decoded = decoded.or_else(|| decode(&file, longest));
        drop(file);
        let mut decoded = decoded.ok_or_else(|| named("it cannot be read".into()))?;
        if let Some(profile) = &decoded.profile {
            profile.apply(&mut decoded.image);
        }
        if !edit.is_none() {
            decoded.image = edited(&decoded.image, &edit);
        }
        export::write(decoded.image, &path, taken, how).map_err(named)
    }

    /// Files to paste elsewhere, with their sizes.
    pub(super) fn as_jpeg(
        &self,
        photos: &[PhotoId],
        how: &Export,
        cancelled: &dyn Fn() -> bool,
    ) -> Vec<(PathBuf, u64)> {
        let mut problem = export::prepare(&how.folder).err().map(|e| e.to_string());
        let known = self.catalog.snapshot().photos;
        let mut own = Vec::new();
        for (done, &photo) in photos.iter().enumerate() {
            if cancelled() || problem.is_some() {
                break;
            }
            self.done(Command::Converting([photos.len() - done, photos.len()]));
            let Ok(path) = self.catalog.photo_path(photo) else {
                continue;
            };
            self.begins(&path);
            let ending = path.extension().unwrap_or_default().to_ascii_lowercase();
            if ["jpg", "jpeg", "jpe", "jfif"]
                .iter()
                .any(|jpeg| ending == *jpeg)
                && known.edit(photo).is_none()
            {
                if !path.is_file() {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    problem = Some(format!("{name}: it cannot be opened"));
                }
                own.push(path);
                continue;
            }
            let made = guarded(|| Some(self.export(photo, how)));
            problem = made
                .unwrap_or_else(|| Err("it cannot be read".into()))
                .err();
        }
        self.done(Command::Converting([0; 2]));
        if let Some(why) = problem {
            self.event(Event::Problem(format!("Not everything was copied: {why}")));
        }
        let made = std::fs::read_dir(&how.folder)
            .into_iter()
            .flatten()
            .flatten();
        let mut made: Vec<PathBuf> = made.map(|file| file.path()).collect();
        made.sort();
        let all = own.into_iter().chain(made);
        all.filter_map(|path| Some((path.clone(), std::fs::metadata(path).ok()?.len())))
            .collect()
    }
}
