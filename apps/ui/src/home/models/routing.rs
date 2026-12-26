//! Summarize route changes before any credentials are put in a save request.
use super::*;

type Target = Option<(String, Option<usize>)>;

type Labels = [(String, features::Caption)];

fn review_routes(
    before: &ModelSettings,
    after: &mut ModelSettings,
    labels: &Labels,
) -> Vec<(String, String)> {
    // Older configurations can inherit a route without an assignment row.
    // Include those users in the warning. Only persist a new row if their
    // old target was removed, so later reassignments cannot revive it.
    let mut prior = before.assignments.clone();
    let mut next = after.assignments.clone();
    for (id, _) in labels {
        if !(id == "chat" || id == ai::todo::FEATURE || id.starts_with("custom:"))
            || prior.iter().any(|a| a.feature == *id)
        {
            continue;
        }
        let old = features::display_row(&before.providers, &before.assignments, id);
        if old.provider_id.is_empty() {
            continue;
        }
        let new = features::display_row(&after.providers, &after.assignments, id);
        if new.provider_id.is_empty() && !next.iter().any(|a| a.feature == *id) {
            after.assignments.push(new.clone());
        }
        prior.push(old);
        next.push(new);
    }
    let mut rows = Vec::new();
    for old in &prior {
        let Some(p) = before.providers.iter().find(|p| p.id == old.provider_id) else {
            continue;
        };
        let new = next.iter().find(|a| a.feature == old.feature);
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

fn summary(rows: Vec<(String, String)>, labels: &Labels) -> String {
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
    fn reviewed_request(&self, cx: &App) -> Result<(ModelSettings, String), String> {
        let mut request = self.provider_request(cx)?;
        let labels = match features::labels() {
            Ok(labels) => labels,
            Err(reason) => {
                if review_routes(&self.saved, &mut request, &[])
                    .iter()
                    .any(|(id, _)| id == "toolbar:explain")
                {
                    return Err(reason);
                }
                features::builtins()
            }
        };
        let rows = review_routes(&self.saved, &mut request, &labels);
        Ok((request, summary(rows, &labels)))
    }

    pub(super) fn review_save(
        &mut self,
        switch: Option<Target>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reviewed = match self.reviewed_request(cx) {
            Ok(value) => value,
            Err(e) => return self.report_save(Err(e), "", cx),
        };
        if reviewed.1.is_empty() {
            self.finish_save(reviewed.0, switch, w, cx);
            return;
        }
        let prompt = w.prompt(
            gpui::PromptLevel::Warning,
            tr("以下功能的模型将变更。未配置的功能需手动指定，仍要保存吗？"),
            Some(&reviewed.1),
            &[tr("取消"), tr("保存")],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(1) = prompt.await {
                let _ = this.update_in(cx, |this, w, cx| {
                    if this.reviewed_request(cx).as_ref().ok() != Some(&reviewed) {
                        this.report_save(Err(tr("配置已变化，请重新核对后保存").into()), "", cx);
                        return;
                    }
                    this.finish_save(reviewed.0, switch, w, cx);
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
    assert!(review_routes(&a, &mut b, &[]).is_empty());
    b.providers[0].base_url = "https://new.invalid".into();
    assert_eq!(review_routes(&a, &mut b, &[]).len(), a.assignments.len());
    let mut compatible = b.providers.remove(0);
    compatible.id = "different".into();
    b.providers.push(compatible);
    features::repair(&b.providers, &mut b.assignments);
    assert!(
        b.assignments
            .iter()
            .all(|r| r.provider_id.is_empty() && r.model.is_empty())
    );
    assert_eq!(review_routes(&a, &mut b, &[]).len(), a.assignments.len());
}

#[test]
fn inherited_routes_are_reviewed_and_cannot_follow_a_later_reassignment() {
    let mut original = ModelSettings::default();
    original.providers[0].models[0].capabilities.vision = Some(true);
    original
        .assignments
        .retain(|a| a.feature != "chat" && a.feature != ai::todo::FEATURE);
    let mut labels = features::builtins();
    labels.push((
        "custom:abc".into(),
        features::Caption::Custom("摘要".into()),
    ));
    let mut same = original.clone();
    assert!(review_routes(&original, &mut same, &labels).is_empty());
    assert!(same == original);
    let mut changed = original.clone();
    changed.providers[0].models[0].capabilities.vision = Some(false);
    let changes = review_routes(&original, &mut changed, &labels);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].0, "chat");

    let mut deleted = original.clone();
    let mut other = deleted.providers.remove(0);
    other.id = "other".into();
    deleted.providers.push(other.clone());
    features::repair(&deleted.providers, &mut deleted.assignments);
    let changes = review_routes(&original, &mut deleted, &labels);
    assert_eq!(changes.len(), original.assignments.len() + 3);
    for id in ["translation", "toolbar:explain"] {
        let row = deleted
            .assignments
            .iter_mut()
            .find(|a| a.feature == id)
            .unwrap();
        row.provider_id.clone_from(&other.id);
        row.model.clone_from(&other.models[0].id);
    }
    for id in ["chat", "custom:abc", ai::todo::FEATURE] {
        assert!(changes.iter().any(|(key, _)| key == id));
        assert!(
            features::display_row(&deleted.providers, &deleted.assignments, id)
                .provider_id
                .is_empty()
        );
    }
    let mut off = original.clone();
    off.assignments.push(Assignment {
        feature: "custom:abc".into(),
        ..Default::default()
    });
    let mut moved = off.clone();
    moved.providers[0].base_url = "https://new.invalid".into();
    let changes = review_routes(&off, &mut moved, &labels);
    assert!(changes.iter().any(|(key, _)| key == "chat"));
    assert!(!changes.iter().any(|(key, _)| key == "custom:abc"));
}
