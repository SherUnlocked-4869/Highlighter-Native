//! Choose the actual pin under the pointer rather than guessing from a list
//! of similarly sized windows. Revalidate both identities after the menu.
use super::*;

const SELECT: i32 = 501;
const JOIN: i32 = 502;
const CLEAR: i32 = 503;
const LEAVE: i32 = 504;
const DISSOLVE: i32 = 505;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Identity {
    id: u64,
    group: Option<u64>,
}

impl Identity {
    fn of(c: &Canvas) -> Self {
        let pin = &c.editor.pin;
        Self {
            id: pin.id,
            group: pin.group,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::surface::pin) struct Offer {
    here: Identity,
    selected: Option<Identity>,
    count: usize,
}

impl Offer {
    fn read(pins: &Pins, hwnd: HWND, eligible: impl Fn(HWND, &Canvas) -> bool) -> Option<Self> {
        let c = pins.get(&hwnd).filter(|c| eligible(hwnd, c))?;
        let here = Identity::of(c);
        let selected = SELECTED.get().and_then(|id| {
            pins.iter().find_map(|(&h, p)| {
                (p.editor.pin.id == id && eligible(h, p)).then(|| Identity::of(p))
            })
        });
        Some(Self {
            here,
            selected,
            count: here.group.map_or(0, |group| count(pins, group)),
        })
    }

    fn can_join(self) -> bool {
        self.here.group.is_none() && self.selected.is_some_and(|s| s.id != self.here.id)
    }

    fn apply(
        self,
        pins: &mut Pins,
        hwnd: HWND,
        command: i32,
        eligible: impl Fn(HWND, &Canvas) -> bool,
    ) -> Option<&'static str> {
        if Self::read(pins, hwnd, eligible) != Some(self) {
            return None;
        }
        Some(match command {
            SELECT => {
                SELECTED.set(Some(self.here.id));
                pick(
                    "已选中，右击另一张贴图加入编组",
                    "Selected. Right-click another pin to join.",
                    "已選取，右鍵按另一張貼圖加入群組",
                )
            }
            CLEAR if self.selected == Some(self.here) => {
                SELECTED.set(None);
                pick("已取消编组选择", "Selection cleared", "已取消群組選取")
            }
            JOIN if self.can_join() => {
                let selected = self.selected?;
                let group = selected.group.unwrap_or_else(new_id);
                for c in pins
                    .values_mut()
                    .filter(|c| [selected.id, self.here.id].contains(&c.editor.pin.id))
                {
                    c.editor.pin.group = Some(group);
                }
                pick(
                    "已编组，拖动或按方向键一起移动",
                    "Grouped. Drag or use arrow keys to move together.",
                    "已加入群組，拖曳或按方向鍵一起移動",
                )
            }
            LEAVE => {
                let group = self.here.group?;
                pins.get_mut(&hwnd)?.editor.pin.group = None;
                remove(pins, self.here.id, Some(group));
                pick("已退出编组", "Left group", "已退出群組")
            }
            DISSOLVE => {
                ungroup(pins, self.here.group?);
                pick("已解散编组", "Group dissolved", "已解散群組")
            }
            _ => return None,
        })
    }

    pub(in crate::surface::pin) fn accept(self, hwnd: HWND, command: i32) -> bool {
        if !matches!(command, SELECT | JOIN | CLEAR | LEAVE | DISSOLVE) {
            return false;
        }
        let message = CANVASES
            .with_borrow_mut(|pins| self.apply(pins, hwnd, command, available))
            .unwrap_or_else(|| {
                pick(
                    "贴图状态已变化，请重新选择",
                    "Pins changed. Select again.",
                    "貼圖狀態已變更，請重新選取",
                )
            });
        update(hwnd, |c| c.editor.status = Some(message));
        unsafe {
            SetTimer(hwnd, FEEDBACK, 3200, None);
            InvalidateRect(hwnd, null_mut(), 0);
        }
        true
    }
}

pub(in crate::surface::pin) fn append(hwnd: HWND, parent: HMENU) -> Option<Offer> {
    let offer = CANVASES.with_borrow(|pins| Offer::read(pins, hwnd, available))?;
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let item = |id: i32, text: &str| {
            AppendMenuW(menu, MF_STRING, id as usize, wide(text).as_ptr());
        };
        if offer.can_join() {
            item(
                JOIN,
                pick(
                    "加入选中贴图的编组",
                    "Group with selected pin",
                    "加入所選貼圖的群組",
                ),
            );
        }
        if offer.selected == Some(offer.here) {
            item(CLEAR, pick("取消选中", "Clear selection", "取消選取"));
        } else {
            item(
                SELECT,
                pick(
                    "选中此贴图用于编组",
                    "Select this pin for grouping",
                    "選取此貼圖以建立群組",
                ),
            );
        }
        if offer.here.group.is_some() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
            item(LEAVE, pick("退出编组", "Leave group", "退出群組"));
            item(DISSOLVE, pick("解散编组", "Dissolve group", "解散群組"));
        }
        let title = pick("贴图编组", "Group pins", "貼圖群組");
        let text = if offer.count > 1 {
            format!("{title} ({})", offer.count)
        } else {
            title.to_owned()
        };
        if AppendMenuW(parent, MF_POPUP, menu as usize, wide(&text).as_ptr()) == 0 {
            DestroyMenu(menu);
            return None;
        }
    }
    Some(offer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eligible(_: HWND, c: &Canvas) -> bool {
        motion::ordinary(c)
    }
    fn command(pins: &mut Pins, hwnd: HWND, command: i32) -> bool {
        let Some(offer) = Offer::read(pins, hwnd, eligible) else {
            return false;
        };
        offer.apply(pins, hwnd, command, eligible).is_some()
    }
    fn group(pins: &Pins, hwnd: HWND) -> Option<u64> {
        pins[&hwnd].editor.pin.group
    }

    #[test]
    fn explicit_membership_preserves_pixels_opacity_and_unrelated_pins() {
        SELECTED.set(None);
        let [a, b, c, d] = [31, 32, 33, 34].map(|i| i as HWND);
        let mut pins = Pins::from([
            (a, sample(-120)),
            (b, sample(0)),
            (c, sample(240)),
            (d, sample(320)),
        ]);
        let before = pins[&b].bmp;
        assert!(!command(&mut pins, b, JOIN));
        assert!(command(&mut pins, a, SELECT));
        assert!(command(&mut pins, a, CLEAR));
        assert!(!command(&mut pins, b, JOIN));
        assert!(command(&mut pins, a, SELECT));
        assert!(command(&mut pins, b, JOIN));
        assert!(command(&mut pins, c, JOIN));
        let id = group(&pins, a).unwrap();
        assert_eq!(count(&pins, id), 3);
        assert_eq!(group(&pins, d), None);
        let dropped = pins.remove(&a).unwrap();
        remove(&mut pins, dropped.editor.pin.id, dropped.editor.pin.group);
        assert_eq!(SELECTED.get(), None);
        assert_eq!(count(&pins, id), 2);
        assert!(command(&mut pins, b, LEAVE));
        assert_eq!(count(&pins, id), 0);
        assert!(command(&mut pins, d, SELECT));
        assert!(command(&mut pins, b, JOIN));
        assert!(command(&mut pins, d, DISSOLVE));
        assert!(pins.values().all(|c| c.editor.pin.group.is_none()));
        assert_eq!(pins[&b].bmp, before);
        assert_eq!(pins[&b].editor.pin.opacity, 75);
    }

    #[test]
    fn a_menu_cannot_add_an_identity_that_changed_while_open() {
        SELECTED.set(None);
        let [a, b] = [41, 42].map(|i| i as HWND);
        let mut pins = Pins::from([(a, sample(-120)), (b, sample(0))]);
        assert!(command(&mut pins, a, SELECT));
        let offer = Offer::read(&pins, b, eligible).unwrap();
        pins.get_mut(&a).unwrap().pass = Mode::Through;
        assert!(offer.apply(&mut pins, b, JOIN, eligible).is_none());
        pins.insert(a, sample(100));
        assert!(offer.apply(&mut pins, b, JOIN, eligible).is_none());
        assert_eq!(group(&pins, b), None);
        assert!(command(&mut pins, a, SELECT));
        let offer = Offer::read(&pins, b, eligible).unwrap();
        pins.insert(b, sample(10));
        assert!(offer.apply(&mut pins, b, JOIN, eligible).is_none());
        assert!(command(&mut pins, a, CLEAR));
    }
}
