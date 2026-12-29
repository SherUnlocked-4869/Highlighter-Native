//! Explicitly chosen executables only. Keep paths off the settings index,
//! notifications and host command line.
use super::*;
use highlighter_host::home::manual::{Error, List};
use platform_win::{locale::pick, tr_format};

const TITLE: &str = "仅手动划词的应用";

pub(in crate::home) struct Manual {
    list: Option<List>,
    expanded: bool,
    pending: bool,
    synced: bool,
    error: Option<Error>,
}

#[cfg(all(test, todo_view_tests))]
impl Manual {
    pub(in crate::home) fn synthetic() -> Self {
        Self { synced: true, list: Some(List::default()), expanded: false, pending: false, error: None }
    }
}

impl Default for Manual {
    fn default() -> Self {
        let list = List::load().ok();
        Self {
            synced: list.is_some(),
            list,
            expanded: false,
            pending: false,
            error: None,
        }
    }
}

fn message(error: Error) -> &'static str {
    match error {
        Error::Invalid => pick(
            "请选择有效的 .exe 程序",
            "Choose a valid .exe file.",
            "請選擇有效的 .exe 程式",
        ),
        Error::Duplicate => pick(
            "此程序已在名单中",
            "This app is already listed.",
            "此程式已在名單中",
        ),
        Error::Full => pick(
            "名单已满，最多可保存 64 个程序",
            "List full. Up to 64 apps can be saved.",
            "名單已滿，最多可儲存 64 個程式",
        ),
        Error::Changed => pick(
            "名单有变化，请重新核对",
            "The list changed. Review it again.",
            "名單有變化，請重新核對",
        ),
        Error::Storage => pick(
            "未能保存名单，请重试",
            "Could not save the list. Try again.",
            "未能儲存名單，請重試",
        ),
    }
}

impl Home {
    fn sync_manual(&mut self, w: &Window) {
        let applied = Self::request(w, RELOAD_SELECTION_RULES) == 1;
        let state = &mut self.manual_selection;
        state.list = List::load().ok();
        state.synced = applied && state.list.is_some();
        state.error = None;
    }

    fn change_manual(&mut self, next: Result<List, Error>, w: &Window) {
        let Ok(next) = next else {
            self.manual_selection.error = next.err();
            return;
        };
        // Revoke old readers before writing. Reload even after a failed
        // save or timeout, so the last durable policy is in force.
        let saved = if Self::request(w, SUSPEND_SELECTION_RULES) == 1 {
            next.save(self.manual_selection.list.as_ref())
        } else {
            Err(Error::Storage)
        };
        self.sync_manual(w);
        self.manual_selection.error = saved.err();
        if saved.is_ok() {
            self.settings_sync.edited();
            self.manual_selection.expanded = !next.is_empty();
        }
    }

    fn pick_manual(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.manual_selection;
        if state.pending || !state.synced {
            return;
        }
        let Some(list) = state.list.clone() else {
            return;
        };
        state.pending = true;
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(pick("选择 .exe 程序", "Choose an .exe file", "選擇 .exe 程式").into()),
        });
        cx.spawn_in(w, async move |home, cx| {
            let next = match prompt.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                    let path = paths.remove(0);
                    Some(cx.background_spawn(async move { list.adding(&path) }).await)
                }
                Ok(Ok(None)) => None,
                _ => Some(Err(Error::Invalid)),
            };
            let _ = home.update_in(cx, |this, w, cx| {
                this.manual_selection.pending = false;
                if let Some(next) = next {
                    this.change_manual(next, w);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_manual(&mut self, path: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.manual_selection;
        if state.pending {
            return;
        }
        let (next, title, detail) = match (&state.list, &path) {
            (Some(list), Some(path)) if state.synced => (
                list.removing(path),
                pick(
                    "从仅手动划词名单中移除应用？",
                    "Remove app from the manual-only list?",
                    "從僅手動劃詞名單移除應用程式？",
                ),
                tr_format!(
                    "若已开启自动划词，此程序将恢复自动划词。\n\n{path}",
                    "Automatic selection will resume in this app if enabled.\n\n{path}",
                    "若已開啟自動劃詞，此程式將恢復自動劃詞。\n\n{path}"
                ),
            ),
            (None, None) => (
                Ok(List::default()),
                pick(
                    "重置无法读取的名单？",
                    "Reset unreadable list?",
                    "重設無法讀取的名單？",
                ),
                pick(
                    "将移除全部按路径保存的规则。已开启自动划词时，应用将恢复自动划词。",
                    "This removes all saved paths. Automatic selection will resume if enabled.",
                    "將移除所有依路徑儲存的規則。若已開啟自動劃詞，應用程式將恢復自動劃詞。",
                )
                .to_owned(),
            ),
            _ => return,
        };
        state.pending = true;
        let prompt = w.prompt(
            gpui::PromptLevel::Warning,
            title,
            Some(&detail),
            &[tr("移除"), tr("取消")],
            cx,
        );
        cx.spawn_in(w, async move |home, cx| {
            let confirmed = matches!(prompt.await, Ok(0));
            let _ = home.update_in(cx, |this, w, cx| {
                this.manual_selection.pending = false;
                if confirmed {
                    this.change_manual(next, w);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn manual_section(&self, cx: &Context<Self>) -> Div {
        let state = &self.manual_selection;
        let count = state.list.as_ref().map_or(0, |list| list.paths().len());
        let expanded = state.expanded && count != 0;
        let detail = if state.list.is_none() {
            pick(
                "无法读取名单，自动划词暂停。请重试或重置名单。",
                "List unavailable. Automatic selection is paused. Retry or reset the list.",
                "無法讀取名單，自動劃詞暫停。請重試或重設名單。",
            )
        } else if !state.synced {
            pick(
                "未确认名单已生效，请重试同步",
                "Could not confirm the list is active. Retry syncing.",
                "未確認名單已生效，請重試同步",
            )
        } else if count == 0 {
            pick(
                "按完整程序路径停用自动划词，仍可用快捷键。名单仅在本机保存。",
                "Disable automatic selection by full app path. Shortcuts still work. Saved on this PC only.",
                "依完整程式路徑停用自動劃詞，仍可用快捷鍵。名單只儲存在本機。",
            )
        } else {
            pick(
                "名单中的程序和无法核对路径的程序仅响应手动快捷键。",
                "Listed apps and apps with unknown paths require the shortcut.",
                "名單中的程式和無法核對路徑的程式僅回應手動快捷鍵。",
            )
        };
        let mut top = entry(!expanded).gap(px(8.)).child(
            general::label(TITLE, detail).when_some(state.error, |label, error| {
                label.child(note(message(error)).text_color(rgb(0xb42318)))
            }),
        );
        if !state.synced {
            top = top.child(
                control("manual-retry", pick("重试", "Retry", "重試"), false).on_click(
                    cx.listener(|this, _, w, cx| {
                        if !this.manual_selection.pending {
                            this.sync_manual(w);
                            cx.notify();
                        }
                    }),
                ),
            );
            if state.list.is_none() {
                top = top.child(
                    control(
                        "manual-reset",
                        pick("重置名单", "Reset list", "重設名單"),
                        false,
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.remove_manual(None, w, cx))),
                );
            }
        } else {
            if count > 0 {
                let label = if expanded {
                    pick("收起", "Hide", "收起").to_owned()
                } else {
                    tr_format!("查看 {count} 个", "Show {count}", "查看 {count} 個")
                };
                top = top.child(
                    action_button("manual-expand", label.into(), false, true).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.manual_selection.expanded = !this.manual_selection.expanded;
                            cx.notify();
                        }),
                    ),
                );
            }
            top = top.child(
                action_button(
                    "manual-pick",
                    pick("添加程序", "Add app", "新增程式").into(),
                    false,
                    !state.pending,
                )
                .on_click(cx.listener(|this, _, w, cx| this.pick_manual(w, cx))),
            );
        }
        let mut group = group().mt(px(8.)).child(self.spot(TITLE, top));
        if expanded && let Some(list) = &state.list {
            for (i, path) in list.paths().enumerate() {
                let path = path.to_owned();
                let name = path.rsplit('\\').next().unwrap_or(&path).to_owned();
                group = group.child(
                    entry(i + 1 == count)
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(div().text_size(px(13.)).text_ellipsis().child(name))
                                .child(note(path.clone()).text_size(px(12.)).text_ellipsis()),
                        )
                        .child(
                            action_button(
                                ("manual-remove", i),
                                tr("移除").into(),
                                false,
                                state.synced && !state.pending,
                            )
                            .aria_label(format!("{} {path}", tr("移除")))
                            .on_click(cx.listener(
                                move |this, _, w, cx| this.remove_manual(Some(path.clone()), w, cx),
                            )),
                        ),
                );
            }
        }
        group
    }
}
