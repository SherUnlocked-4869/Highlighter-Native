//! Session-only file basket. A selection outlives a query, never the panel.
//! A queued copy keeps the clipboard generation from the actual user action.
mod view;
use super::*;
use crate::{
    clipboard::encode_file_list,
    file_drag::{self, CopyTarget, DropOutcome},
};
use gpui::{AppContext, Focusable};
use highlighter_host::local_search::FileVersion;
use std::sync::atomic::{AtomicBool, Ordering};
pub(super) use view::button;

#[derive(Clone)]
pub(super) struct Entry<T = FileVersion> {
    pub(super) path: String,
    version: T,
    invalid: bool,
}

fn paths<T>(entries: &[Entry<T>]) -> Vec<String> {
    entries.iter().map(|e| e.path.clone()).collect()
}

fn add<T>(entries: &mut Vec<Entry<T>>, item: Entry<T>) -> Result<(), &'static str> {
    if entries.iter().any(|e| e.path == item.path) {
        return Err("此文件已经暂存");
    }
    let mut files = paths(entries);
    files.push(item.path.clone());
    // Enforce both limits with the same encoder as clipboard output and OLE.
    encode_file_list(&files).map_err(|_| "最多暂存 128 个文件，路径列表不超过 256 KiB")?;
    entries.push(item);
    Ok(())
}

// If any file has changed, release every acquired handle without delivering
// even a prefix of the selection. Continue to collect all offending rows.
fn checked<T, G>(
    entries: &[Entry<T>],
    stop: &AtomicBool,
    mut verify: impl FnMut(&Entry<T>) -> Option<G>,
) -> Result<Vec<G>, Vec<usize>> {
    let mut guards = Vec::with_capacity(entries.len());
    let mut failed = Vec::new();
    for (i, item) in entries.iter().enumerate() {
        if stop.load(Ordering::Acquire) {
            return Err(Vec::new());
        }
        if let Some(guard) = verify(item) {
            guards.push(guard);
        } else {
            failed.push(i);
        }
    }
    if !failed.is_empty() || entries.is_empty() || stop.load(Ordering::Acquire) {
        Err(failed)
    } else {
        Ok(guards)
    }
}

#[derive(Default)]
pub(super) struct Shelf {
    pub(super) entries: Arc<Vec<Entry>>,
    // A click can arrive after the row at that position changed. Also scope
    // GPUI's pending mouse-down to the exact list and set of visible actions.
    revision: u64,
    open: bool,
    work: Option<Arc<AtomicBool>>,
    waiting_for_drag: bool,
    pub(super) dragging: bool,
    pressed: Option<gpui::Point<gpui::Pixels>>,
    scroll: gpui::ScrollHandle,
}

impl Shelf {
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn open(&self) -> bool {
        self.open
    }

    fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.pressed = None;
    }

    fn accepts(&self, revision: u64, clicks: usize) -> bool {
        !self.dragging && revision == self.revision && clicks <= 1
    }

    fn start(&mut self, drag: bool) -> Arc<AtomicBool> {
        self.cancel();
        self.waiting_for_drag = drag;
        let stop = Arc::new(AtomicBool::new(false));
        self.work = Some(stop.clone());
        stop
    }
    fn finish(&mut self, stop: &Arc<AtomicBool>) -> bool {
        if !self.work.as_ref().is_some_and(|job| Arc::ptr_eq(job, stop)) {
            return false;
        }
        self.invalidate();
        self.work = None;
        self.waiting_for_drag = false;
        !stop.load(Ordering::Acquire)
    }
    fn cancel(&mut self) {
        self.invalidate();
        self.waiting_for_drag = false;
        if let Some(stop) = self.work.take() {
            stop.store(true, Ordering::Release);
        }
    }
    pub(super) fn hide(&mut self) {
        self.cancel();
        self.close_list();
    }
    pub(super) fn close_list(&mut self) {
        self.set_open(false);
    }
    fn set_open(&mut self, open: bool) {
        self.pressed = None;
        if self.open != open {
            self.invalidate();
            self.open = open;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Stage(usize),
    Copy,
    Cancel,
    Close,
    Consume,
}

#[derive(Default)]
struct Shortcuts {
    open: bool,
    busy: bool,
    populated: bool,
    active: Option<usize>,
}

impl Shortcuts {
    fn action(&self, key: &str, mods: gpui::Modifiers, held: bool) -> Option<Command> {
        let chord = mods.control && mods.shift && !mods.alt && !mods.platform;
        let plain = !mods.control && !mods.alt && !mods.platform;
        let command = match key {
            "a" if chord && !self.open => Command::Stage(self.active?),
            "c" if chord && self.populated => Command::Copy,
            "escape" if self.busy => Command::Cancel,
            "escape" if self.open => Command::Close,
            // One Escape must not also close the list or hide the window.
            "escape" if held => Command::Consume,
            // Preview obscures the Cancel control and takes the Escape key.
            "space" if plain && !self.open && self.active.is_some() && (self.busy || held) => {
                Command::Consume
            }
            _ => return None,
        };
        Some(if held { Command::Consume } else { command })
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Search {
    pub(super) fn basket_click(&self, revision: u64, clicks: usize) -> bool {
        self.names.is_none()
            && self.preview.is_none()
            && self.reclaim_task.is_none()
            && self.shelf.accepts(revision, clicks)
    }

    pub(super) fn check_current_name(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shelf.work.is_some() {
            return self.basket_message(Err("正在核对文件，请稍候"), cx);
        }
        let rows = self.results.clone();
        if let Some(item) = rows.get(index).filter(|item| !item.is_folder) {
            self.open_names(std::slice::from_ref(&item.full_path), w, cx);
        }
    }

    fn basket_message(&mut self, message: Result<String, &'static str>, cx: &mut Context<Self>) {
        match message {
            Ok(text) => {
                self.notice = Some(text);
                self.error = None;
            }
            Err(error) => {
                self.notice = None;
                self.error = Some(tr(error).to_owned());
            }
        }
        cx.notify();
    }

    fn remove_from_basket(&mut self, remove: impl Fn(&Entry) -> bool, cx: &mut Context<Self>) {
        self.shelf.cancel();
        Arc::make_mut(&mut self.shelf.entries).retain(|entry| !remove(entry));
        if self.shelf.entries.is_empty() {
            self.shelf.close_list();
        }
        self.basket_message(Ok(tr("已从暂存列表移除，原文件不变").to_owned()), cx);
    }

    pub(super) fn stage(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.searching || self.shelf.dragging {
            return;
        }
        let Some(item) = self.results.get(index).filter(|i| !i.is_folder) else {
            return;
        };
        let path = item.full_path.clone();
        if self.shelf.entries.iter().any(|e| e.path == path) {
            return self.remove_from_basket(|e| e.path == path, cx);
        }
        if self.shelf.work.is_some() {
            return self.basket_message(Err("正在核对文件，请稍候"), cx);
        }
        let (size, modified) = (item.size, item.modified_at);
        let stop = self.shelf.start(false);
        self.basket_message(Ok(tr("正在核对文件，请稍候").into()), cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    FileVersion::capture(&path, size, modified).map(|version| Entry {
                        path,
                        version,
                        invalid: false,
                    })
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !s.shelf.finish(&stop) {
                    return;
                }
                let result =
                    result.and_then(|entry| add(Arc::make_mut(&mut s.shelf.entries), entry));
                s.basket_message(result.map(|_| tr("已暂存，隐藏 60 秒后清空").into()), cx);
            });
        })
        .detach();
    }

    fn send_basket(&mut self, drag: bool, w: &mut Window, cx: &mut Context<Self>) {
        let entries = self.shelf.entries.clone();
        if entries.is_empty() || self.shelf.work.is_some() || self.shelf.dragging {
            return;
        }
        let target = if drag {
            None
        } else {
            match CopyTarget::capture(w) {
                Ok(target) => Some(target),
                Err(e) => return self.basket_message(Err(e), cx),
            }
        };
        let stop = self.shelf.start(drag);
        self.basket_message(Ok(tr("正在核对文件，请稍候").into()), cx);
        cx.spawn_in(w, async move |this, cx| {
            let list = entries.clone();
            let cancel = stop.clone();
            let checked = cx
                .background_spawn(async move {
                    checked(&list, &cancel, |item| item.version.check(&item.path).ok())
                })
                .await;
            let Ok(Some(guards)) = this.update_in(cx, |s, w, cx| {
                if !s.shelf.finish(&stop)
                    || !Arc::ptr_eq(&entries, &s.shelf.entries)
                    || !w.is_window_active()
                    || s.reclaim_task.is_some()
                {
                    return None;
                }
                match checked {
                    Ok(guards) => {
                        for item in Arc::make_mut(&mut s.shelf.entries) {
                            item.invalid = false;
                        }
                        s.shelf.dragging = drag;
                        Some(guards)
                    }
                    Err(failed) => {
                        for (i, item) in Arc::make_mut(&mut s.shelf.entries).iter_mut().enumerate()
                        {
                            item.invalid = failed.contains(&i);
                        }
                        s.press = None;
                        s.shelf.set_open(true);
                        s.basket_message(Err("部分文件已变化或不可用，本次未交付"), cx);
                        None
                    }
                }
            }) else {
                return;
            };
            let files = paths(&entries);
            let n = files.len();
            // Native OLE pumps messages. Do not hold a GPUI entity borrow
            // while another program is handling the drag.
            let result = if let Some(target) = target {
                target.files(&files).map(|_| {
                    platform_win::tr_format!(
                        "已复制 {n} 个文件",
                        "Copied {n} files",
                        "已複製 {n} 個檔案"
                    )
                })
            } else if drag_button_held() {
                file_drag::drag_files(&files).map(|outcome| match outcome {
                    DropOutcome::Copied => platform_win::tr_format!(
                        "目标已接受 {n} 个文件",
                        "Target accepted {n} files",
                        "目標已接受 {n} 個檔案"
                    ),
                    DropOutcome::Cancelled => tr("已取消拖放，暂存保留").into(),
                    DropOutcome::Rejected => tr("目标未接受，暂存保留").into(),
                })
            } else {
                Err("核对期间已松开鼠标，请按住重新拖出")
            };
            drop(guards);
            let _ = this.update(cx, |s, cx| {
                s.shelf.dragging = false;
                if drag && s.reclaim_task.is_some() {
                    s.schedule_reclaim(cx);
                }
                s.basket_message(result, cx);
            });
        })
        .detach();
    }

    pub(super) fn shelf_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.preview.is_some() {
            return false;
        }
        let keys = Shortcuts {
            open: self.shelf.open,
            busy: self.shelf.work.is_some(),
            populated: !self.shelf.entries.is_empty(),
            active: self.active.filter(|_| !self.searching),
        };
        match keys.action(&e.keystroke.key, e.keystroke.modifiers, e.is_held) {
            Some(Command::Stage(i)) => self.stage(i, cx),
            Some(Command::Copy) => self.send_basket(false, w, cx),
            Some(Command::Cancel) => {
                self.shelf.cancel();
                self.basket_message(Ok(tr("已取消核对，暂存保留").into()), cx);
            }
            Some(Command::Close) => {
                self.shelf.close_list();
                w.focus(&self.input.focus_handle(cx), cx);
                cx.notify();
            }
            Some(Command::Consume) => {}
            None => return keys.open, // leave text editing to the input
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }
}

fn drag_button_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON};
    unsafe { GetKeyState(VK_LBUTTON as i32) < 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str) -> Entry<u32> {
        Entry {
            path: path.to_owned(),
            version: 1,
            invalid: false,
        }
    }

    #[test]
    fn one_keypress_can_only_stage_or_copy_once_even_after_the_check_finishes() {
        let mut keys = Shortcuts {
            active: Some(2),
            ..Default::default()
        };
        let mods = gpui::Modifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(keys.action("a", mods, false), Some(Command::Stage(2)));
        keys.populated = true;
        assert_eq!(keys.action("c", mods, false), Some(Command::Copy));
        for busy in [true, false] {
            keys.busy = busy;
            for key in ["a", "c"] {
                assert_eq!(keys.action(key, mods, true), Some(Command::Consume));
            }
        }
        keys.open = true;
        assert_eq!(keys.action("a", mods, false), None);
        assert_eq!(keys.action("c", gpui::Modifiers::control(), false), None);
    }

    #[test]
    fn space_cannot_hide_cancel_while_waiting_for_a_file_check() {
        let mut keys = Shortcuts {
            active: Some(1),
            busy: true,
            ..Default::default()
        };
        let m = gpui::Modifiers::default();
        assert_eq!(keys.action("space", m, false), Some(Command::Consume));
        assert_eq!(keys.action("escape", m, false), Some(Command::Cancel));
        keys.busy = false;
        assert_eq!(keys.action("escape", m, true), Some(Command::Consume));
        assert_eq!(keys.action("space", m, true), Some(Command::Consume));
        assert_eq!(keys.action("space", m, false), None);
        keys.open = true;
        assert_eq!(keys.action("escape", m, false), Some(Command::Close));
        keys.open = false;
        keys.active = None; // no preview shortcut, leave spaces to the search input
        keys.busy = true;
        assert_eq!(keys.action("space", m, false), None);
    }

    #[test]
    fn stale_and_repeated_clicks_cannot_affect_a_new_list_or_check() {
        let mut shelf = Shelf::default();
        shelf.set_open(true);
        let old = shelf.revision();
        assert!(shelf.accepts(old, 1));
        shelf.cancel(); // removing one item also invalidates all the other row buttons
        assert!(!shelf.accepts(old, 1));
        assert!(!shelf.accepts(shelf.revision(), 2));
        let check = shelf.start(false);
        let cancel = shelf.revision();
        assert!(shelf.finish(&check));
        let new = shelf.start(false);
        assert!(!shelf.accepts(cancel, 1));
        assert!(shelf.finish(&new));
        let clear = shelf.revision();
        shelf.close_list();
        shelf.set_open(true);
        assert!(!shelf.accepts(clear, 1));
        shelf.dragging = true;
        assert!(!shelf.accepts(shelf.revision(), 1));
    }

    #[test]
    fn ordered_selections_are_independent_of_the_query_and_all_or_nothing() {
        let mut list = Vec::new();
        let names = [
            r"C:\A\合同.pdf",
            r"C:\B\合同.pdf",
            r"C:\图\1.jpg",
            r"C:\图\2.jpg",
            r"C:\报价.xlsx",
            r"C:\附录.txt",
        ];
        for path in names {
            add(&mut list, item(path)).unwrap();
        }
        assert!(add(&mut list, item(names[2])).is_err());
        assert_eq!(paths(&list), names);
        let stop = AtomicBool::new(false);
        let present = |e: &Entry<u32>| (e.version == 1).then_some(e.path.clone());
        assert_eq!(checked(&list, &stop, present).unwrap(), names);
        list[1].version = 2;
        list[4].version = 0;
        assert_eq!(checked(&list, &stop, present), Err(vec![1, 4]));
        stop.store(true, Ordering::Release);
        assert!(checked::<_, ()>(&list, &stop, |_| panic!("cancelled")).is_err());
    }

    #[test]
    fn never_truncate_the_drop_block_or_publish_a_cancelled_selection() {
        let mut list = Vec::new();
        for i in 0..128 {
            add(&mut list, item(&format!("C:\\{i}"))).unwrap();
        }
        assert!(add(&mut list, item("C:\\129")).is_err());
        list.clear();
        for i in 0..3 {
            add(&mut list, item(&format!("C:\\{i}{}", "a".repeat(32_761)))).unwrap();
        }
        assert!(add(&mut list, item(&format!("C:\\4{}", "a".repeat(32_761)))).is_err());
        assert_eq!(list.len(), 3);
        let mut shelf = Shelf::default();
        let old = shelf.start(true);
        shelf.hide();
        assert!(!shelf.waiting_for_drag);
        let current = shelf.start(false);
        assert!(!shelf.finish(&old));
        assert!(shelf.finish(&current));
    }
}
