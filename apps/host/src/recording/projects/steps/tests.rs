use super::*;

struct Fixture {
    root: PathBuf,
    path: String,
}
impl Fixture {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
            .join(format!(".tmp-steps-{}", unique_id(&[])));
        fs::create_dir(&root).unwrap();
        let target = root.join("sample.mp4");
        fs::write(&target, b"synthetic").unwrap();
        Self {
            root,
            path: target.to_str().unwrap().to_owned(),
        }
    }

    fn specs(&self) -> Vec<StepSpec> {
        let source = FrameSource::read(&self.path).unwrap();
        [480u64, 1500, 2300]
            .into_iter()
            .map(|time| StepSpec {
                proof: StepProof {
                    point: source.at(time),
                    hash: digest(&time.to_le_bytes()).unwrap(),
                    bytes: 8,
                },
                description: "单击 ![remote](external) <img> [link]".into(),
            })
            .collect()
    }

    fn batch(&self) -> StepExport {
        StepExport::new(&self.root, self.path.clone(), self.specs()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(
            self.root.parent().unwrap(),
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .canonicalize()
                .unwrap()
        );
        assert!(
            self.root
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(".tmp-steps-rec-")
        );
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn bytes(p: FramePoint, _: &str) -> Result<Vec<u8>> {
    Ok(p.time_ms().to_le_bytes().to_vec())
}

#[test]
fn retry_resumes_at_failed_frame_and_markdown_is_local_and_escaped() {
    let f = Fixture::new();
    let mut batch = f.batch();
    let stop = AtomicBool::new(false);
    let done = AtomicU32::new(0);
    let failure = batch.write_with(&stop, &done, |p, target| {
        if p.time_ms() == 1500 {
            Err("test")
        } else {
            bytes(p, target)
        }
    });
    assert_eq!(failure, Err("test"));
    assert_eq!(done.load(Ordering::Acquire), 1);
    assert!(!batch.dest.exists());
    let mut retried = vec![];
    let dir = batch
        .write_with(&stop, &done, |p, target| {
            retried.push(p.time_ms());
            bytes(p, target)
        })
        .unwrap();
    assert_eq!(retried, [1500, 2300]);
    assert_eq!(done.load(Ordering::Acquire), 3);
    drop(batch);
    let md = fs::read_to_string(dir.join("steps.md")).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
    assert!(md.contains("## 01 · 00:00:00.480") && md.contains("## 03 · 00:00:02.300"));
    assert!(!md.contains("![remote]") && !md.contains("<img>") && !md.contains(&f.path));
    assert!(md.contains("![02](step-002.png)"));
    assert_eq!(
        fs::read(dir.join("step-002.png")).unwrap(),
        1500u64.to_le_bytes()
    );
}

#[test]
fn cancellation_digest_and_destination_conflicts_never_publish_or_overwrite() {
    let f = Fixture::new();
    let mut batch = f.batch();
    let stop = AtomicBool::new(false);
    let done = AtomicU32::new(0);
    let path = batch.stage.path.clone();
    assert_eq!(
        batch.write_with(&stop, &done, |_, _| Ok(vec![3; 8])),
        Err(CHANGED)
    );
    assert_eq!(
        batch.write_with(&stop, &done, |p, s| {
            if p.time_ms() == 1500 {
                stop.store(true, Ordering::Release);
            }
            bytes(p, s)
        }),
        Err(CANCELLED)
    );
    assert_eq!(batch.completed(), 1);
    drop(batch);
    assert!(!path.exists());

    let mut batch = f.batch();
    stop.store(false, Ordering::Release);
    let dest = batch.dest.clone();
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("steps.md"), "original").unwrap();
    assert!(batch.write_with(&stop, &done, bytes).is_err());
    assert_eq!(
        fs::read_to_string(dest.join("steps.md")).unwrap(),
        "original"
    );
    let stage = batch.stage.path.clone();
    drop(batch);
    assert!(!stage.exists());
}

#[test]
fn pending_bundle_never_consumes_replaced_files_or_a_new_original() {
    let f = Fixture::new();
    let mut batch = f.batch();
    let stop = AtomicBool::new(false);
    let done = AtomicU32::new(0);
    assert!(
        batch
            .write_with(&stop, &done, |p, path| {
                if p.time_ms() > 480 {
                    Err("second")
                } else {
                    bytes(p, path)
                }
            })
            .is_err()
    );
    let replaced = batch.stage.path.join("step-001.png");
    fs::write(&replaced, "not ours").unwrap();
    assert_eq!(batch.write_with(&stop, &done, bytes), Err(FOLDER));
    drop(batch);
    assert_eq!(fs::read_to_string(replaced).unwrap(), "not ours");
    let mut batch = f.batch();
    fs::write(&f.path, b"replaced").unwrap();
    assert_eq!(batch.run(&stop, &done), Err(CHANGED));
}

#[test]
#[ignore = "requires HIGHLIGHTER_TEST_FFMPEG and a generated 160x90 numbered clip"]
fn confirmed_numbered_clip_exports_identical_png_files() {
    let f = Fixture::new();
    let path = std::env::var("HN_NUMBERED_CLIP").unwrap();
    let source = FrameSource::read(&path).unwrap();
    let mut expected = vec![];
    let mut steps = vec![];
    for at in [480, 700, 1300, 2300] {
        let (proof, png) = StepProof::preview(source.at(at), &path).unwrap();
        expected.push(png);
        steps.push(StepSpec {
            proof,
            description: format!("sample {at}"),
        });
    }
    let mut batch = StepExport::new(&f.root, path, steps).unwrap();
    let output = batch
        .run(&AtomicBool::new(false), &AtomicU32::new(0))
        .unwrap();
    for (i, png) in expected.iter().enumerate() {
        assert_eq!(&fs::read(output.join(frame_name(i))).unwrap(), png);
    }
    assert_eq!(fs::read_dir(output).unwrap().count(), 5);
}
