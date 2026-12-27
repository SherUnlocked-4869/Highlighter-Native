//! Session-only file basket. A selection outlives a query, never the panel.
//! A queued copy keeps the clipboard generation from the actual user action.
mod view;
pub(super) use view::button;
use super::*;
use crate::{clipboard::encode_file_list, file_drag::{self, CopyTarget, DropOutcome}};
use gpui::{AppContext, Focusable};
use highlighter_host::local_search::FileVersion;
use std::sync::atomic::{AtomicBool, Ordering};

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
    entries: &[Entry<T>], stop: &AtomicBool,
    mut verify: impl FnMut(&Entry<T>) -> Option<G>,
) -> Result<Vec<G>, Vec<usize>> {
    let mut guards = Vec::with_capacity(entries.len());
    let mut failed = Vec::new();
    for (i, item) in entries.iter().enumerate() {
        if stop.load(Ordering::Acquire) { return Err(Vec::new()); }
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
    open: bool,
    work: Option<Arc<AtomicBool>>,
    waiting_for_drag: bool,
    pub(super) dragging: bool,
    pressed: Option<gpui::Point<gpui::Pixels>>,
    scroll: gpui::ScrollHandle,
}

impl Shelf {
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
        self.work = None;
        self.waiting_for_drag = false;
        !stop.load(Ordering::Acquire)
    }
    fn cancel(&mut self) {
        self.pressed = None;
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
        self.pressed = None;
        self.open = false;
    }
}

impl Drop for Shelf {
    fn drop(&mut self) { self.cancel(); }
}

impl Search {
    pub(super) fn check_current_name(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.shelf.work.is_some() {
            return self.basket_message(Err("正在核对文件，请稍候"), cx);
        }
        if let Some(item) = self.results.get(index).filter(|item| !item.is_folder) {
            self.open_names(&[item.full_path.clone()], w, cx);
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
        if self.shelf.entries.is_empty() { self.shelf.open = false; }
        self.basket_message(Ok(tr("已从暂存列表移除，原文件不变").to_owned()), cx);
    }

    pub(super) fn stage(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.searching { return; }
        let Some(item) = self.results.get(index).filter(|i| !i.is_folder) else { return };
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
            let result = cx.background_spawn(async move {
                FileVersion::capture(&path, size, modified)
                    .map(|version| Entry { path, version, invalid: false })
            }).await;
            let _ = this.update(cx, |s, cx| {
                if !s.shelf.finish(&stop) { return; }
                let result = result.and_then(|entry| add(Arc::make_mut(&mut s.shelf.entries), entry));
                s.basket_message(result.map(|_| tr("已暂存，隐藏 60 秒后清空").into()), cx);
            });
        }).detach();
    }

    fn send_basket(&mut self, drag: bool, w: &mut Window, cx: &mut Context<Self>) {
        let entries = self.shelf.entries.clone();
        if entries.is_empty() || self.shelf.work.is_some() { return; }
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
            let checked = cx.background_spawn(async move {
                checked(&list, &cancel, |item| item.version.check(&item.path).ok())
            }).await;
            let Ok(Some(guards)) = this.update_in(cx, |s, w, cx| {
                if !s.shelf.finish(&stop) || !Arc::ptr_eq(&entries, &s.shelf.entries)
                    || !w.is_window_active() || s.reclaim_task.is_some()
                {
                    return None;
                }
                match checked {
                    Ok(guards) => {
                        for item in Arc::make_mut(&mut s.shelf.entries) { item.invalid = false; }
                        s.shelf.dragging = drag;
                        Some(guards)
                    }
                    Err(failed) => {
                        for (i, item) in Arc::make_mut(&mut s.shelf.entries).iter_mut().enumerate() {
                            item.invalid = failed.contains(&i);
                        }
                        s.shelf.open = true;
                        s.basket_message(Err("部分文件已变化或不可用，本次未交付"), cx);
                        None
                    }
                }
            }) else { return };
            let files = paths(&entries);
            let n = files.len();
            // Native OLE pumps messages. Do not hold a GPUI entity borrow
            // while another program is handling the drag.
            let result = if let Some(target) = target {
                target.files(&files).map(|_| platform_win::tr_format!(
                    "已复制 {n} 个文件", "Copied {n} files", "已複製 {n} 個檔案"
                ))
            } else if drag_button_held() {
                file_drag::drag_files(&files).map(|outcome| match outcome {
                    DropOutcome::Copied => platform_win::tr_format!(
                        "目标已接受 {n} 个文件", "Target accepted {n} files", "目標已接受 {n} 個檔案"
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
                if drag && s.reclaim_task.is_some() { s.schedule_reclaim(cx); }
                s.basket_message(result, cx);
            });
        }).detach();
    }

    pub(super) fn shelf_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.preview.is_some() { return false; }
        let mods = e.keystroke.modifiers;
        let chord = mods.control && mods.shift && !mods.alt && !mods.platform;
        match e.keystroke.key.as_str() {
            "a" if chord && !self.shelf.open && !self.searching && self.active.is_some() => {
                if let Some(i) = self.active { self.stage(i, cx); }
            }
            "c" if chord && !self.shelf.entries.is_empty() => self.send_basket(false, w, cx),
            "escape" if self.shelf.work.is_some() => {
                self.shelf.cancel();
                self.basket_message(Ok(tr("已取消核对，暂存保留").into()), cx);
            }
            "escape" if self.shelf.open => {
                self.shelf.open = false;
                w.focus(&self.input.focus_handle(cx), cx);
                cx.notify();
            }
            _ if self.shelf.open => return true, // leave text editing to the input
            _ => return false,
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
        Entry { path: path.to_owned(), version: 1, invalid: false }
    }

    #[test]
    fn ordered_selections_are_independent_of_the_query_and_all_or_nothing() {
        let mut list = Vec::new();
        let names = [r"C:\A\合同.pdf", r"C:\B\合同.pdf", r"C:\图\1.jpg", r"C:\图\2.jpg",
            r"C:\报价.xlsx", r"C:\附录.txt"];
        for path in names { add(&mut list, item(path)).unwrap(); }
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
        for i in 0..128 { add(&mut list, item(&format!("C:\\{i}"))).unwrap(); }
        assert!(add(&mut list, item("C:\\129")).is_err());
        list.clear();
        for i in 0..3 { add(&mut list, item(&format!("C:\\{i}{}", "a".repeat(32_761)))).unwrap(); }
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
