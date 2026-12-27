//! Offer only the selected history text to the transient task editor. Never
//! capture a clipboard target, copy, paste, or materialize a different row.
use super::*;
use highlighter_host::todo::{ingress, runtime::Transfer};

const STALE: &str = "记录或来源已变化，请重新选择";
const TOO_LONG: &str = "内容过长，请在查看全文中选中要转入的文字";

pub(super) fn draft(text: &str) -> Result<Transfer, &'static str> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err("请选择有效文字");
    }
    if text.encode_utf16().count() > 32_768 {
        return Err(TOO_LONG);
    }
    Ok(Transfer {
        text: text.to_owned(),
        source: "剪贴板".into(),
        reference: ingress::web_address(text),
        ..Default::default()
    })
}

pub(super) fn permitted(item: &Item, policy: &prefs::ClipboardPolicy) -> Result<(), &'static str> {
    if item.id == 0 || !matches!(item.kind(), Category::Text | Category::Link) {
        return Err("仅支持文字或链接");
    }
    let source = item.source.as_deref();
    if source.is_some_and(|s| !native::valid_source(s))
        || (!policy.excluded.is_empty()
            && source.is_none_or(|s| policy.excluded.iter().any(|name| name == s)))
    {
        return Err("无法核对来源或来源已被排除");
    }
    Ok(())
}

fn original(content: &Content) -> Result<Transfer, &'static str> {
    match content {
        Content::Text(text) => draft(text),
        Content::Saved(record) if matches!(record.kind(), Category::Text | Category::Link) => {
            let Content::Text(text) = record.original()? else {
                return Err(STALE);
            };
            draft(&text)
        }
        _ => Err("仅支持文字或链接"),
    }
}

impl Panel {
    pub(super) fn task_button(
        &self,
        action: RowAction,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let button = if compact {
            let p = self.nav.palette;
            self.nav.track(
                Stop::Todo,
                div()
                    .id(action.key("todo-compact"))
                    .role(Role::Button)
                    .aria_label(tr("转为待办"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(p.radius.min(px(6.)))
                    .bg(p.surface)
                    .border_color(p.outline)
                    .cursor_pointer()
                    .hover(move |d| d.bg(p.hover))
                    .active(move |d| d.bg(p.pressed))
                    .child(
                        home::icon("\u{e73a}")
                            .text_size(px(15.))
                            .text_color(p.accent),
                    )
                    .tooltip(|_, cx| cx.new(|_| Hint("转为待办")).into()),
            )
        } else {
            self.nav
                .button(Stop::Todo, action.key("todo"), "转为待办", false)
                .flex_none()
                .h(px(28.))
                .px(px(6.))
        };
        button
            .when(self.pending_task.is_some(), |b| b.opacity(0.55))
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                if e.click_count() <= 1
                    && this.pending_task.is_none()
                    && let Err(reason) = this.request_task(action, w, cx)
                {
                    this.status = reason;
                    cx.notify();
                }
            }))
    }

    pub(super) fn text_row(
        &self,
        action: RowAction,
        w: &Window,
        cx: &App,
    ) -> Result<&Item, &'static str> {
        if isolated_mode()
            || !w.is_window_active()
            || self.parked
            || self.file_dialog
            || self.managing
            || self.repairing
            || self.publishing
            || self.pending_copy.is_some()
            || self.cleanup.reviewing()
            || self.merge.is_some()
            || !self.search_ready(cx)
            || !action.valid(self.selected, self.intent)
        {
            return Err(STALE);
        }
        self.history.get(action.id).ok_or(STALE)
    }

    fn request_task(
        &mut self,
        action: RowAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let item = self.text_row(action, w, cx)?;
        let policy = prefs::ClipboardPolicy::load()?;
        permitted(item, &policy)?;
        if self.preview {
            if self.detail_id() != Some(action.id) {
                return Err(STALE);
            }
            let text = self.sheet.task_text()?;
            return crate::todo::import::present(w, draft(text)?);
        }
        if !matches!(item.content, Content::Saved(_)) {
            return crate::todo::import::present(w, original(&item.content)?);
        }
        let source = item.source.clone();
        let stored = item.content.clone();
        let read = stored.clone();
        self.pending_task = Some(cx.spawn_in(w, async move |panel, cx| {
            let result = cx.background_spawn(async move { original(&read) }).await;
            let _ = panel.update_in(cx, |this, w, cx| {
                this.pending_task.take();
                let show = || -> Result<(), &'static str> {
                    let item = this.text_row(action, w, cx)?;
                    if this.preview
                        || item.source != source
                        || item.content != stored
                        || prefs::ClipboardPolicy::load()? != policy
                    {
                        return Err(STALE);
                    }
                    crate::todo::import::present(w, result?)
                };
                if let Err(reason) = show() {
                    this.status = reason;
                }
                cx.notify();
            });
        }));
        cx.notify();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use history::archive::samples::Samples;

    fn policy() -> prefs::ClipboardPolicy {
        prefs::ClipboardPolicy {
            options: prefs::TEXT,
            limits: Default::default(),
            storage: Default::default(),
            excluded: Vec::new(),
        }
    }

    #[test]
    fn text_and_link_use_only_the_requested_record_in_memory_and_on_disk() {
        let link = "https://example.test/待办?source=1#note";
        let rows = Samples::new(
            [
                Content::Text("前一条无关记录".into()),
                Content::Text(link.into()),
                Content::Text("A\r\nB".into()),
                Content::Files(vec![r"C:\file".into()]),
            ],
            true,
        );
        for data in [&rows.reference, &rows.saved] {
            let row = data.get(2).unwrap();
            permitted(row, &policy()).unwrap();
            let draft = original(&row.content).unwrap();
            assert_eq!(draft.reference.unwrap().target, link);
            assert_eq!(draft.text, link);
            assert_eq!(draft.source, "剪贴板");
            assert!(draft.original.is_empty());
            let second = original(&data.get(3).unwrap().content).unwrap();
            assert!(second.reference.is_none());
            assert_eq!(second.text, "A\r\nB");
            assert!(original(&data.get(4).unwrap().content).is_err());
            assert!(permitted(data.get(4).unwrap(), &policy()).is_err());
            assert_eq!(data.len(), 4);
        }
    }

    #[test]
    fn excluded_unknown_or_invalid_source_is_not_available_for_transfer() {
        let mut row = Item::new(Content::Text("示例".into())).unwrap();
        row.id = 1;
        let mut policy = policy();
        policy.excluded.push("blocked.exe".into());
        for source in [
            None,
            Some("blocked.exe"),
            Some(r"C:\bad.exe"),
            Some("BAD.EXE"),
        ] {
            row.source = source.map(Arc::from);
            assert!(permitted(&row, &policy).is_err());
        }
        row.source = Some("sample.exe".into());
        assert!(permitted(&row, &policy).is_ok());
        for raw in ["\0", "  ", &"📝".repeat(16_385)] {
            assert!(draft(raw).is_err());
        }
        assert!(draft("file:///C:/etc").unwrap().reference.is_none());
        assert!(
            draft("https://example.test\n不同任务")
                .unwrap()
                .reference
                .is_none()
        );
    }
}
