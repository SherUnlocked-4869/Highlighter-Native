use super::*;

impl Review {
    pub(super) fn clear_resume(&mut self, cx: &mut Context<Page>) {
        if let Some(job) = self.resume.take() {
            cx.background_spawn(async move { drop(job) }).detach();
        }
    }

    fn specs(&self) -> Option<Vec<StepSpec>> {
        self.rows
            .iter()
            .filter(|m| m.included)
            .map(|m| {
                let proof = m.approved?;
                (proof.point.time_ms() == m.time && Some(proof.point.source) == self.source).then(
                    || StepSpec {
                        proof,
                        description: m.description.clone(),
                    },
                )
            })
            .collect::<Option<Vec<_>>>()
            .filter(|list| !list.is_empty())
    }
}

impl Page {
    pub(super) fn confirm_steps(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.steps_mut() else { return };
        if !s.loading && !s.discard && s.phase == Phase::Edit && s.capture(cx) {
            if s.count() == 0 {
                s.error = Some("请至少选择一个标记");
            } else if let Some(at) = pending(&s.rows, 0) {
                self.select_step(at, w, cx);
            } else if s.specs().is_some() {
                s.error = None;
                s.phase = Phase::Confirm;
                w.focus(&self.focus, cx);
                self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            }
        }
        cx.notify();
    }

    pub(super) fn step_directory(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.steps_mut() else { return };
        if s.phase != Phase::Confirm || s.discard || s.specs().is_none() {
            return;
        }
        s.phase = Phase::Picking;
        let visit = s.visit.clone();
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("选择图文步骤保存目录").into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let choice = prompt.await;
            let _ = this.update_in(cx, |this, _, cx| {
                let Some(s) = this.steps_mut() else { return };
                if !Arc::ptr_eq(&visit, &s.visit) || s.phase != Phase::Picking {
                    return;
                }
                s.phase = Phase::Confirm;
                match choice {
                    Ok(Ok(Some(paths))) if paths.len() == 1 => {
                        this.export_steps(paths.into_iter().next(), cx)
                    }
                    Ok(Ok(None)) => {}
                    _ => s.error = Some("无法打开目录选择窗口"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn export_steps(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(p) = &self.player else { return };
        let path = p.target.path.clone();
        let Some(s) = self.steps_mut() else { return };
        if s.discard
            || !matches!(
                (&s.phase, &folder),
                (Phase::Confirm, Some(_)) | (Phase::Failed, None)
            )
        {
            return;
        }
        let Some(specs) = s.specs() else {
            return;
        };
        let previous = s.resume.take();
        let visit = s.visit.clone();
        let done = Arc::new(AtomicU32::new(
            previous.as_ref().map_or(0, |job| job.completed()) as u32,
        ));
        let cancel = Arc::new(AtomicBool::new(false));
        s.progress = done.clone();
        s.cancel = cancel.clone();
        s.phase = Phase::Writing;
        s.error = None;
        self.message = None;
        cx.spawn(async move |this, cx| {
            let (result, retry) = cx
                .background_spawn(async move {
                    let guard = match highlighter_host::settings::data::try_operation() {
                        Ok(guard) => guard,
                        Err(message) => return (Err(message), previous),
                    };
                    let mut job = match (previous, folder) {
                        (Some(previous), None) => previous,
                        (None, Some(folder)) => match StepExport::new(&folder, path, specs) {
                            Ok(job) => job,
                            Err(reason) => return (Err(reason), None),
                        },
                        _ => return (Err("无法读取所选目录路径"), None),
                    };
                    let result = job.run(&cancel, &done);
                    let retry = if result.is_err() && !cancel.load(Ordering::Acquire) {
                        Some(job)
                    } else {
                        drop(job);
                        None
                    };
                    drop(guard);
                    (result, retry)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(s) = this.steps_mut() else { return };
                if !Arc::ptr_eq(&visit, &s.visit) || s.phase != Phase::Writing {
                    return;
                }
                match result {
                    Ok(output) => {
                        s.clear(cx);
                        s.phase = Phase::Saved(output);
                    }
                    Err(reason) => {
                        s.phase = if retry.is_some() {
                            Phase::Failed
                        } else {
                            Phase::Confirm
                        };
                        s.resume = retry;
                        s.error = Some(reason);
                    }
                }
                if this.message.as_deref() == Some("请等待导出完成或先取消导出") {
                    this.message = None;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
