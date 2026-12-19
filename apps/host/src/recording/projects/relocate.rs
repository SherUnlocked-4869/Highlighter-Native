//! Called by the retiring host after shutting down recording and UI writers.
//! The existing backup format deliberately excludes project files. Preserve
//! the current library when either a move or restore changes the data root.
use super::*;
use crate::settings::data::backup::Stage;
use std::collections::HashSet;
use store::{ARCHIVES, EDITS, SAVE, directory};

const TRACKS: &str = "RecordingTracks";

pub(crate) fn preserve_projects(root: &Path, stage: &mut Stage) -> Result<(), &'static str> {
    let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
    copy_library(root, stage)
}

pub(super) fn copy_library(root: &Path, stage: &mut Stage) -> Result<(), &'static str> {
    let index = root.join(STORE_FILE);
    let mut store = read_store(&index)?;
    let split = store.capacity(false).split;
    let mut folders = HashSet::new();
    let mut seen = HashSet::new();
    let mut new_edits = false;
    for project in &mut store.projects {
        if let Some(reference) = &project.history {
            if !new_edits {
                stage.managed_folder(EDITS)?;
                new_edits = true;
            }
            // Verify one referenced file at a time. Never import uncommitted generations.
            let name = reference.filename();
            project.hydrate(&index)?;
            project.edits = Vec::new();
            stage.preserve(&root.join(EDITS).join(&name), EDITS, &name)?;
            project.hydrate(&stage.root.join(STORE_FILE))?;
            project.edits = Vec::new();
        }
        for track in [&mut project.system_track, &mut project.microphone_track] {
            if track.is_empty() {
                continue;
            }
            let path = Path::new(track.as_str());
            let Ok(relative) = path.strip_prefix(root.join(TRACKS)) else {
                continue;
            };
            let Some((dir, name)) = relative.to_str().and_then(|s| s.split_once(['/', '\\']))
            else {
                return Err(SAVE);
            };
            if !matches!(name, "system.wav" | "mic.wav")
                || dir.is_empty()
                || !dir
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(SAVE);
            }
            if path.try_exists().map_err(|_| SAVE)? && seen.insert(path.to_owned()) {
                let folder = format!(r"{TRACKS}\{dir}");
                if folders.is_empty() {
                    directory(root, TRACKS, false)?;
                    stage.managed_folder(TRACKS)?;
                }
                if folders.insert(folder.clone()) {
                    directory(root, &folder, false)?;
                    stage.managed_folder(&folder)?;
                }
                stage.preserve(path, &folder, name)?;
            }
            *track = stage
                .root
                .join(TRACKS)
                .join(dir)
                .join(name)
                .to_str()
                .ok_or(SAVE)?
                .to_owned();
        }
    }
    if root.join(ARCHIVES).try_exists().map_err(|_| SAVE)? {
        let dir = directory(root, ARCHIVES, false)?;
        stage.managed_folder(ARCHIVES)?;
        for entry in fs::read_dir(dir).map_err(|_| SAVE)? {
            let entry = entry.map_err(|_| SAVE)?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(stem) = name.strip_suffix(".json") else {
                continue;
            };
            let id = stem
                .strip_prefix("original-")
                .or_else(|| stem.strip_prefix("removed-"));
            if id.is_some_and(store::is_digest) {
                stage.preserve(&entry.path(), ARCHIVES, name)?;
            }
        }
    }
    if index.try_exists().map_err(|_| SAVE)? {
        let bytes = if split {
            store::prepare(&store)?.0
        } else {
            serde_json::to_vec(&store).map_err(|_| SAVE)?
        };
        if bytes.len() > STORE_MAX_BYTES {
            return Err(store::FULL);
        }
        stage.preserve_bytes(STORE_FILE, &bytes)?;
    }
    Ok(())
}
