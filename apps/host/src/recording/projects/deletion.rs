//! Only mark a recording removed when all confirmed assets are gone.
//! A failed WAV stays visible for a second attempt, even without the video.
use super::*;
use std::os::windows::fs::MetadataExt;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[derive(Default, Debug)]
pub struct Deletion {
    pub video_removed: bool,
    pub remaining: Vec<(&'static str, String)>,
    pub index_error: Option<&'static str>,
}

pub fn delete_project_media(
    target: &ProjectTarget,
    video_missing: bool,
    tracks: &[String; 2],
) -> Result<Deletion, &'static str> {
    let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
    let index = projects_file()?;
    let root = index
        .parent()
        .ok_or("无法访问软件数据目录")?
        .join("RecordingTracks");
    let mut store = read_store(&index)?;
    let project = target.find_mut(&mut store)?;
    let mut result = delete_files(project, video_missing, tracks, &root)?;
    if result.remaining.is_empty() {
        project.removed = true;
        project.modified_at = now_ms();
        result.index_error = write_store(&index, &store).err();
    }
    Ok(result)
}

fn remove_file(path: &Path) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn remove_track(root: &Path, track: &Path) -> io::Result<()> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let dir = track.parent().ok_or_else(invalid)?;
    if dir.parent() != Some(root)
        || dir.file_name().is_none()
        || track
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("wav"))
    {
        return Err(invalid());
    }
    for path in [root, dir] {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => (),
            _ => return Err(invalid()),
        }
    }
    remove_file(track)?;
    let _ = fs::remove_dir(dir);
    Ok(())
}

fn delete_files(
    project: &Project,
    video_missing: bool,
    tracks: &[String; 2],
    root: &Path,
) -> Result<Deletion, &'static str> {
    if project.status == "legacy" {
        return Err("历史文件仅支持移除记录");
    }
    if project.system_track != tracks[0] || project.microphone_track != tracks[1] {
        return Err("项目已变更，请重新打开后编辑");
    }
    // A3 may still need these files to finish publishing a session. Its
    // source, receipt, recovered marker and separate exports are never targets.
    let source = Path::new(&project.path);
    if project.pending_track_bytes != 0
        || project.track_errors.is_some()
        || source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("part"))
    {
        return Err("请先恢复录制，原片和分轨均未删除");
    }
    if video_missing && !matches!(source.try_exists(), Ok(false)) {
        return Err("项目已变更，请重新打开后编辑");
    }
    let mut result = Deletion {
        video_removed: video_missing || remove_file(source).is_ok(),
        ..Default::default()
    };
    if !result.video_removed {
        result.remaining.push(("原片", project.path.clone()));
    }
    for (label, name) in ["系统声音", "麦克风"].into_iter().zip(tracks) {
        if !name.is_empty()
            && (!result.video_removed || remove_track(root, Path::new(name)).is_err())
        {
            result.remaining.push((label, name.clone()));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, Project, [String; 2]) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join(format!(".tmp-delete-{}", unique_id(&[])));
        let tracks = root.join("RecordingTracks").join("a");
        fs::create_dir_all(&tracks).unwrap();
        let video = root.join("test.mp4");
        let system = tracks.join("system.wav");
        let microphone = tracks.join("mic.wav");
        for path in [&video, &system, &microphone] {
            fs::write(path, b"sample").unwrap();
        }
        let names = [system, microphone].map(|p| p.to_string_lossy().into_owned());
        let project = Project {
            id: "test".into(),
            session_id: "a".into(),
            path: video.to_string_lossy().into_owned(),
            system_track: names[0].clone(),
            microphone_track: names[1].clone(),
            ..Default::default()
        };
        (root, project, names)
    }

    #[test]
    fn locked_wav_is_reported_and_retry_keeps_a_new_video() {
        use std::os::windows::fs::OpenOptionsExt;
        let (root, project, tracks) = fixture();
        let dir = root.join("RecordingTracks");
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&tracks[1])
            .unwrap();
        let result = delete_files(&project, false, &tracks, &dir).unwrap();
        assert!(result.video_removed);
        assert_eq!(result.remaining, [("麦克风", tracks[1].clone())]);
        assert!(!Path::new(&project.path).exists());
        assert!(!Path::new(&tracks[0]).exists());
        drop(held);
        fs::write(&project.path, b"replacement").unwrap();
        assert!(delete_files(&project, true, &tracks, &dir).is_err());
        assert_eq!(fs::read(&project.path).unwrap(), b"replacement");
        fs::remove_file(&project.path).unwrap();
        assert!(
            delete_files(&project, true, &tracks, &dir)
                .unwrap()
                .remaining
                .is_empty()
        );
        assert!(!Path::new(&tracks[1]).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cannot_delete_source_leaves_both_tracks_and_reports_all_three() {
        use std::os::windows::fs::OpenOptionsExt;
        let (root, project, tracks) = fixture();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&project.path)
            .unwrap();
        let result = delete_files(&project, false, &tracks, &root.join("RecordingTracks")).unwrap();
        assert!(!result.video_removed);
        assert_eq!(result.remaining.len(), 3);
        for track in tracks {
            assert!(Path::new(&track).is_file());
        }
        drop(held);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recovery_target_change_pending_tracks_and_unsafe_paths_keep_sources() {
        let (root, mut project, tracks) = fixture();
        let dir = root.join("RecordingTracks");
        let target = project.target();
        project.session_id = "recovered".into();
        let mut store = ProjectStore {
            projects: vec![project.clone()],
            ..Default::default()
        };
        assert!(target.find_mut(&mut store).is_err());
        project.pending_track_bytes = 100;
        assert!(delete_files(&project, false, &tracks, &dir).is_err());
        assert!(Path::new(&project.path).exists());
        for path in &tracks {
            assert!(Path::new(path).exists());
        }
        let outside = root.join("outside.wav");
        fs::write(&outside, b"keep").unwrap();
        assert!(remove_track(&dir, &dir.join("..").join("outside.wav")).is_err());
        assert_eq!(fs::read(outside).unwrap(), b"keep");
        fs::remove_dir_all(root).unwrap();
    }
}
