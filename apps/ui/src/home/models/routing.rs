//! Summarize route changes before any credentials are put in a save request.
use super::*;

type Target = Option<(String, Option<usize>)>;

fn affected(before: &ModelSettings, after: &ModelSettings) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for old in &before.assignments {
        let Some(p) = before.providers.iter().find(|p| p.id == old.provider_id) else {
            continue;
        };
        let new = after.assignments.iter().find(|a| a.feature == old.feature);
        let destination = new
            .and_then(|n| {
                let q = after.providers.iter().find(|q| q.id == n.provider_id)?;
                let model = q.models.iter().find(|m| m.id == n.model)?;
                let lost_vision = old.feature == "chat"
                    && p.models
                        .iter()
                        .find(|m| m.id == old.model)
                        .is_some_and(|m| m.capabilities.vision == Some(true))
                    && model.capabilities.vision != Some(true);
                if lost_vision || (p.enabled && !q.enabled) {
                    return Some(tr("暂不可用").to_owned());
                }
                if old == n
                    && p.base_url == q.base_url
                    && p.protocol == q.protocol
                    && p.connection.request_path == q.connection.request_path
                {
                    return Some(String::new());
                }
                Some(format!("{} · {}  {}", q.name, n.model, q.base_url))
            })
            .unwrap_or_else(|| tr("未配置").to_owned());
        if !destination.is_empty() {
            rows.push((
                old.feature.clone(),
                format!("{} · {} → {}", p.name, old.model, destination),
            ));
        }
    }
    rows
}

fn summary(rows: Vec<(String, String)>) -> String {
    let labels = features::labels().unwrap_or_default();
    rows.into_iter()
        .map(|(id, change)| {
            let label = if id == ai::image_translate::FEATURE {
                tr("图片翻译").to_owned()
            } else {
                labels
                    .iter()
                    .find(|(key, _)| key == &id)
                    .map_or(id, |(_, label)| label.name().to_string())
            };
            format!("{label}    {change}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Models {
    pub(super) fn review_save(
        &mut self,
        switch: Option<Target>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = match self.provider_request(cx) {
            Ok(value) => value,
            Err(e) => return self.report_save(Err(e), "", cx),
        };
        let rows = affected(&self.saved, &request);
        if rows.is_empty() {
            self.finish_save(request, switch, w, cx);
            return;
        }
        let prompt = w.prompt(
            gpui::PromptLevel::Warning,
            tr("以下功能的模型将变更。未配置的功能需手动指定，仍要保存吗？"),
            Some(&summary(rows)),
            &[tr("取消"), tr("保存")],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(1) = prompt.await {
                let _ = this.update_in(cx, |this, w, cx| {
                    if this.provider_request(cx).as_ref().ok() != Some(&request) {
                        this.report_save(Err(tr("配置已变化，请重新核对后保存").into()), "", cx);
                        return;
                    }
                    this.finish_save(request, switch, w, cx);
                });
            }
        })
        .detach();
    }

    fn finish_save(
        &mut self,
        request: ModelSettings,
        switch: Option<Target>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let i = self.active();
        let new_plan = self.cards.get(i).is_some_and(|c| {
            plans::get(&c.base.preset_id).is_some()
                && !self.saved.providers.iter().any(|p| p.id == c.base.id)
        });
        if let Err(e) = self.save_providers(request, w, cx) {
            return self.report_save(Err(e), "", cx);
        }
        if let Some(target) = switch {
            self.go(target, w, cx);
        } else if new_plan && let Some(p) = self.saved.providers.get(i).cloned() {
            self.notice = tr("供应商配置已保存").to_owned();
            self.guide_plan(p, w, cx);
            cx.notify();
        } else {
            self.report_save(Ok(()), "供应商配置已保存", cx);
        }
    }
}

#[test]
fn changing_service_requires_review_but_display_renaming_does_not() {
    let a = ModelSettings::default();
    let mut b = a.clone();
    b.providers[0].name = "Renamed".into();
    assert!(affected(&a, &b).is_empty());
    b.providers[0].base_url = "https://new.invalid".into();
    assert_eq!(affected(&a, &b).len(), a.assignments.len());
    let mut compatible = b.providers.remove(0);
    compatible.id = "different".into();
    b.providers.push(compatible);
    features::repair(&b.providers, &mut b.assignments);
    assert!(
        b.assignments
            .iter()
            .all(|r| r.provider_id.is_empty() && r.model.is_empty())
    );
    assert_eq!(affected(&a, &b).len(), a.assignments.len());
}
