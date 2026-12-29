use super::*;

fn normalized(url: &str) -> Result<String, String> {
    Ok(ai::endpoint(url)?.as_str().trim_end_matches('/').to_owned())
}

fn headers(text: &str) -> Result<BTreeMap<String, String>, String> {
    const INVALID: &str = "请求头格式无效。请检查名称、值、重复项和凭据字段。";
    let mut names = HashSet::new();
    let mut headers = BTreeMap::new();
    for line in text.lines().filter(|s| !s.trim().is_empty()) {
        let (name, val) = line.split_once(':').ok_or(INVALID)?;
        let (name, val) = (name.trim(), val.trim());
        if headers.len() == 10
            || !ai::valid_header(name, val)
            || !names.insert(name.to_ascii_lowercase())
        {
            return Err(INVALID.into());
        }
        headers.insert(name.to_owned(), val.to_owned());
    }
    Ok(headers)
}

use detail::Detail;
pub(super) struct Editor {
    pub name: Field,
    pub url: Field,
    pub key: Field,
    headers: Field,
    timeout: Field,
    path: Field,
    list_path: Field,
    stream: usize,
    pub enabled: bool,
    protocol: usize,
    advanced: bool,
    clear: bool,
    visible: bool,
    rename: bool,
    pub models: Vec<Model>,
    // Keep the saved identity across ID edits, prepended imports and deletions.
    origins: Vec<Option<String>>,
    scroll: gpui::ScrollHandle,
    _url_blur: gpui::Subscription,
    pub detail: Option<Detail>,
    pub models_verified: bool,
    pending: Option<usize>,
    pub feedback: String,
}

fn key_field(has_key: bool, w: &mut Window, cx: &mut Context<Models>) -> Field {
    let key = field(
        "API 密钥",
        if has_key {
            "已配置——输入新值可替换"
        } else {
            "API Key"
        },
        "",
        w,
        cx,
    );
    key.update(cx, |f, _| f.set_password(true));
    key
}

fn split_endpoint(raw: &str) -> (&str, Option<usize>) {
    let base = raw.trim_end_matches('/');
    for (suffix, protocol) in [
        ("/chat/completions", Some(0)),
        ("/responses", Some(1)),
        ("/models", None),
    ] {
        if let Some(prefix) = base.strip_suffix(suffix)
            && !prefix.ends_with(":/")
        {
            return (prefix, protocol);
        }
    }
    (base, None)
}

impl Editor {
    pub fn new(base: &Provider, w: &mut Window, cx: &mut Context<Models>) -> Self {
        let headers = field(
            "自定义请求头",
            "X-Title: Highlighter",
            &base
                .headers
                .iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join("\n"),
            w,
            cx,
        );
        headers.update(cx, |f, _| f.multiline(3));
        let url = field(
            "API 地址",
            "https://api.example.com/v1",
            &base.base_url,
            w,
            cx,
        );
        let token = url.entity_id();
        let url_blur = cx.on_blur(&url.focus_handle(cx), w, move |this, w, cx| {
            let Some(e) = this
                .cards
                .iter_mut()
                .filter_map(|c| c.editor.as_mut())
                .find(|e| e.url.entity_id() == token)
            else {
                return;
            };
            let raw = value(&e.url, cx);
            let (prefix, protocol) = split_endpoint(raw);
            if prefix != raw && ai::endpoint(prefix).is_ok() {
                if let Some(index) = protocol {
                    e.protocol = index;
                }
                input::sync_text(&e.url, &prefix.to_owned(), w, cx);
                input::notify_after_edit(cx);
            }
        });
        let c = &base.connection;
        Self {
            name: field("显示名称", "显示名称", &base.name, w, cx),
            url,
            key: key_field(base.has_api_key, w, cx),
            headers,
            timeout: field(
                "请求超时",
                "系统默认",
                &c.timeout_secs.map(|s| s.to_string()).unwrap_or_default(),
                w,
                cx,
            ),
            path: field("请求路径", "/chat/completions", &c.request_path, w, cx),
            list_path: field("模型列表路径", "/models", &c.models_path, w, cx),
            stream: match c.streaming {
                None => 0,
                Some(true) => 1,
                Some(false) => 2,
            },
            enabled: base.enabled,
            protocol: usize::from(base.protocol == PROTOCOLS[1].0),
            advanced: false,
            clear: false,
            visible: false,
            rename: false,
            models: base.models.clone(),
            origins: base.models.iter().map(|m| Some(m.id.clone())).collect(),
            scroll: gpui::ScrollHandle::new(),
            _url_blur: url_blur,
            models_verified: base.models_verified,
            detail: base.models.first().map(|m| Detail::new(0, m, w, cx)),
            pending: None,
            feedback: String::new(),
        }
    }
    pub fn read(&self, base: &Provider, cx: &App) -> Result<Provider, String> {
        let name = value(&self.name, cx);
        let (url, protocol) = split_endpoint(value(&self.url, cx));
        let key = value(&self.key, cx);
        if name.is_empty() {
            return Err("供应商显示名称不能为空".into());
        }
        if url.is_empty() {
            return Err("API 地址不能为空".into());
        }
        if name.chars().count() > 100 || url.len() > 2048 || key.len() > 512 {
            return Err("请将名称、API 地址和密钥分别限制在 100、2048、512 个字符以内".into());
        }
        let base_url = normalized(url)?;
        let same = normalized(&base.base_url).as_ref() == Ok(&base_url);
        if base.has_api_key && !same && key.is_empty() && !self.clear {
            return Err("API 地址已更改，请重新输入 API 密钥".into());
        }
        let connection = ai::Connection {
            streaming: match self.stream {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            },
            request_path: value(&self.path, cx).to_owned(),
            models_path: value(&self.list_path, cx).to_owned(),
            timeout_secs: match value(&self.timeout, cx) {
                "" => None,
                n => Some(n.parse().map_err(|_| "超时请填写 1 至 600 秒")?),
            },
        };
        connection.validate()?;
        let mut models = self.models.clone();
        if let Some(d) = &self.detail {
            models[d.index] = d.read(cx)?;
        }
        let mut ids = HashSet::new();
        for m in &models {
            if !ids.insert(&m.id) {
                return Err(platform_win::tr_format!(
                    "模型 ID 重复：{}",
                    "Duplicate model ID: {}",
                    "模型 ID 重複：{}",
                    m.id
                ));
            }
        }
        let protocol = PROTOCOLS[protocol.unwrap_or(self.protocol)].0;
        Ok(Provider {
            id: base.id.clone(),
            preset_id: base.preset_id.clone(),
            models_verified: self.models_verified && same && base.protocol == protocol,
            name: name.to_owned(),
            base_url,
            protocol: protocol.into(),
            enabled: self.enabled,
            api_key: String::new(),
            has_api_key: base.has_api_key && same && !self.clear,
            clear_key: self.clear && key.is_empty(),
            connection,
            headers: headers(value(&self.headers, cx))?,
            models,
        })
    }
    pub fn has_rows(&self) -> bool {
        !self.models.is_empty()
    }
    pub fn follow_renames(&self, provider: &Provider, assignments: &mut [Assignment]) {
        for a in assignments
            .iter_mut()
            .filter(|a| a.provider_id == provider.id && a.feature != ai::image_translate::FEATURE)
        {
            if let Some(index) = self
                .origins
                .iter()
                .position(|id| id.as_ref() == Some(&a.model))
                && let Some(m) = provider.models.get(index)
            {
                a.model.clone_from(&m.id);
            }
        }
    }
    pub fn reveal(&mut self, target: &str, w: &mut Window, cx: &mut Context<Models>) {
        let input = match target {
            "API 地址" => Some(&self.url),
            "API 密钥" => Some(&self.key),
            "自定义请求头" => {
                self.advanced = true;
                Some(&self.headers)
            }
            "请求超时" => {
                self.advanced = true;
                Some(&self.timeout)
            }
            "请求路径" => {
                self.advanced = true;
                Some(&self.path)
            }
            "模型列表路径" => {
                self.advanced = true;
                Some(&self.list_path)
            }
            _ => None,
        };
        if let Some(f) = input {
            w.focus(&f.focus_handle(cx), cx);
        } else if let Some(m) = self.models.first() {
            let d = self.detail.get_or_insert_with(|| Detail::new(0, m, w, cx));
            d.focus(target, w, cx);
        }
    }
    pub fn ids(&self, cx: &App) -> HashSet<String> {
        self.models
            .iter()
            .enumerate()
            .map(|(j, m)| {
                self.detail
                    .as_ref()
                    .filter(|d| d.index == j)
                    .map_or_else(|| m.id.clone(), |d| value(&d.id, cx).to_owned())
            })
            .collect()
    }
    pub(super) fn flush(&mut self, cx: &App) -> bool {
        if let Some(d) = &self.detail {
            match d.read(cx) {
                Ok(m)
                    if !self
                        .models
                        .iter()
                        .enumerate()
                        .any(|(i, item)| i != d.index && item.id == m.id) =>
                {
                    self.models[d.index] = m
                }
                Ok(_) => {
                    self.feedback = "模型 ID 重复".into();
                    return false;
                }
                Err(error) => {
                    self.feedback = error;
                    return false;
                }
            }
        }
        self.detail = None;
        self.feedback.clear();
        true
    }
    pub fn expand(&mut self, index: usize, w: &mut Window, cx: &mut Context<Models>) {
        if self.flush(cx) {
            self.detail = self.models.get(index).map(|m| Detail::new(index, m, w, cx));
            if self.detail.is_some() {
                self.scroll.scroll_to_top_of_item(index);
            }
        }
    }
    pub fn append(
        &mut self,
        models: impl IntoIterator<Item = Model>,
        w: &mut Window,
        cx: &mut Context<Models>,
    ) {
        if !self.flush(cx) {
            return;
        }
        let mut existing = self.ids(cx);
        let count = self.models.len();
        let added: Vec<_> = models
            .into_iter()
            .filter(|m| existing.insert(m.id.clone()))
            .take(MAX_MODELS.saturating_sub(count))
            .collect();
        let n = added.len();
        self.origins.splice(0..0, std::iter::repeat_n(None, n));
        self.models.splice(0..0, added);
        self.expand(0, w, cx);
        self.feedback = if count == MAX_MODELS {
            FULL.into()
        } else if n == 0 {
            "没有新的模型可导入".into()
        } else {
            platform_win::tr_format!(
                "已导入 {n} 个模型",
                "Imported {n} models",
                "已匯入 {n} 個模型"
            )
        };
    }

    fn connection(
        &self,
        i: usize,
        preset: Option<&'static presets::Preset>,
        hit: Option<&search::Highlight>,
        picker: &Picker,
        narrow: bool,
        cx: &mut Context<Models>,
    ) -> Div {
        let mut content = panel().p_3();
        if let Some(p) = preset.filter(|p| p.id == "qwen") {
            let region = if value(&self.url, cx) == p.url {
                0
            } else if value(&self.url, cx) == presets::SINGAPORE {
                1
            } else {
                2
            };
            content = content.child(
                line()
                    .flex_wrap()
                    .child(note("服务地域").w(px(75.)))
                    .child(picker.setting(
                        "provider-region", "服务地域", ["北京", "新加坡", "自定义"],
                        region, 124., true, cx,
                        move |this, k, w, cx| {
                            let e = this.editor(i);
                            if k == 2 {
                                w.focus(&e.url.focus_handle(cx), cx);
                            } else {
                                e.change_address(
                                    if k == 0 { p.url } else { presets::SINGAPORE },
                                    w,
                                    cx,
                                );
                            }
                        },
                    ))
                    .child(note("密钥需与地域一致").text_size(px(12.))),
            );
        }
        let key = line()
            .child(note("API 密钥").w(px(75.)))
            .child(textbox(&self.key))
            .child(
                control(
                    "key-mask",
                    if self.visible { "隐藏" } else { "显示" },
                    false,
                )
                .px_2()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let e = this.editor(i);
                    e.visible = !e.visible;
                    e.key.update(cx, |input, cx| {
                        input.reveal_password(e.visible);
                        cx.notify();
                    });
                    cx.notify();
                })),
            )
            .child(
                control("clear-key", "清除", false)
                    .px_2()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let e = this.editor(i);
                        e.key = key_field(false, w, cx);
                        e.pending = None;
                        e.clear = true;
                        e.visible = false;
                        e.feedback = "保存后清除密钥，取消可恢复".into();
                        cx.notify();
                    })),
            );
        let url = line()
            .flex_1()
            .child(note("API 地址").w(px(75.)))
            .child(textbox(&self.url))
            .when_some(preset.filter(|p| !p.url.is_empty()), |v, p| {
                v.child(
                    control("url-default", "重置", false)
                        .px_2()
                        .aria_label(tr("恢复预设地址"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let e = this.editor(i);
                            let target =
                                if p.id == "qwen" && value(&e.url, cx) == presets::SINGAPORE {
                                    presets::SINGAPORE
                                } else {
                                    p.url
                                };
                            e.change_address(target, w, cx);
                            e.protocol = usize::from(p.id == "openai");
                            cx.notify();
                        })),
                )
            });
        let protocols = picker.setting(
            "provider-protocol", "API 协议", ["Chat Completions", "Responses"],
            self.protocol, 158., true, cx,
            move |this, k, _, _| this.editor(i).protocol = k,
        );
        content = content
            .child(search::mark(hit, &["API 密钥"], key))
            .child(
                (if narrow { stack() } else { line() })
                    .child(search::mark(hit, &["API 地址"], url))
                    .child(search::mark(
                        hit,
                        &["API 协议"],
                        line().child(note("协议")).child(protocols),
                    )),
            )
            .child(
                line()
                    .id("advanced")
                    .role(Role::Button)
                    .aria_label(tr("高级连接设置"))
                    .aria_expanded(self.advanced)
                    .tab_index(0)
                    .cursor_pointer()
                    .child(motion::chevron(self.advanced, rgb(0x637486)))
                    .child(note("高级连接设置"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let e = this.editor(i);
                        e.advanced = !e.advanced;
                        cx.notify();
                    })),
            );
        if self.advanced {
            let item = |label: &'static str, f: &Field| {
                search::mark(
                    hit,
                    &[label],
                    line()
                        .flex_1()
                        .child(note(label).w(px(84.)))
                        .child(textbox(f)),
                )
            };
            let pair = || if narrow { stack() } else { line() };
            let endpoint = match value(&self.path, cx) {
                "" if self.protocol == 1 => "/responses",
                "" => "/chat/completions",
                p => p,
            }
            .to_owned();
            content = content
                .child(
                    pair().child(item("请求超时", &self.timeout)).child(
                        line()
                            .child(note("秒"))
                            .child(note("流式输出"))
                            .child(picker.setting(
                                "provider-stream", "流式输出", ["自动", "开启", "关闭"],
                                self.stream, 102., true, cx,
                                move |this, k, _, _| this.editor(i).stream = k,
                            )),
                    ),
                )
                .child(
                    pair()
                        .child(item("请求路径", &self.path))
                        .child(item("模型列表路径", &self.list_path)),
                )
                .child(
                    note(format!(
                        "{}　{}{}",
                        tr("请求预览"),
                        value(&self.url, cx).trim_end_matches('/'),
                        endpoint
                    ))
                    .text_ellipsis(),
                )
                .child(item("自定义请求头", &self.headers))
                .child(
                    note("每行填写一组名称和值，最多 10 个。密钥请填在 API 密钥栏。")
                        .text_size(px(12.)),
                );
        }
        content
    }
    fn change_address(&mut self, url: &str, w: &mut Window, cx: &mut Context<Models>) {
        if value(&self.url, cx) != url {
            input::sync_text(&self.url, url, w, cx);
            self.key = key_field(false, w, cx);
            self.pending = None;
            self.visible = false;
            self.feedback = "API 地址已更改，请重新输入 API 密钥".into();
        }
    }

    pub fn view(
        &self,
        i: usize,
        card: &Card,
        hit: Option<&search::Highlight>,
        picker: &Picker,
        narrow: bool,
        cx: &mut Context<Models>,
    ) -> Div {
        let preset = presets::find(&card.base);
        let mut title = stack().gap(px(3.)).flex_1();
        if self.rename {
            title = title.child(line().child(textbox(&self.name)).child(
                control("done-name", "确定", false).on_click(cx.listener(move |this, _, _, cx| {
                    this.editor(i).rename = false;
                    cx.notify();
                })),
            ));
        } else {
            title = title.child(
                line()
                    .child(
                        bold(value(&self.name, cx).to_owned())
                            .text_size(px(18.))
                            .min_w_0()
                            .text_ellipsis(),
                    )
                    .child(control("rename", "编辑", false).h(px(26.)).px_2().on_click(
                        cx.listener(move |this, _, w, cx| {
                            let e = this.editor(i);
                            e.rename = true;
                            w.focus(&e.name.focus_handle(cx), cx);
                            cx.notify();
                        }),
                    )),
            );
        }
        let mut links = line().flex_wrap();
        if let Some(p) = preset {
            for (label, url) in [("获取密钥", p.key), ("官方文档", p.site)] {
                if !url.is_empty() {
                    links = links.child(
                        line()
                            .id(label)
                            .cursor_pointer()
                            .tab_index(0)
                            .role(Role::Button)
                            .aria_label(tr(label))
                            .gap(px(2.))
                            .rounded(general::edge(5.))
                            .border_1().border_color(gpui::transparent_black())
                            .px(px(4.)).py(px(2.))
                            .text_color(field_focus_color())
                            .hover(|v| v.bg(gpui::rgb(general::colors().hover)))
                            .focus_visible(|v| v.border_color(field_focus_color()))
                            .child(div().text_size(px(12.)).child(tr(label)))
                            .child(fluent("\u{e8a7}", 11.))
                            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url))),
                    );
                }
            }
            if p.group == 4 {
                links = links.child(plans::badge());
            }
            title = title.child(links);
        }
        let header = line()
            .child(card.brand.badge(if narrow { 36. } else { 45. }))
            .child(title)
            .child(note(if self.enabled {
                "已启用"
            } else {
                "已停用"
            }))
            .child(
                switch("provider-enabled", "启用状态", self.enabled).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let e = this.editor(i);
                        e.enabled = !e.enabled;
                        cx.notify();
                    },
                )),
            )
            .child(
                control("delete", "删除", false)
                    .aria_label(tr("删除供应商"))
                    .px_2()
                    .on_click(cx.listener(move |this, _, w, cx| this.delete(i, w, cx))),
            );
        let mut actions = line()
            .flex_wrap()
            .child(bold("模型管理"))
            .child(note(self.models.len().to_string()))
            .child(div().flex_1());
        if let Some(p) = preset.filter(|p| !p.models.is_empty()) {
            actions = actions.child(control("recommended", "推荐模型", false).px_2().on_click(
                cx.listener(move |this, _, w, cx| {
                    let provider = this.cards[i].base.clone();
                    this.import_dialog(provider, p.models().collect(), false, w, cx);
                    cx.notify();
                }),
            ));
        }
        actions = actions
            .child(
                control(
                    "fetch",
                    if self.pending == Some(MAX_MODELS) {
                        "获取中"
                    } else {
                        "获取模型"
                    },
                    false,
                )
                .px_2()
                .on_click(cx.listener(move |this, _, w, cx| this.request(i, None, w, cx))),
            )
            .child(
                add_button("add", "手动添加", false, true)
                    .px_2()
                    .on_click(cx.listener(move |this, _, w, cx| this.manual(i, w, cx))),
            );
        let mut view = stack()
            .flex_1()
            .gap(px(12.))
            .child(header)
            .child(self.connection(i, preset, hit, picker, narrow, cx))
            .child(search::mark(hit, &["模型目录"], actions));
        if !self.feedback.is_empty() {
            view = view.child(
                note(platform_win::locale::tr_error(&self.feedback))
                    .p_2()
                    .rounded(general::edge(6.))
                    .bg(rgb(0xe3edf9)),
            );
        }
        if self.models.is_empty() {
            return view.child(panel().p_3().child(note("请先获取或手动添加模型")));
        }
        let mut list = panel()
            .gap(px(0.))
            .id(("provider-models", i))
            .max_h(px(if narrow { 520. } else { 408. }))
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let url = value(&self.url, cx).to_owned();
        for (j, model) in self.models.iter().enumerate() {
            let detail = self.detail.as_ref().filter(|d| d.index == j);
            let draft = detail.and_then(|d| d.read(cx).ok());
            let m = draft.as_ref().unwrap_or(model);
            let open = detail.is_some();
            let toggle = move |this: &mut Models,
                               _: &gpui::ClickEvent,
                               w: &mut Window,
                               cx: &mut Context<Models>| {
                let e = this.editor(i);
                if open {
                    e.flush(cx);
                } else {
                    e.expand(j, w, cx);
                }
                cx.notify();
            };
            let name = stack()
                .id("edit-model-name")
                .cursor_pointer()
                .on_click(cx.listener(toggle))
                .gap(px(0.))
                .flex_1()
                .child(bold(m.name.clone()).text_ellipsis())
                .child(note(m.id.clone()).text_size(px(12.)).text_ellipsis());
            let mut row = line()
                .p_2()
                .when(open, |v| v.bg(rgb(0xf5f9ff)))
                .child(name)
                .when(!narrow, |v| v.child(detail::tags(m, &url)))
                .child(
                    control(
                        "test",
                        if self.pending == Some(j) {
                            "测试中"
                        } else {
                            "测试"
                        },
                        false,
                    )
                    .px_2()
                    .on_click(cx.listener(move |this, _, w, cx| this.request(i, Some(j), w, cx))),
                )
                .child(
                    disclosure("edit", if open { "收起" } else { "编辑" }, open)
                        .px_2()
                        .on_click(cx.listener(toggle)),
                );
            row = row.child(
                icon_action("remove", tr("删除模型"), "\u{e74d}", true)
                    .tooltip(|_, cx| cx.new(|_| crate::panel_chrome::Hint("删除模型")).into())
                    .size(px(32.))
                    .text_color(gpui::rgb(general::colors().danger))
                    .on_click(cx.listener(move |this, _, w, cx| this.remove_model(i, j, w, cx))),
            );
            let mut block = stack()
                .id(("model-row", j))
                .gap(px(0.))
                .when(j > 0, |v| v.border_t_1().border_color(rgb(0xe0e6ee)))
                .child(row);
            if narrow {
                block = block.child(detail::tags(m, &url).px_2().pb_2());
            }
            if let Some(d) = detail {
                block = block.child(enter(
                    d.view(i, &url, hit, picker, narrow, cx),
                    ("model-detail", j),
                    Effect::Section,
                ));
            }
            list = list.child(block);
        }
        view.child(list)
    }
}

impl Models {
    fn remove_model(&mut self, i: usize, j: usize, w: &mut Window, cx: &mut Context<Self>) {
        let e = self.editor(i);
        let token = e.key.entity_id();
        let model = e.models[j].clone();
        let confirm = w.prompt(
            gpui::PromptLevel::Warning,
            tr("删除模型"),
            Some(&model.id),
            &[tr("删除"), tr("取消")],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(0) = confirm.await {
                let _ = this.update_in(cx, |this, _, cx| {
                    let Some(e) = this
                        .cards
                        .get_mut(i)
                        .and_then(|c| c.editor.as_mut())
                        .filter(|e| e.key.entity_id() == token && e.models.get(j) == Some(&model))
                    else {
                        return;
                    };
                    e.models.remove(j);
                    e.origins.remove(j);
                    if let Some(d) = &mut e.detail {
                        if d.index == j {
                            e.detail = None;
                        } else if d.index > j {
                            d.index -= 1;
                        }
                    }
                    e.feedback.clear();
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn request(&mut self, i: usize, test: Option<usize>, w: &mut Window, cx: &mut Context<Models>) {
        if self.editor(i).pending.is_some() {
            return;
        }
        let mut provider = match self.cards[i].read(cx) {
            Ok(p) => p,
            Err(error) => {
                self.editor(i).feedback = error;
                cx.notify();
                return;
            }
        };
        let e = self.editor(i);
        let token = e.key.entity_id();
        provider.api_key = value(&e.key, cx).to_owned();
        e.pending = Some(test.unwrap_or(MAX_MODELS));
        e.feedback.clear();
        cx.notify();
        let task = cx.background_spawn(async move {
            let start = std::time::Instant::now();
            let result = if let Some(j) = test {
                provider.models.swap(0, j);
                let result = ai::connect(&provider).map(|_| Vec::new());
                provider.models.swap(0, j);
                result
            } else {
                ai::fetch_models(&provider)
            };
            let key = zeroize::Zeroizing::new(std::mem::take(&mut provider.api_key));
            (provider, key, result, start.elapsed().as_millis())
        });
        cx.spawn_in(w, async move |this, cx| {
            let (provider, key, result, ms) = task.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(card) = this.cards.iter_mut().find(|c| c.base.id == provider.id) else {
                    return;
                };
                let Some(e) = card.editor.as_mut() else {
                    return;
                };
                if e.pending.is_none() || e.key.entity_id() != token {
                    return;
                }
                e.pending = None;
                cx.notify();
                if !card.expanded
                    || this.features.is_some()
                    || this.dialog.is_some()
                    || value(&e.key, cx) != key.as_str()
                    || e.read(&card.base, cx).as_ref() != Ok(&provider)
                {
                    return;
                }
                match result {
                    Err(error) => e.feedback = error,
                    Ok(_) if test.is_some() => {
                        let m = &provider.models[test.unwrap()];
                        e.feedback = format!("{} · {} · {ms} ms", m.name, tr("连接成功"));
                    }
                    Ok(models) if models.is_empty() => {
                        e.feedback = "未获取到模型，已保留当前模型目录".into()
                    }
                    Ok(mut models) => {
                        for model in &mut models {
                            model.capabilities =
                                presets::recommended(&provider.base_url, &model.id);
                        }
                        this.import_dialog(provider, models, true, w, cx);
                    }
                }
            });
        })
        .detach();
    }
}
