//! A rollback export is a copy in a new directory, never a replacement for
//! the live index. Archive only a single, explicitly selected removed row.
use super::*;
use store::{ARCHIVES, LEGACY_LIMIT, digest, directory, legacy_row, put_once};

const FAILED: &str = "归档项目记录失败，原记录已保留";
const PENDING: &str = "请先完成录制恢复，再归档已移除的项目";
const EXPORT: &str = "无法导出旧版项目记录，请检查磁盘空间与权限";
const PREFIX: &[u8] = br#"{"projects":["#;
const END: &[u8] = b"]}";

fn archive_name(path: &str) -> Result<String, &'static str> {
    Ok(format!(
        "removed-{}.json",
        digest(path.to_lowercase().as_bytes())?
    ))
}

pub(super) fn archived(index: &Path, path: &str) -> Result<bool, &'static str> {
    index
        .with_file_name(ARCHIVES)
        .join(archive_name(path)?)
        .try_exists()
        .map_err(|_| FAILED)
}

pub fn archive_removed_project(target: &ProjectTarget) -> Result<PathBuf, &'static str> {
    let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
    archive_at(&projects_file()?, target)
}

pub(super) fn archive_at(index: &Path, target: &ProjectTarget) -> Result<PathBuf, &'static str> {
    let mut store = read_store(index)?;
    let position = store
        .projects
        .iter()
        .position(|p| target.matches(p) && p.removed)
        .ok_or("项目已变更，请重新打开后编辑")?;
    let mut item = store.projects.remove(position);
    if item.status == "interrupted" || item.track_errors.is_some() || item.pending_track_bytes > 0 {
        return Err(PENDING);
    }
    if !item.session_id.is_empty()
        && let Some(dir) = Path::new(&item.path).parent()
        && [RECORDING_TMP_DIR, RECOVERY_DIR]
            .into_iter()
            .flat_map(|folder| pending_sessions_in(&dir.join(folder)))
            .any(|session| publication::pending_ticket(&session, &item.session_id))
    {
        return Err(PENDING);
    }
    if item.status == "recovered" && !item.source_path.is_empty() {
        let session = Path::new(&item.source_path);
        if session
            .join(publication::RECEIPT)
            .try_exists()
            .map_err(|_| PENDING)?
            && !session.join(RECOVERED_MARKER).is_file()
        {
            return Err(PENDING);
        }
    }
    item.hydrate(index)?;
    let row = legacy_row(&item)?;
    let dir = directory(index.parent().ok_or(FAILED)?, ARCHIVES, true)?;
    let path = dir.join(archive_name(&item.path)?);
    let bytes = [PREFIX, &row, END].concat();
    let fresh = put_once(&path, &bytes).map_err(|_| FAILED)?;
    if let Err(error) = write_store(index, &store) {
        if fresh && store::bounded(&path).is_ok_and(|seen| seen == bytes) {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    if let Some(reference) = item.history {
        // The verified V1 archive now contains the complete edit history.
        let _ = fs::remove_file(
            index
                .with_file_name(store::EDITS)
                .join(reference.filename()),
        );
    }
    Ok(path)
}

pub fn export_legacy_projects() -> Result<PathBuf, &'static str> {
    let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
    export_at(&projects_file()?)
}

pub(super) fn export_at(index: &Path) -> Result<PathBuf, &'static str> {
    let store = read_store(index)?;
    let parent = directory(index.parent().ok_or(EXPORT)?, "RecordingExports", true)?;
    let target = parent.join(unique_id(&[]));
    let staging = target.with_extension("partial");
    fs::create_dir(&staging).map_err(|_| EXPORT)?;
    let mut created = Vec::new();
    let result = (|| {
        let mut bytes = PREFIX.to_vec();
        let mut count = 0;
        let mut flush = |data: &mut Vec<u8>| -> Result<(), &'static str> {
            data.extend_from_slice(END);
            let name = if created.is_empty() {
                STORE_FILE.to_owned()
            } else {
                format!("recording-projects-{:04}.json", created.len() + 1)
            };
            let path = staging.join(name);
            if !put_once(&path, data).map_err(|_| EXPORT)? {
                return Err(EXPORT);
            }
            created.push(path);
            data.clear();
            data.extend_from_slice(PREFIX);
            Ok(())
        };
        for mut item in store.projects {
            item.hydrate(index)?;
            let row = legacy_row(&item)?;
            if count == MAX_PROJECTS
                || bytes.len() + usize::from(count != 0) + row.len() + END.len() > STORE_MAX_BYTES
            {
                if count == 0 {
                    return Err(LEGACY_LIMIT);
                }
                flush(&mut bytes)?;
                count = 0;
            }
            if count > 0 {
                bytes.push(b',');
            }
            bytes.extend_from_slice(&row);
            count += 1;
        }
        flush(&mut bytes)?;
        fs::rename(&staging, &target).map_err(|_| EXPORT)?;
        Ok(target)
    })();
    if result.is_err() {
        for path in created {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(staging);
    }
    result
}
