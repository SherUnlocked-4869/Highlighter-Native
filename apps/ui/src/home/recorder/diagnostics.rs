//! Read the already-published shortcut snapshot. Rendering or inspecting a
//! conflict must never probe a key by registering or releasing it.
use super::*;
use platform_win::locale::pick;

#[cfg(all(test, todo_view_tests))]
mod fixture;

type Keys = [usize; KEY_COMMANDS.len()];
const UNREGISTERED: usize = 1 << 32;
const ANSWERED: usize = 1 << 33;
const UNSAVED: usize = 1 << 34;

#[derive(Clone, Copy)]
struct Snapshot<'a> {
    keys: &'a Keys,
    paused: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Empty,
    Active,
    Paused,
    Invalid,
    Unregistered,
}

#[derive(Clone, Copy)]
pub(super) struct Diagnosis {
    state: State,
    unsaved: bool,
    group_size: usize,
}

impl Diagnosis {
    pub(super) fn warning(self) -> bool {
        self.unsaved
            || self.group_size > 1
            || matches!(self.state, State::Invalid | State::Unregistered)
    }

    fn summary(self) -> String {
        let count = self.group_size;
        if count > 1 {
            platform_win::tr_format!("同键 ×{count}", "Shared ×{count}", "同鍵 ×{count}")
        } else if self.state == State::Invalid {
            pick("格式无效", "Invalid", "格式無效").into()
        } else if self.state == State::Unregistered {
            pick("未注册", "Not active", "未註冊").into()
        } else {
            pick("未保存", "Unsaved", "未儲存").into()
        }
    }

    fn details(self) -> String {
        let status = match self.state {
            State::Empty if self.unsaved => tr("未设置"),
            State::Empty => tr("点击录入快捷键"),
            State::Active => tr("快捷键已启用"),
            State::Paused => tr("游戏模式已暂停此快捷键"),
            State::Invalid => tr("快捷键格式无效"),
            State::Unregistered => pick("系统未能注册", "Registration failed", "系統未能註冊"),
        };
        if self.unsaved {
            format!("{status} · {}", tr("无法保存，仅本次运行有效"))
        } else {
            status.into()
        }
    }

    pub(super) fn describe(self) -> String {
        if self.group_size > 1 {
            format!("{} · {}", self.summary(), self.details())
        } else {
            self.details()
        }
    }
}

fn index(command: usize) -> Option<usize> {
    KEY_COMMANDS.iter().position(|&cmd| cmd == command)
}

impl<'a> Snapshot<'a> {
    fn read(states: usize, disconnected: bool, keys: &'a Keys) -> Option<Self> {
        // A missing response is not one problem per command. Keep the last
        // good values in Home for the normal reconnect, but don't report them.
        if disconnected || states & 64 == 0 || keys.iter().any(|v| v & ANSWERED == 0) {
            return None;
        }
        Some(Self {
            keys,
            paused: states & 128 != 0,
        })
    }

    fn at(self, i: usize) -> Diagnosis {
        let raw = self.keys[i];
        let code = raw as u32;
        let state = if code == 0 {
            State::Empty
        } else if !valid_shortcut(KEY_COMMANDS[i], code) {
            State::Invalid
        } else if self.paused {
            State::Paused
        } else if raw & UNREGISTERED != 0 {
            State::Unregistered
        } else {
            State::Active
        };
        let group_size = if code == 0 {
            0
        } else {
            self.keys.iter().filter(|&&v| v as u32 == code).count()
        };
        Diagnosis {
            state,
            group_size,
            unsaved: raw & UNSAVED != 0,
        }
    }

    fn problems(self) -> Vec<QuickCommand> {
        quick_commands()
            .map(|(_, row)| row)
            .filter(|row| index(row.0).is_some_and(|i| self.at(i).warning()))
            .collect()
    }

    fn visible_problems(self, picker: &Picker) -> Vec<QuickCommand> {
        let rows = self.problems();
        picker.retain_trigger(|id| {
            id.strip_prefix("shortcut-issue-")
                .and_then(|cmd| cmd.parse::<usize>().ok())
                .is_some_and(|cmd| rows.iter().any(|row| row.0 == cmd))
        });
        rows
    }

    fn related(self, i: usize) -> impl Iterator<Item = (usize, QuickCommand)> + 'a {
        let code = self.keys[i] as u32;
        quick_commands().filter_map(move |(_, row)| {
            let other = index(row.0)?;
            // Clearing a key can also fail to save. Don't group all empty rows.
            (other == i || (code != 0 && self.keys[other] as u32 == code)).then_some((other, row))
        })
    }

    fn target(self, i: usize, clicked: usize) -> Option<&'static str> {
        if !self.at(i).warning() {
            return None;
        }
        self.related(i)
            .find(|(_, row)| row.0 == clicked)
            .map(|(_, row)| row.1)
    }
}

impl Home {
    fn key_snapshot(&self) -> Option<Snapshot<'_>> {
        Snapshot::read(self.states, self.settings_sync.disconnected(), &self.keys)
    }

    pub(in crate::home) fn shortcuts_readable(&self) -> bool {
        self.key_snapshot().is_some()
    }

    pub(super) fn shortcut_diagnosis(&self, i: usize) -> Option<Diagnosis> {
        self.key_snapshot().map(|s| s.at(i))
    }

    pub(in crate::home) fn shortcut_filters(
        &self,
        cx: &mut Context<Self>,
    ) -> (Div, Option<Vec<QuickCommand>>) {
        let bar = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .flex_wrap()
            .flex_none()
            .text_size(px(13.));
        let Some(snapshot) = self.key_snapshot() else {
            self.picker.close();
            let status = if self.settings_sync.reading() {
                tr("读取中…")
            } else {
                tr("无法读取快捷键")
            };
            // The unfiltered list is known before the host replies. Paint it
            // once with read-only keys, including the target of a search hit.
            // An issues-only list cannot be inferred from a missing snapshot.
            let bar = bar.child(action_button("shortcut-issues", status.into(), false, false));
            return (bar, self.shortcut_issues.then(Vec::new));
        };
        let rows = snapshot.visible_problems(&self.picker);
        let n = rows.len();
        let only = self.shortcut_issues;
        let count = platform_win::tr_format!("需处理 {n}", "{n} need attention", "需處理 {n}");
        let show_all = pick("显示全部", "Show all", "顯示全部");
        let clear = pick(
            "没有需要处理的快捷键",
            "No shortcut issues",
            "沒有需要處理的快速鍵",
        );
        let action = if only {
            show_all.into()
        } else {
            count.clone().into()
        };
        let bar = bar
            .child(
                action_button("shortcut-issues", action, only, self.recording.is_none())
                    .aria_selected(only)
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.recording.is_some() || !s.shortcuts_readable() {
                            return;
                        }
                        s.picker.close();
                        s.shortcut_issues = !s.shortcut_issues;
                        s.quick_scroll[SHORTCUTS_TAB].set_offset(gpui::point(px(0.), px(0.)));
                        s.highlight = None;
                        cx.notify();
                    })),
            )
            .when(only && n > 0, |bar| bar.child(count))
            .when(n == 0, |bar| bar.child(clear))
            .when(n > 0, |bar| {
                bar.child(pick(
                    "展开问题可查看状态或定位同键命令",
                    "Expand an issue to check status or locate a shared shortcut",
                    "展開問題可檢視狀態或定位同鍵命令",
                ))
            });
        (bar, only.then_some(rows))
    }

    pub(in crate::home) fn shortcut_problem(
        &self,
        cmd: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        self.key_snapshot()?.problem_button(
            cmd,
            &self.picker,
            self.recording.is_none(),
            cx,
            |s, choice, w, cx| {
                if s.recording.is_some() {
                    return;
                }
                if let Some(name) = s.key_snapshot().and_then(|keys| choice.resolve(keys)) {
                    // Locating a problem must not execute the command or
                    // begin recording a replacement shortcut.
                    s.shortcut_issues = false;
                    s.highlight_hit(0, SHORTCUTS_TAB, name, w, cx);
                }
            },
        )
    }
}

struct Choice {
    origin: usize,
    code: u32,
    clicked: usize,
}

impl Choice {
    fn resolve(&self, keys: Snapshot<'_>) -> Option<&'static str> {
        if keys.keys[self.origin] as u32 != self.code {
            return None;
        }
        keys.target(self.origin, self.clicked)
    }
}

impl Snapshot<'_> {
    fn problem_button<P: 'static>(
        self,
        cmd: usize,
        picker: &Picker,
        enabled: bool,
        cx: &mut Context<P>,
        locate: impl Fn(&mut P, Choice, &mut Window, &mut Context<P>) + 'static,
    ) -> Option<Stateful<Div>> {
        let origin = index(cmd)?;
        let problem = self.at(origin);
        if !problem.warning() {
            return None;
        }
        let code = self.keys[origin] as u32;
        Some(
            picker
                .button(
                    format!("shortcut-issue-{cmd}"),
                    problem.describe(),
                    problem.summary(),
                    pick(104., 124., 104.),
                    enabled,
                    None,
                    || {
                        self.related(origin)
                            .map(|(j, row)| {
                                let description =
                                    format!("{} · {}", tr(row.1), self.at(j).details());
                                (Some(row.0.to_string()), description)
                            })
                            .collect()
                    },
                    move |s, key, w, cx| {
                        if let Some(clicked) = key.and_then(|v| v.parse().ok()) {
                            locate(
                                s,
                                Choice {
                                    origin,
                                    code,
                                    clicked,
                                },
                                w,
                                cx,
                            );
                        }
                    },
                    cx,
                )
                .debug_selector(move || format!("shortcut-issue-{cmd}")),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F2: usize = 0x71 << 16;
    const F3: usize = 0x72 << 16;

    #[test]
    fn late_issue_selection_requires_the_same_group_and_originating_chord() {
        let mut keys = [ANSWERED; KEY_COMMANDS.len()];
        keys[0] |= F2;
        keys[1] |= F2 | UNREGISTERED;
        let choice = Choice {
            origin: 0,
            code: F2 as u32,
            clicked: KEY_COMMANDS[1],
        };
        assert!(
            choice
                .resolve(Snapshot::read(64, false, &keys).unwrap())
                .is_some()
        );
        keys[1] = ANSWERED | F3 | UNREGISTERED;
        assert_eq!(
            choice.resolve(Snapshot::read(64, false, &keys).unwrap()),
            None
        );
        keys[0] = ANSWERED | F3;
        assert_eq!(
            choice.resolve(Snapshot::read(64, false, &keys).unwrap()),
            None
        );
    }

    #[test]
    fn the_registered_member_counts_too_and_each_command_is_listed_once() {
        let mut keys = [ANSWERED; KEY_COMMANDS.len()];
        keys[0] |= F2;
        keys[1] |= F2 | UNREGISTERED | UNSAVED;
        keys[2] |= F2 | UNREGISTERED;
        keys[3] |= F3 | UNREGISTERED;
        keys[4] |= UNSAVED;
        let before = keys;
        let snapshot = Snapshot::read(64, false, &keys).unwrap();
        assert_eq!(snapshot.at(0).state, State::Active);
        assert_eq!(snapshot.at(1).state, State::Unregistered);
        assert!(snapshot.at(1).unsaved);
        assert_eq!(snapshot.at(0).group_size, 3);
        assert_eq!(snapshot.problems().len(), 5);
        for i in 0..3 {
            let group = snapshot.related(i).collect::<Vec<_>>();
            assert_eq!(group.len(), 3);
            for (_, row) in group {
                assert_eq!(snapshot.target(i, row.0), Some(row.1));
            }
            assert_eq!(snapshot.target(i, KEY_COMMANDS[3]), None);
        }
        assert_eq!(snapshot.at(4).state, State::Empty);
        assert_eq!(snapshot.related(4).count(), 1);
        assert_eq!(snapshot.target(5, KEY_COMMANDS[5]), None);
        assert_eq!(keys, before);
        keys[2] = ANSWERED;
        let refreshed = Snapshot::read(64, false, &keys).unwrap();
        assert_eq!(refreshed.target(0, KEY_COMMANDS[2]), None);
    }

    #[test]
    fn pause_masks_only_registration_and_an_absent_host_is_not_a_page_of_errors() {
        let mut keys = [ANSWERED; KEY_COMMANDS.len()];
        assert!(
            Snapshot::read(64, false, &keys)
                .unwrap()
                .problems()
                .is_empty()
        );
        keys[0] |= F2 | UNREGISTERED;
        keys[1] |= F3 | UNSAVED;
        let live = Snapshot::read(64, false, &keys).unwrap();
        assert_eq!(live.problems().len(), 2);
        let paused = Snapshot::read(64 | 128, false, &keys).unwrap();
        assert_eq!(paused.at(0).state, State::Paused);
        assert_eq!(paused.problems().len(), 1);
        keys[2] |= F2;
        assert_eq!(
            Snapshot::read(192, false, &keys).unwrap().problems().len(),
            3
        );
        assert!(Snapshot::read(64, true, &keys).is_none());
        assert!(Snapshot::read(0, false, &keys).is_none());
        keys[0] = F2;
        assert!(Snapshot::read(64, false, &keys).is_none());
    }

    #[test]
    fn invalid_chords_and_reserved_combinations_are_not_marked_enabled() {
        let mut keys = [ANSWERED; KEY_COMMANDS.len()];
        let quick = index(TODO_QUICK).unwrap();
        keys[quick] |= (0x4b << 16) | 2;
        let other = (quick + 1) % keys.len();
        keys[other] |= 0xffff;
        let live = Snapshot::read(64, false, &keys).unwrap();
        assert_eq!(live.at(quick).state, State::Invalid);
        assert_eq!(live.at(other).state, State::Invalid);
        assert_eq!(live.problems().len(), 2);
    }
}
