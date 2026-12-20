//! The user can switch back to the pin while the pipe is busy writing a
//! large translation. Keep a slot for hiding an editor with an unsaved draft.
use super::Update;
use std::{
    collections::VecDeque,
    io::{self, Write},
    sync::{Arc, Mutex, mpsc},
};

const LIMIT: usize = 8;
type Pending = Arc<Mutex<VecDeque<Update>>>;

#[derive(Clone)]
pub(super) struct Sender {
    wake: mpsc::SyncSender<()>,
    pending: Pending,
}

pub(super) struct Writer {
    wake: mpsc::Receiver<()>,
    pending: Pending,
}

pub(super) fn channel() -> (Sender, Writer) {
    let (wake, ready) = mpsc::sync_channel(1);
    let pending = Pending::default();
    (
        Sender {
            wake,
            pending: pending.clone(),
        },
        Writer {
            wake: ready,
            pending,
        },
    )
}

impl Sender {
    pub fn try_send(&self, event: Update) -> Result<(), ()> {
        let mut queue = self.pending.lock().map_err(|_| ())?;
        // Scroll is relevant only during the short handoff. A new target or
        // mode replaces it. Never discard an edit or a save acknowledgement.
        if matches!(queue.back(), Some(Update::Scroll(_))) {
            queue.pop_back();
        }
        // Each Rows message is a complete snapshot. Fast local models can
        // finish several batches before the reader finishes a single frame.
        if matches!(event, Update::Rows { .. }) && matches!(queue.back(), Some(Update::Rows { .. }))
        {
            queue.pop_back();
        }
        if matches!(event, Update::Hide) {
            if matches!(queue.back(), Some(Update::Hide)) {
                return Ok(());
            }
        } else if queue.len() >= LIMIT {
            return Err(());
        }
        queue.push_back(event);
        drop(queue);
        match self.wake.try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => Ok(()),
            Err(mpsc::TrySendError::Disconnected(())) => Err(()),
        }
    }
}

impl Writer {
    pub fn write_to(self, pipe: &mut impl Write) -> io::Result<()> {
        while self.wake.recv().is_ok() {
            loop {
                // Never hold the lock across serialization or a pipe wait.
                let next = self
                    .pending
                    .lock()
                    .map_err(|_| io::ErrorKind::BrokenPipe)?
                    .pop_front();
                let Some(event) = next else { break };
                event.send(pipe)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_snapshots_coalesce_without_crossing_other_commands() {
        let (tx, rx) = channel();
        for i in 0..100 {
            if i == 30 {
                tx.try_send(Update::Focus(2, None)).unwrap();
            }
            tx.try_send(Update::Rows {
                items: vec![],
                error: Some(i.to_string()),
            })
            .unwrap();
        }
        drop(tx);
        let mut bytes = Vec::new();
        rx.write_to(&mut bytes).unwrap();
        let mut input = bytes.as_slice();
        assert!(
            matches!(Update::receive(&mut input).unwrap(), Update::Rows { error: Some(e), .. } if e == "29")
        );
        assert!(matches!(
            Update::receive(&mut input).unwrap(),
            Update::Focus(2, None)
        ));
        assert!(
            matches!(Update::receive(&mut input).unwrap(), Update::Rows { error: Some(e), .. } if e == "99")
        );
        assert!(input.is_empty());
    }
    #[test]
    fn handoff_has_room_for_a_draft_even_if_the_writer_is_blocked() {
        let (tx, rx) = channel();
        for i in 0..LIMIT {
            tx.try_send(Update::Focus(i, None)).unwrap();
        }
        assert!(tx.try_send(Update::Scroll(3)).is_err());
        tx.try_send(Update::Hide).unwrap();
        tx.try_send(Update::Hide).unwrap();
        drop(tx);
        let mut bytes = vec![];
        rx.write_to(&mut bytes).unwrap();
        let mut input = bytes.as_slice();
        for i in 0..LIMIT {
            assert!(
                matches!(Update::receive(&mut input).unwrap(), Update::Focus(id, None) if id == i)
            );
        }
        assert!(matches!(Update::receive(&mut input).unwrap(), Update::Hide));
        assert!(input.is_empty());
    }

    #[test]
    fn scroll_bursts_keep_only_the_last_target() {
        let (tx, rx) = channel();
        for i in 0..2000 {
            tx.try_send(Update::Scroll(i)).unwrap();
        }
        drop(tx);
        let mut data = vec![];
        rx.write_to(&mut data).unwrap();
        let mut input = data.as_slice();
        assert!(matches!(
            Update::receive(&mut input).unwrap(),
            Update::Scroll(1999)
        ));
        assert!(input.is_empty());
    }
}
