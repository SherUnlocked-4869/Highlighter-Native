//! About and opt-in update channel. Release source and signing certificate
//! are user-supplied at runtime; nothing checks the network on startup.
use super::*;
use gpui::WeakEntity;
use highlighter_host::{recording as host_recording, update as host_update};
use std::path::PathBuf;
use std::time::Duration;

fn build_label() -> String {
    use highlighter_host::build_id::{UNKNOWN, current};
    let id = current();
    let state = match id.state {
        "clean" => tr("源码已提交"),
        "dirty" => tr("含未提交源码"),
        _ => tr("源码状态未知"),
    };
    let number = if id.number == UNKNOWN {
        tr("未知")
    } else {
        id.number
    };
    let commit = if id.commit == UNKNOWN {
        tr("未知")
    } else {
        id.commit
    };
    platform_win::tr_format!(
        "构建 {number} · 提交 {commit} · {state}",
        "Build {number} · Commit {commit} · {state}",
        "組建 {number} · 提交 {commit} · {state}",
        number = number,
        commit = commit,
        state = state
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    Check,
    Download,
    Install,
}

fn same_source(checked: Option<&str>, draft: &str) -> bool {
    checked.is_some_and(|s| !s.is_empty() && s == draft.trim())
}

pub(super) struct Page {
    home: WeakEntity<Home>,
    source: Entity<input::TextInput>,
    saved_source: String,
    checked_source: Option<String>,
    expanded: bool,
    source_error: bool,
    busy: Option<Busy>,
    release: Option<host_update::Release>,
    available: bool,
    downloaded: Option<PathBuf>,
    message: Option<String>,
}

impl Page {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Self>, home: WeakEntity<Home>) -> Self {
        let loaded = host_update::load_source();
        let (value, message) = match loaded {
            Ok(value) => (value, None),
            Err(error) => (String::new(), Some(error.to_owned())),
        };
        let source = input::field(
            cx,
            w,
            "更新源地址",
            "https://example.com/update.json",
            0,
            value.clone(),
        );
        source.update(cx, |field, _| field.compact = true);
        cx.observe(&source, |this, source, cx| {
            if this.checked_source.is_some()
                && !same_source(this.checked_source.as_deref(), source.read(cx).query())
            {
                this.invalidate();
                this.message = Some("更新源已修改，请保存并重新检查".into());
                cx.notify();
            }
        })
        .detach();
        Self {
            home,
            source,
            saved_source: value,
            checked_source: None,
            expanded: false,
            source_error: message.is_some(),
            busy: None,
            release: None,
            available: false,
            downloaded: None,
            message,
        }
    }

    pub(super) fn expand_source(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.expanded = true;
        w.focus(&self.source.focus_handle(cx), cx);
        cx.notify();
    }

    fn invalidate(&mut self) {
        self.checked_source = None;
        self.release = None;
        self.available = false;
        self.downloaded = None;
    }

    fn current(&self, cx: &App) -> bool {
        same_source(self.checked_source.as_deref(), self.source.read(cx).query())
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.invalidate();
        let source = self.source.read(cx).query().trim().to_owned();
        if let Err(error) = host_update::save_source(&source) {
            self.source_error = true;
            self.message = Some(error.to_owned());
            cx.notify();
            return;
        }
        self.saved_source = source.clone();
        self.source_error = false;
        if source.is_empty() {
            self.message = Some("未配置更新源；发布源与签名证书尚未落实。".to_owned());
            cx.notify();
            return;
        }
        self.busy = Some(Busy::Check);
        self.checked_source = Some(source.clone());
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { host_update::check(&source) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                if !this.current(cx) {
                    this.invalidate();
                    this.message = Some("更新源已修改，请保存并重新检查".into());
                    cx.notify();
                    return;
                }
                match result {
                    Ok(release) => {
                        this.available = host_update::is_newer(
                            &release.version,
                            &host_update::current_version(),
                        )
                        .unwrap_or(false);
                        this.release = Some(release);
                    }
                    Err(error) => this.message = Some(error.to_owned()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn download(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() || !self.available || !self.current(cx) {
            return;
        }
        let Some(release) = self.release.clone() else {
            return;
        };
        self.busy = Some(Busy::Download);
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { host_update::download(&release) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                if !this.current(cx) {
                    this.invalidate();
                    this.message = Some("更新源已修改，请保存并重新检查".into());
                    cx.notify();
                    return;
                }
                match result {
                    Ok(path) => {
                        this.downloaded = Some(path);
                        this.message = Some("更新已下载并通过校验，可安装。".to_owned());
                    }
                    Err(error) => this.message = Some(error.to_owned()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || !self.available || !self.current(cx) {
            return;
        }
        let (Some(release), Some(path)) = (self.release.clone(), self.downloaded.clone()) else {
            return;
        };
        let packed = Home::request(w, RECORD_STATUS);
        if packed == 0 {
            self.message = Some("无法通知主进程，请稍后重试".to_owned());
            cx.notify();
            return;
        }
        if host_recording::unpack(packed).active() {
            self.message = Some("正在录制，已暂缓安装更新".to_owned());
            cx.notify();
            return;
        }
        let busy = self
            .home
            .upgrade()
            .is_some_and(|home| home.read(cx).system.busy());
        if busy {
            self.message = Some("数据迁移或备份尚未完成，已暂缓安装更新".to_owned());
            cx.notify();
            return;
        }
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            tr("安装更新并退出 Highlighter？"),
            Some(tr("安装更新将关闭 Highlighter、贴图和编辑窗口，并打开已校验的安装程序；安装程序保留手动选择安装目录的步骤。请先保存工作。")),
            &[tr("退出并安装"), tr("取消")],
            cx,
        );
        self.busy = Some(Busy::Install);
        self.message = None;
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let confirmed = matches!(answer.await, Ok(0));
            if !confirmed {
                let _ = this.update_in(cx, |this, _, cx| {
                    this.busy = None;
                    this.message = None;
                    cx.notify();
                });
                return;
            }
            let verified = cx
                .background_spawn(async move {
                    host_update::verify_installer(&release, &path).map(|()| release)
                })
                .await;
            let release = match verified {
                Ok(release) => release,
                Err(error) => {
                    let _ = this.update_in(cx, |this, _, cx| {
                        this.busy = None;
                        this.message = Some(error.to_owned());
                        cx.notify();
                    });
                    return;
                }
            };
            let unchanged = this.update_in(cx, |this, _, cx| {
                let same =
                    this.current(cx) && this.available && this.release.as_ref() == Some(&release);
                if !same {
                    this.busy = None;
                    this.invalidate();
                    this.message = Some("更新源已修改，请保存并重新检查".into());
                    cx.notify();
                }
                same
            });
            if !matches!(unchanged, Ok(true)) {
                return;
            }
            if let Err(error) = host_update::request_install(&release) {
                let _ = this.update_in(cx, |this, _, cx| {
                    this.busy = None;
                    this.message = Some(error.to_owned());
                    cx.notify();
                });
                return;
            }
            let _ = this.update_in(cx, |this, _, cx| {
                this.message = Some("正在退出并启动安装程序…".to_owned());
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update_in(cx, |this, _, cx| {
                if matches!(this.busy, Some(Busy::Install)) {
                    this.busy = None;
                    this.message = Some(
                        "未能启动安装程序，请确认已停止录制且没有正在进行的迁移或备份后重试。"
                            .to_owned(),
                    );
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Page {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy.is_some();
        let check = control("update-check", "保存并检查更新", !busy).tab_index(0);
        let check = if busy {
            check.tab_stop(false).opacity(0.55).cursor_default()
        } else {
            check.on_click(cx.listener(|this, _, _, cx| this.check(cx)))
        };
        let mut actions = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(check);
        if self.available && self.downloaded.is_none() {
            let download = control("update-download", "下载并校验", !busy).tab_index(0);
            actions = actions.child(if busy {
                download.tab_stop(false).opacity(0.55).cursor_default()
            } else {
                download.on_click(cx.listener(|this, _, _, cx| this.download(cx)))
            });
        }
        if self.downloaded.is_some() {
            let install = control("update-install", "安装更新", !busy).tab_index(0);
            actions = actions.child(if busy {
                install.tab_stop(false).opacity(0.55).cursor_default()
            } else {
                install.on_click(cx.listener(|this, _, w, cx| this.install(w, cx)))
            });
        }
        let state = match self.busy {
            Some(Busy::Check) => Some("正在检查更新…"),
            Some(Busy::Download) => Some("正在下载并校验更新…"),
            Some(Busy::Install) => Some("正在退出并启动安装程序…"),
            None => None,
        };
        let required = general::advanced_visible(
            false,
            &self.saved_source,
            self.source.read(cx).query(),
            self.source_error || busy,
        );
        let mut group = toolbar::group();
        if self.expanded || required {
            if !required {
                actions = actions.child(
                    control("collapse-source", "收起高级选项", false)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.expanded = false;
                            cx.notify();
                        })),
                );
            }
            group = group
                .child(
                    toolbar::entry(false)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(14.))
                                .child(tr("更新源地址"))
                                .child(note("HTTPS 更新清单地址；留空保存可清除")),
                        )
                        .child(
                            div()
                                .w(gpui::relative(0.56))
                                .max_w(px(420.))
                                .min_w_0()
                                .h(px(32.))
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(0xd7e1ec))
                                .bg(rgb(0xffffff))
                                .child(self.source.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .py(px(8.))
                        .child(actions),
                );
        } else {
            group = group.child(
                div().py(px(6.)).child(
                    control("expand-source", "高级 · 更新源地址", false)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, w, cx| this.expand_source(w, cx))),
                ),
            );
        }
        if let Some(release) = &self.release {
            let caption = if self.available {
                platform_win::tr_format!(
                    "发现新版本：{version}",
                    "New version available: {version}",
                    "發現新版本：{version}",
                    version = release.version
                )
            } else {
                platform_win::tr_format!(
                    "已是最新版本（{version}）",
                    "Up to date ({version})",
                    "已是最新版本（{version}）",
                    version = host_update::current_version()
                )
            };
            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .py(px(8.))
                .border_t_1()
                .border_color(rgb(0xe0e6ee))
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(caption);
            if self.available && !release.notes.is_empty() {
                card = card
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::NORMAL)
                            .child(note(tr("更新说明"))),
                    )
                    .child(note(release.notes.clone()));
            }
            group = group.child(card);
        }
        if let Some(path) = &self.downloaded {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            group = group.child(div().pb(px(8.)).child(note(platform_win::tr_format!(
                "已下载并通过校验：{name}",
                "Downloaded and verified: {name}",
                "已下載並通過校驗：{name}",
                name = name
            ))));
        }
        if let Some(message) = &self.message {
            group = group.child(
                div()
                    .pb(px(8.))
                    .child(note(platform_win::locale::tr_error(message))),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title("Highlighter"))
            .child(note(format!("Highlighter Native  {}", host_update::current_version())))
            .child(note(build_label()))
            .child(toolbar::heading("软件更新"))
            .child(note(
                "发布源与签名证书尚未落实：未配置 HTTPS 更新清单地址时不会联网；安装包必须同时通过 SHA-256 与代码签名校验。",
            ))
            .child(group)
            .when(state.is_some(), |page| {
                page.child(note(state.unwrap_or_default()))
            })
    }
}

#[test]
fn a_check_or_download_cannot_float_to_a_different_update_source() {
    let a = "https://example.com/a.json";
    assert!(same_source(Some(a), &format!(" {a} ")));
    assert!(!same_source(None, a));
    assert!(!same_source(Some(""), ""));
    assert!(!same_source(Some(a), ""));
    assert!(!same_source(Some(a), "https://example.com/b.json"));
}
