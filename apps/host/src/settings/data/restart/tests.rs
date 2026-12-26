//! Synthetic private handles and byte streams only. No real home, data root,
//! installer, migration, or restore is started.
use super::*;
use crate::settings::data::{RESTORE, encode, reserve};
use std::{path::Path, sync::Barrier};

fn packet(slot: &Slot, bytes: &[u8], tag: usize) -> (usize, Vec<u8>) {
    let mut wire = Vec::new();
    frame(&mut wire, slot, bytes, tag).unwrap();
    let signal = u64::from_le_bytes(wire[..8].try_into().unwrap());
    assert_eq!(signal & 0xffff_ffff_0000_0000, SIGNAL);
    (signal as u32 as usize, wire.split_off(8))
}

fn request(slot: &Slot, bytes: &[u8], tag: usize) -> Request {
    let (size, wire) = packet(slot, bytes, tag);
    let mut stream = wire.as_slice();
    let request = Request::read(std::process::id(), size, &mut stream)
        .unwrap()
        .unwrap();
    assert!(stream.is_empty());
    request
}

fn ticket() -> (Restart, String) {
    let slot = Arc::new(Slot::create().unwrap());
    let name = format!("Local\\Highlighter.Test.DataRestart.{}", slot.ticket);
    let guard = reserve(&name).unwrap();
    (
        Restart {
            slot,
            _guard: guard,
        },
        name,
    )
}

#[test]
fn rejecting_a_dirty_editor_allows_its_next_save_for_every_maintenance_action() {
    let change = encode(Path::new(r"C:\SYNTHETIC-EMPTY"));
    let restore = br#"{"source":"SYNTHETIC-BACKUP","dest":null,"checksum":"synthetic"}"#;
    for (body, tag) in [
        (change.as_slice(), 0),
        (restore.as_slice(), RESTORE),
        (&[][..], 0),
    ] {
        let (ui, name) = ticket();
        assert!(reserve(&name).is_err());
        let host = request(&ui.slot, body, tag);
        match &host.change {
            Change::Reset => assert!(body.is_empty()),
            Change::Restore(_) => assert_eq!(tag, RESTORE),
            Change::Move(path) => assert_eq!(encode(path), change),
        }
        assert_eq!(ui.result(), None);
        assert!(host.decide(false, now()).is_none());
        assert_eq!(ui.result(), Some(Err(EDITING)));
        drop(ui);
        assert!(reserve(&name).is_ok());
    }
}

#[test]
fn lost_wake_late_accept_and_a_closed_home_cannot_start_a_restart() {
    let (ui, name) = ticket();
    let late = request(&ui.slot, &[], 0);
    let at = ui.slot.deadline;
    assert_eq!(ui.slot.result(at), Some(Err(UNAVAILABLE)));
    assert!(late.decide(true, at - 1).is_none());
    drop(ui);
    assert!(reserve(&name).is_ok());

    let (ui, _) = ticket();
    let expired = request(&ui.slot, &[], 0);
    assert!(expired.decide(true, ui.slot.deadline).is_none());
    assert_eq!(ui.result(), Some(Err(UNAVAILABLE)));

    let (ui, name) = ticket();
    let writer = ui.slot.clone();
    let late = request(&writer, &[], 0);
    drop(ui);
    assert!(reserve(&name).is_ok());
    assert!(!writer.waiting(now()));
    assert!(late.decide(true, now()).is_none());
}

#[test]
fn accepting_and_canceling_compete_for_exactly_one_decision() {
    for _ in 0..16 {
        let ui = Slot::create().unwrap();
        let host = request(&ui, &[], 0);
        let start = Barrier::new(2);
        let at = ui.deadline;
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                start.wait();
                host.decide(true, at - 1).is_some()
            });
            start.wait();
            let result = ui.result(at).unwrap();
            assert_eq!(worker.join().unwrap(), result.is_ok());
            assert_eq!(ui.result(at + TTL), Some(result));
        });
    }
}

#[test]
fn old_wakes_wrong_owners_and_reused_handles_cannot_claim_a_new_request() {
    let old = Slot::create().unwrap();
    let current = Slot::create().unwrap();
    let pid = std::process::id();
    assert!(Slot::open(pid.wrapping_add(1), current.header()).is_none());
    let mut stale = old.header();
    stale[0] = current.header()[0];
    assert!(Slot::open(pid, stale).is_none());
    let mut queue = Some(request(&current, &[], 0));
    assert!(matching(&mut queue, old.ticket as usize).is_none());
    assert!(current.waiting(now()));
    let accepted = matching(&mut queue, current.ticket as usize).unwrap();
    assert!(matches!(accepted.decide(true, now()), Some(Change::Reset)));
    assert!(matching(&mut queue, current.ticket as usize).is_none());
    assert_eq!(current.result(current.deadline), Some(Ok(())));
    assert_eq!(old.result(now()), None);
}

#[test]
fn a_stale_frame_is_consumed_without_damaging_the_next_one() {
    let old = Slot::create().unwrap();
    let new = Slot::create().unwrap();
    let (size, mut body) = packet(&old, &[], 0);
    let pid = std::process::id();
    assert!(Request::read(pid, 0, &mut &[][..]).is_err());
    for n in 0..body.len() {
        assert!(Request::read(pid, size, &mut &body[..n]).is_err());
    }
    old.finish(CANCEL);
    body.extend(packet(&new, &[], 0).1);
    let mut stream = body.as_slice();
    assert!(Request::read(pid, size, &mut stream).unwrap().is_none());
    let next = Request::read(pid, size, &mut stream).unwrap().unwrap();
    assert_eq!(next.slot.ticket, new.ticket);
    assert!(stream.is_empty());
}

#[test]
fn malformed_move_or_restore_lengths_are_never_treated_as_settings_reset() {
    let ui = Slot::create().unwrap();
    let pid = std::process::id();
    let (_, body) = packet(&ui, &[42; 9], 0);
    for size in [
        1,
        3,
        10,
        super::super::LIMIT + 1,
        RESTORE,
        RESTORE | (super::super::RESTORE_LIMIT + 1),
    ] {
        assert!(Request::read(pid, RECEIPT | size, &mut body.as_slice()).is_err());
    }
    assert_eq!(ui.result(now()), None);
}
