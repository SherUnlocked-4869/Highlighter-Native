//! A text-only proofreader owns one bounded exchange with one OCR result.
//! Nothing submitted by the UI can alter the supplier or image geometry.
use super::*;
use crate::{
    ai::{self, vision::Destination},
    comparison::proofread::{Open, Passage, Recheck, Selection},
    ui_process::UiChild,
};
use platform_win::locale::{pick, tr};
use std::io::{self, Write};

pub(super) struct Session {
    child: UiChild,
    reply: mpsc::SyncSender<Recheck>,
    inbox: Receiver<Selection>,
    source: Vec<(Area, Vec<u16>)>,
    supplements: usize,
    pin: u64,
    revision: u64,
    previous: Option<u64>,
    destination: Destination,
}

fn label(destination: &Destination) -> Option<String> {
    // Never put credentials or URL parameters in the review IPC.
    let url = url::Url::parse(&destination.document_address()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(format!(
        "{} · {} · {}",
        destination.name,
        destination.model,
        url.as_str()
    ))
}

impl Session {
    pub(super) fn pid(&self) -> Option<u32> {
        (!self.child.exited()).then(|| self.child.id())
    }

    fn spawn(
        hwnd: HWND,
        pin: u64,
        source: Vec<(Area, Vec<u16>)>,
        supplements: usize,
        previous: Option<paragraphs::Translation>,
        destination: Destination,
        recipient: String,
    ) -> io::Result<Self> {
        let prior_revision = previous.as_ref().map(|t| t.revision);
        let t = previous.unwrap_or_else(|| paragraphs::Translation::grouped(&source, supplements));
        let items = t
            .reviewable()
            .map(|p| Passage {
                id: p.lines[0],
                text: p.source.clone(),
            })
            .collect::<Vec<_>>();
        if items.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let revision = super::super::drafts::next_id();
        let start = Open {
            owner: hwnd as usize,
            revision,
            recipient,
            omitted: t.paragraphs.len() - items.len(),
            reselecting: prior_revision.is_some(),
            corrections: items
                .iter()
                .filter_map(|p| {
                    Some(Passage {
                        id: p.id,
                        text: t.correction(p.id)?.to_owned(),
                    })
                })
                .collect(),
            items,
        };
        let program = std::env::current_exe()?.with_file_name("highlighter-native.exe");
        let mut child = UiChild::spawn(&program, &["--paragraph-review", "--proofread"], true)?;
        let mut output = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut input = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let owner = unsafe { GetWindow(hwnd, GW_OWNER) } as usize;
        unsafe { AllowSetForegroundWindow(child.id()) };
        let (reply, replies) = mpsc::sync_channel::<Recheck>(1);
        let (send, inbox) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("ocr-proof".into())
            .spawn(move || {
                let wake = || unsafe { PostMessageW(owner as HWND, READY, 0, 0) };
                if output
                    .write_all(platform_win::session::PROOFREAD_PROTOCOL)
                    .is_ok()
                    && start.send(&mut output).is_ok()
                {
                    while let Ok(proposal) = Selection::receive(&mut input) {
                        if send.send(proposal).is_err() || wake() == 0 {
                            break;
                        }
                        // The host drops this session on acceptance. A failed
                        // check keeps the editable draft and sends a new ticket.
                        let Ok(update) = replies.recv() else { break };
                        if update.send(&mut output).is_err() {
                            break;
                        }
                    }
                }
                drop(send);
                wake();
            })?;
        Ok(Self {
            child,
            reply,
            inbox,
            source,
            supplements,
            pin,
            revision,
            previous: prior_revision,
            destination,
        })
    }

    fn accepts(&self, c: &Canvas) -> bool {
        c.pinned
            && c.pass.interactive()
            && c.editor.pin.id == self.pin
            && !c.editor.pin.batch_hidden
            && unchanged(
                &c.editor.recognition,
                self.previous,
                self.supplements,
                &self.source,
            )
    }
}

fn unchanged(
    v: &View,
    previous: Option<u64>,
    supplements: usize,
    source: &[(Area, Vec<u16>)],
) -> bool {
    v.visible
        && !v.loading
        && !v.translating
        && v.review.is_none()
        && v.translated.as_ref().map(|t| t.revision) == previous
        && v.translated
            .as_ref()
            .is_none_or(|t| t.destination().is_some() && !t.paragraphs.iter().any(|p| p.busy))
        && !v.marks.active()
        && v.scan.is_none()
        && v.plain.is_null()
        && v.supplements == supplements
        && v.result.as_ref().is_some_and(|r| r.lines == source)
}

pub(in crate::surface) fn open(hwnd: HWND) {
    if !session::foreground(hwnd) || protect_proof(hwnd) || !permit(hwnd, true) {
        return;
    }
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    if review::at_limit() {
        return notice(hwnd, review::limit_message());
    }
    let Some((lines, supplements, previous)) = CANVASES.with_borrow(|all| {
        let view = &all.get(&hwnd)?.editor.recognition;
        if !view.can_proofread() && !view.can_reselect() {
            return None;
        }
        Some((
            view.result.as_ref()?.lines.clone(),
            view.supplements,
            view.translated.clone(),
        ))
    }) else {
        return notice(
            hwnd,
            pick(
                "请先完成当前校对或识字操作",
                "Finish the current review or recognition first.",
                "請先完成目前的校對或辨識操作",
            ),
        );
    };
    let Ok(destination) = ai::ocr_destination() else {
        return notice(hwnd, "请先配置翻译模型，已保留原文");
    };
    let Some(recipient) = label(&destination) else {
        return notice(hwnd, "无法解析供应商地址");
    };
    close_plain(hwnd);
    let Ok(session) = Session::spawn(
        hwnd,
        id,
        lines,
        supplements,
        previous,
        destination,
        recipient,
    ) else {
        return notice(
            hwnd,
            pick(
                "无法打开选段校对",
                "Could not open passage review.",
                "無法開啟選段校對",
            ),
        );
    };
    update(hwnd, |c| {
        if c.editor.pin.id == id {
            let v = &mut c.editor.recognition;
            v.visible = true;
            v.proof = Some(session);
        }
    });
    unsafe { InvalidateRect(hwnd, null_mut(), 0) };
}

fn stale() -> &'static str {
    pick(
        "识字结果或窗口已变化，请取消后重新选择",
        "The source or window changed. Cancel and review it again.",
        "辨識結果或視窗已變更，請取消後重新選擇",
    )
}

fn check(hwnd: HWND, proposal: Selection) -> Result<(), &'static str> {
    allowed(true)?;
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    let target = ai::ocr_destination().map_err(|_| "请先配置翻译模型，已保留原文")?;
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return Err(stale());
    }
    let (id, mut t) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd).ok_or_else(stale)?;
        let session = c.editor.recognition.proof.as_ref().ok_or_else(stale)?;
        if session.revision != proposal.revision || !session.accepts(c) {
            return Err(stale());
        }
        if session.pid() != Some(pid) {
            return Err(pick(
                "请回到校对窗口确认",
                "Confirm from the review window.",
                "請回到校對視窗確認",
            ));
        }
        if target != session.destination {
            return Err(ai::DESTINATION_CHANGED);
        }
        Ok((
            session.pin,
            c.editor.recognition.translated.clone().unwrap_or_else(|| {
                paragraphs::Translation::grouped(&session.source, session.supplements)
            }),
        ))
    })?;
    if !t.limit_to(proposal, target) {
        return Err(stale());
    }
    translate::start_selected(hwnd, id, t)
}

pub(super) fn poll() {
    while let Some((hwnd, proposal)) = CANVASES.with_borrow(|all| {
        all.iter().find_map(|(&hwnd, c)| {
            let proof = c.editor.recognition.proof.as_ref()?;
            match proof.inbox.try_recv() {
                Ok(p) => Some((hwnd, Some(p))),
                Err(mpsc::TryRecvError::Disconnected) => Some((hwnd, None)),
                Err(mpsc::TryRecvError::Empty) => None,
            }
        })
    }) {
        let result = proposal.map(|p| check(hwnd, p));
        if let Some(Err(reason)) = result {
            let target = ai::ocr_destination()
                .ok()
                .and_then(|d| Some((label(&d)?, d)));
            let mut sent = false;
            update(hwnd, |c| {
                let Some(session) = &mut c.editor.recognition.proof else {
                    return;
                };
                let recipient = if let Some((name, destination)) = target {
                    session.destination = destination;
                    name
                } else {
                    // Keep the last visible recipient while the settings are
                    // unavailable. Another confirmation still calls check()
                    // and must match this exact recipient before any send.
                    label(&session.destination).unwrap_or_default()
                };
                session.revision = super::super::drafts::next_id();
                sent = session
                    .reply
                    .try_send(Recheck {
                        revision: session.revision,
                        recipient,
                        message: tr(reason).to_owned(),
                    })
                    .is_ok();
            });
            if sent {
                continue;
            }
        }
        let closed =
            CANVASES.with_borrow_mut(|all| all.get_mut(&hwnd)?.editor.recognition.proof.take());
        drop(closed);
        unsafe { InvalidateRect(hwnd, null_mut(), 0) };
    }
}

#[test]
fn approval_only_survives_an_unchanged_idle_ocr_result_and_translation_revision() {
    use crate::comparison::proofread::{Passage, Selection};
    let original = vec![(
        Area {
            x: -123,
            y: 52,
            w: 80,
            h: 23,
        },
        "One".encode_utf16().collect::<Vec<_>>(),
    )];
    let mut view = View {
        result: Some(ResultText {
            text: "One".into(),
            lines: original.clone(),
        }),
        visible: true,
        ..Default::default()
    };
    assert!(unchanged(&view, None, 0, &original));
    assert!(!unchanged(&view, Some(1), 0, &original));
    assert!(!unchanged(&view, None, 1, &original));
    let mut other = original.clone();
    other[0].0.x += 1;
    assert!(!unchanged(&view, None, 0, &other));
    other = original.clone();
    other[0].1[0] += 1;
    assert!(!unchanged(&view, None, 0, &other));
    let mut t = paragraphs::Translation::grouped(&original, 0);
    let dest: Destination = serde_json::from_value(serde_json::json!({
        "name": "example", "model": "test", "provider": "fixture",
        "address": "https://example.invalid", "protocol": "openai", "request_path": ""
    }))
    .unwrap();
    assert!(t.limit_to(
        Selection {
            revision: 1,
            items: vec![Passage {
                id: 0,
                text: "new".into(),
            }]
        },
        dest
    ));
    let version = Some(t.revision);
    view.translated = Some(t);
    assert!(unchanged(&view, version, 0, &original));
    assert!(!unchanged(&view, None, 0, &original));
    view.visible = false;
    assert!(!unchanged(&view, version, 0, &original));
    view.visible = true;
    view.translated.as_mut().unwrap().paragraphs[0].busy = true;
    assert!(!unchanged(&view, version, 0, &original));
    view.translated.as_mut().unwrap().paragraphs[0].busy = false;
    view.translated.as_mut().unwrap().revise(0, "changed", true);
    assert!(!unchanged(&view, version, 0, &original));
}

#[test]
fn confirmation_uses_the_exact_endpoint_and_rejects_url_credentials_or_parameters() {
    let dest = |address: &str, path: &str| -> Destination {
        serde_json::from_value(serde_json::json!({
            "name": "example", "model": "test", "provider": "fixture",
            "address": address, "protocol": "openai", "request_path": path
        }))
        .unwrap()
    };
    let shown = dest("https://example.invalid/base/", "/translate");
    assert_eq!(
        label(&shown).as_deref(),
        Some("example · test · https://example.invalid/base/translate")
    );
    assert!(shown != dest("https://example.invalid/base/", "/other"));
    for address in [
        "https://user:pass@example.invalid",
        "https://example.invalid?q=secret",
        "https://example.invalid#fragment",
        "file:///local",
        "bad address",
    ] {
        assert_eq!(label(&dest(address, "")), None);
    }
    assert_eq!(
        label(&dest("https://example.invalid", "/v1?token=secret")),
        None
    );
}
