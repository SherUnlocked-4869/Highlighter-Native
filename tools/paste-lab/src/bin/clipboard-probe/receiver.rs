//! Two message-only targets. Only a one-shot request installed on the calling
//! thread can consume a packet, and neither message parameter contains a pointer.
use super::*;
use std::{cell::RefCell, rc::Rc};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

pub enum Store {
    Private(Lab),
    Memory {
        stamp: Stamp,
        item: Option<(u32, Block)>,
    },
}
impl Store {
    pub fn memory() -> Self {
        Self::Memory {
            stamp: Stamp {
                sequence: 1,
                owner: null_mut(),
            },
            item: None,
        }
    }
    fn stamp(&self) -> io::Result<Stamp> {
        match self {
            Self::Private(lab) => lab.stamp(),
            Self::Memory { stamp, .. } => Ok(*stamp),
        }
    }
    fn publish(&mut self, owner: HWND, sample: &Packet, prior: Stamp) -> io::Result<Option<Stamp>> {
        match self {
            Self::Private(lab) => lab.publish(owner, sample, prior),
            Self::Memory { stamp, item } => {
                if *stamp != prior {
                    return Ok(None);
                }
                *item = Some((sample.format, sample.allocate()?));
                *stamp = Stamp {
                    sequence: stamp.sequence.wrapping_add(1),
                    owner,
                };
                Ok(Some(*stamp))
            }
        }
    }
    fn matches(&self, stamp: Stamp, sample: &Packet) -> bool {
        match self {
            Self::Private(lab) => lab.matches(stamp, sample),
            Self::Memory {
                stamp: current,
                item,
            } => {
                stamp == *current
                    && item
                        .as_ref()
                        .is_some_and(|(f, h)| *f == sample.format && sample.matches(h.0))
            }
        }
    }
}

struct Delivery {
    target: HWND,
    store: Rc<Store>,
    stamp: Stamp,
    sample: Rc<Packet>,
}
thread_local! {
    static REQUEST: RefCell<Option<Delivery>>=const{RefCell::new(None)};
}

unsafe extern "system" fn receive(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_PASTE {
        let request = REQUEST.with_borrow_mut(Option::take);
        return isize::from(
            request.is_some_and(|r| r.target == hwnd && r.store.matches(r.stamp, &r.sample)),
        );
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
struct Target(HWND);
impl Drop for Target {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
impl Target {
    fn new() -> io::Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(null_mut());
            let name = w!("Highlighter.Native.PacketReceiver");
            let class = WNDCLASSW {
                lpfnWndProc: Some(receive),
                lpszClassName: name,
                hInstance: instance,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(failure("register receiver"));
            }
            let hwnd = CreateWindowExW(
                0,
                name,
                w!(""),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(failure("message window"));
            }
            Ok(Self(hwnd))
        }
    }
}

fn send(
    store: &Rc<Store>,
    active: HWND,
    slot: &mut Option<Ticket>,
    sample: &Rc<Packet>,
) -> io::Result<bool> {
    let Some(ticket) = slot.take() else {
        return Ok(false);
    };
    if !ticket.valid(active, store.stamp()?) {
        return Ok(false);
    }
    REQUEST.with_borrow_mut(|r| {
        *r = Some(Delivery {
            target: active,
            store: store.clone(),
            stamp: ticket.stamp,
            sample: sample.clone(),
        })
    });
    let result = unsafe { SendMessageW(active, WM_PASTE, 0, 0) };
    let unconsumed = REQUEST.with_borrow_mut(Option::take);
    if result != 1 || unconsumed.is_some() {
        return Err(io::Error::other("sent but receipt not verified; no retry"));
    }
    Ok(true)
}

fn commit(
    store: &mut Rc<Store>,
    owner: HWND,
    sample: &Packet,
    prior: Stamp,
) -> io::Result<Option<Stamp>> {
    Rc::get_mut(store)
        .ok_or(io::Error::other("previous delivery still live"))?
        .publish(owner, sample, prior)
}

// No store parameter. This branch never constructs a station or opens the clipboard.
pub fn memory_overlap() -> io::Result<()> {
    use windows::Media::Ocr::OcrEngine;
    use windows_future::AsyncStatus;

    let chart = ocr_sample::fixed()?;
    let _runtime = ocr_sample::Runtime::start().map_err(io::Error::other)?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(io::Error::other)?;
    let bitmap = ocr_sample::bitmap(&chart.image).map_err(io::Error::other)?;
    let owner = Target::new()?;
    let target = Target::new()?;
    let mut store = Rc::new(Store::memory());
    let samples = FORMATS.map(|format| Rc::new(Packet::sample(format, 0)));
    let mut receipts = Vec::with_capacity(samples.len());
    println!(
        "mode=memory_only chart={} fingerprint={:016x} ocr_requests=1",
        chart.id,
        chart.image.fingerprint()
    );

    // Share one async request across three different packets. Keep console I/O
    // out of the interval between submission and the last acknowledgement.
    let request = engine.RecognizeAsync(&bitmap).map_err(io::Error::other)?;
    for sample in &samples {
        let prior = store.stamp()?;
        let stamp = commit(&mut store, owner.0, sample, prior)?
            .ok_or(io::Error::other("memory publication cancelled"))?;
        let mut slot = Some(Ticket {
            target: target.0,
            stamp,
        });
        let before = request.Status().map_err(io::Error::other)?;
        let ack = send(&store, target.0, &mut slot, sample);
        let after = request.Status().map_err(io::Error::other)?;
        receipts.push((sample, stamp.sequence, before, ack, after, slot.is_none()));
    }

    let mut valid = true;
    for (sample, sequence, before, ack, after, consumed) in receipts {
        let inflight = before == AsyncStatus::Started && after == AsyncStatus::Started;
        println!(
            "format={} bytes={} sequence={sequence} before={} ack={ack:?} consumed={consumed} after={} inflight={inflight}",
            sample.format,
            sample.bytes.len(),
            before.0,
            after.0
        );
        valid &= matches!(ack, Ok(true)) && consumed && inflight;
    }
    let result = request.join().map_err(io::Error::other)?;
    let text = result.Text().map_err(io::Error::other)?.to_string();
    let status = request.Status().map_err(io::Error::other)?;
    let exact = text == chart.expected;
    println!("ocr_status={} exact={exact} text={text:?}", status.0);
    if !valid || status != AsyncStatus::Completed || !exact {
        return Err(io::Error::other(
            "memory/OCR overlap not verified; no retry",
        ));
    }
    Ok(())
}

pub fn run(source: Store) -> io::Result<()> {
    let mode = match source {
        Store::Memory { .. } => "memory_only",
        Store::Private(_) => "private_station",
    };
    let mut store = Rc::new(source);
    let targets = [Target::new()?, Target::new()?];
    let owner = Target::new()?;
    let other = Target::new()?;
    for format in FORMATS {
        let mut timing = [0u128; 100];
        for (index, elapsed) in timing.iter_mut().enumerate() {
            let sample = Rc::new(Packet::sample(format, index));
            let target = targets[index % 2].0;
            let prior = store.stamp()?;
            let stamp = commit(&mut store, owner.0, &sample, prior)?
                .ok_or(io::Error::other("publication cancelled"))?;
            let mut ticket = Some(Ticket { target, stamp });
            if send(&store, targets[1 - index % 2].0, &mut ticket, &sample)? || ticket.is_some() {
                return Err(io::Error::other("switched target accepted"));
            }
            let mut ticket = Some(Ticket { target, stamp });
            let start = std::time::Instant::now();
            let confirmed = send(&store, target, &mut ticket, &sample)?;
            *elapsed = start.elapsed().as_nanos();
            if !confirmed || send(&store, target, &mut ticket, &sample)? {
                return Err(io::Error::other("exactly-once check failed"));
            }
            // A separate owner publishes a new sample before the old action resumes.
            let newer = Packet::sample(format, index + 1);
            let changed = commit(&mut store, other.0, &newer, stamp)?
                .ok_or(io::Error::other("second copy failed"))?;
            let mut stale = Some(Ticket { target, stamp });
            if send(&store, target, &mut stale, &sample)?
                || commit(&mut store, owner.0, &sample, stamp)?.is_some()
                || !store.matches(changed, &newer)
            {
                return Err(io::Error::other("new copy not preserved"));
            }
            let closed = Target::new()?;
            let hwnd = closed.0;
            drop(closed);
            if send(
                &store,
                hwnd,
                &mut Some(Ticket {
                    target: hwnd,
                    stamp: changed,
                }),
                &sample,
            )? {
                return Err(io::Error::other("closed target accepted"));
            }
        }
        timing.sort_unstable();
        println!(
            "mode={mode} format={format} receipts=100 switched=100 duplicate=100 closed=100 new_copy_preserved=100 send_to_ack_ns_p50={} p95={} max={}",
            (timing[49] + timing[50]) / 2,
            timing[94],
            timing[99],
        );
    }
    Ok(())
}

#[test]
fn synthetic_message_windows() {
    run(Store::memory()).unwrap();
}
#[test]
fn failed_receipt_is_consumed_without_retry() {
    let owner = Target::new().unwrap();
    // Keep the receiver alive for both attempts.
    let receiver = Target::new().unwrap();
    let mut store = Rc::new(Store::memory());
    let actual = Rc::new(Packet::sample(packet::TEXT, 42));
    let wrong = Rc::new(Packet::sample(packet::TEXT, 43));
    let prior = store.stamp().unwrap();
    let stamp = commit(&mut store, owner.0, &actual, prior)
        .unwrap()
        .unwrap();
    let mut ticket = Some(Ticket {
        target: receiver.0,
        stamp,
    });
    assert!(send(&store, receiver.0, &mut ticket, &wrong).is_err());
    assert!(!send(&store, receiver.0, &mut ticket, &actual).unwrap());
    assert!(ticket.is_none());
}

#[test]
fn validate_both_owner_and_sequence() {
    let first = Target::new().unwrap();
    let second = Target::new().unwrap();
    let stamp = Stamp {
        owner: first.0,
        sequence: 4,
    };
    let ticket = Ticket {
        target: second.0,
        stamp,
    };
    assert!(ticket.valid(second.0, stamp));
    assert!(!ticket.valid(
        second.0,
        Stamp {
            owner: second.0,
            ..stamp
        }
    ));
    assert!(!ticket.valid(
        second.0,
        Stamp {
            sequence: 5,
            ..stamp
        }
    ));
    let zero = Stamp {
        sequence: 0,
        ..stamp
    };
    assert!(
        !Ticket {
            target: second.0,
            stamp: zero
        }
        .valid(second.0, zero)
    );
}
