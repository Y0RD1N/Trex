//! Coordinates native writes across processes and presents rejected merges.
use anyhow::{bail, Result};
use fs2::FileExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::File,
    path::Path,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

const MARKER_LEN: usize = 11;
const MAX_PREVIEW_BYTES: usize = 3072;

fn slot(path: &Path) -> u8 {
    let key = path.to_string_lossy();
    #[cfg(windows)]
    let key = key.to_lowercase();
    Sha256::digest(key.as_bytes())[0]
}

/// Stable acquisition order avoids deadlocks in patches touching several files.
/// File handles release OS locks on cancellation, process exit, and failure.
pub(crate) fn lock<'a>(
    paths: impl IntoIterator<Item = &'a Path>,
    cancel: &CancellationToken,
) -> Result<Vec<File>> {
    let slots = paths.into_iter().map(slot).collect::<BTreeSet<_>>();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut locked = Vec::with_capacity(slots.len());
    for slot in slots {
        let file = crate::profile::edit_lock_file(slot)?;
        loop {
            if cancel.is_cancelled() {
                bail!("cancelled");
            }
            match FileExt::try_lock_exclusive(&file) {
                Ok(()) => {
                    locked.push(file);
                    break;
                }
                Err(error)
                    if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
                {
                    if Instant::now() >= deadline {
                        bail!("Another Trex session is writing this file. The patch is unchanged; reread it before trying again.");
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(locked)
}

#[derive(Debug, Serialize)]
pub(crate) struct ConflictFile {
    path: String,
    preview: String,
    truncated: bool,
}

#[derive(Debug)]
pub(crate) struct PatchConflict(pub Vec<ConflictFile>);

impl std::fmt::Display for PatchConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The patch is pending because another edit overlaps. No files were written. Read the current file and reconcile the conflicting section before applying a new patch.")
    }
}
impl std::error::Error for PatchConflict {}

fn preview(text: &str, hunks: bool) -> (String, bool) {
    let start = "<".repeat(MARKER_LEN);
    let end = ">".repeat(MARKER_LEN);
    let mut taking = !hunks;
    let mut result = String::new();
    for line in text.split_inclusive('\n') {
        if hunks && line.starts_with(&start) {
            taking = true;
        }
        if taking {
            let remaining = MAX_PREVIEW_BYTES - result.len();
            if line.len() > remaining {
                let mut cut = remaining;
                while !line.is_char_boundary(cut) {
                    cut -= 1;
                }
                result.push_str(&line[..cut]);
                return (result, true);
            }
            result.push_str(line);
        }
        if hunks && line.starts_with(&end) {
            taking = false;
        }
    }
    (result, false)
}

pub(crate) fn merge(
    path: &str,
    base: Option<&str>,
    current: Option<&str>,
    incoming: &str,
    limit: usize,
) -> Result<String, ConflictFile> {
    if base == current {
        return Ok(incoming.into());
    }
    if let (Some(base), Some(current)) = (base, current) {
        let mut options = diffy::MergeOptions::new();
        options
            .set_conflict_style(diffy::ConflictStyle::Diff3)
            .set_conflict_marker_length(MARKER_LEN);
        let (preview, truncated) = match options.merge(base, current, incoming) {
            Ok(merged) if merged.len() <= limit => return Ok(merged),
            Ok(_) => ("The combined file exceeds the size limit.".into(), false),
            Err(conflicted) => preview(&conflicted, true),
        };
        return Err(ConflictFile {
            path: path.into(),
            preview,
            truncated,
        });
    }
    let actual = current.unwrap_or("(file absent)");
    let original = base.unwrap_or("(file absent)");
    let (preview, truncated) = preview(&format!("<<<<<<<<<<< actual\n{actual}\n||||||||||| base\n{original}\n===========\n{incoming}\n>>>>>>>>>>> propuesta\n"), false);
    Err(ConflictFile {
        path: path.into(),
        preview,
        truncated,
    })
}
