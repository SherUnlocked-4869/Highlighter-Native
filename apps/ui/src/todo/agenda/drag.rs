//! A drop changes a single field. A payload captured before another window's
//! edit or an axis change cannot silently overwrite the new value.
use super::*;

#[derive(Clone)]
pub(super) struct Move {
    id: u64,
    axis: Axis,
    revision: u64,
    title: String,
}

impl Render for Move {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        card()
            .shadow_md()
            .max_w(px(260.))
            .p(px(8.))
            .child(text(self.title.clone()))
    }
}

impl Axis {
    fn assign(self, t: &mut Task, target: Option<i64>) {
        match self {
            Self::Plan => t.plan = target,
            Self::Due => {
                let clock = t.due.map_or(1439, |d| d.rem_euclid(1440));
                t.due = target.map(|d| d * 1440 + clock);
            }
        }
    }
}

impl Page {
    pub(super) fn agenda_drag(&self, t: &Task) -> Move {
        Move {
            id: t.id,
            axis: self.agenda.axis,
            revision: self.board.revision,
            title: t.title.clone(),
        }
    }

    pub(super) fn agenda_target(
        &self,
        button: Button,
        target: Option<i64>,
        cx: &Context<Self>,
    ) -> Button {
        let c = colors();
        button
            .drag_over::<Move>(move |s, _, _, _| {
                s.bg(rgb(c.selected)).border_2().border_color(rgb(c.link))
            })
            .on_drop::<Move>(cx.listener(move |this, m: &Move, w, cx| {
                cx.stop_propagation();
                if !this.agenda.open || this.saving || this.modal() || this.selected.is_some() {
                    return;
                }
                if this.board.revision != m.revision
                    || this.agenda.axis != m.axis
                    || !this.rows.ids.contains(&m.id)
                {
                    this.fail("任务已更新，请重新拖动", cx);
                    return;
                }
                let Some(t) = this.rows.task(&this.board, m.id).filter(|t| t.active()) else {
                    return;
                };
                if m.axis.date(t) == target {
                    return;
                }
                let mut changed = t.clone();
                m.axis.assign(&mut changed, target);
                this.save(
                    Change::Edit(changed),
                    session::Then::Reschedule(m.id),
                    w,
                    cx,
                );
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_dates_keeps_the_other_axis_and_local_clock() {
        let mut t = Task {
            due: Some(-1_440 + 6 * 60 + 7),
            plan: Some(50),
            remind: Some(123),
            ..Task::default()
        };
        Axis::Due.assign(&mut t, Some(2));
        assert_eq!(t.due, Some(2 * 1440 + 367));
        assert_eq!(t.plan, Some(50));
        Axis::Plan.assign(&mut t, None);
        assert_eq!(t.plan, None);
        assert_eq!(t.due, Some(2 * 1440 + 367));
        Axis::Due.assign(&mut t, None);
        assert_eq!(t.due, None);
        Axis::Due.assign(&mut t, Some(-1));
        assert_eq!(t.due, Some(-1));
        assert_eq!(t.remind, Some(123));
    }
}
