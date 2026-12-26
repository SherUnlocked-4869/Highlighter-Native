//! The existing compact layout contains eight fixed IDs. Keep custom positions
//! relative to those eight. Image translation is positioned against that
//! order and To-do is inserted last, without renumbering any existing tool.
use super::{Tool, Toolbar};
use platform_win::selection::ToolbarSettings;

impl Toolbar {
    pub fn image_enabled(&self, layout: ToolbarSettings) -> bool {
        // Respect an explicitly empty toolbar on upgrade.
        self.image_button.unwrap_or_else(|| !layout.empty())
    }

    pub fn todo_enabled(&self, layout: ToolbarSettings) -> bool {
        self.todo_button.unwrap_or_else(|| !layout.empty())
    }

    pub fn any_extra(&self, layout: ToolbarSettings) -> bool {
        self.image_enabled(layout) || self.todo_enabled(layout) || self.custom.iter().any(|a| a.enabled)
    }

    pub fn ordered_tools(&self, layout: ToolbarSettings) -> Vec<Tool> {
        let mut order = layout.order.to_vec();
        let mut custom: Vec<_> = self.custom.iter().collect();
        custom.sort_by_key(|v| v.position);
        for item in custom {
            if let Some(tool) = Tool::custom(item.slot) {
                order.insert(item.position.min(order.len()), tool);
            }
        }
        if !layout.enabled(Tool::Open) {
            order.retain(|tool| *tool != Tool::Open);
            order.push(Tool::Open);
        }
        let last = order.len() - usize::from(!layout.enabled(Tool::Open));
        let index = self.image_position.unwrap_or_else(|| {
            order
                .iter()
                .position(|tool| *tool == Tool::Translate)
                .map_or(last, |i| i + 1)
        });
        order.insert(index.min(last), Tool::ImageTranslate);
        let at = self.todo_position.unwrap_or_else(|| {
            order.iter().position(|t| *t == Tool::Collect).map_or(last + 1, |i| i + 1)
        });
        order.insert(at.min(last + 1), Tool::Todo);
        order
    }

    pub fn set_extra_order(&mut self, order: &[Tool]) {
        let mut legacy = 0;
        for (index, &tool) in order.iter().enumerate() {
            if tool == Tool::Todo {
                self.todo_position = Some(index);
                continue;
            }
            if tool == Tool::ImageTranslate {
                self.image_position = Some(legacy);
                continue;
            }
            if let Some(slot) = tool.slot()
                && let Some(a) = self.custom.iter_mut().find(|a| a.slot == slot)
            {
                a.position = legacy;
            }
            legacy += 1;
        }
    }

    pub fn remove_custom(&mut self, index: usize, layout: ToolbarSettings) {
        let mut order = self.ordered_tools(layout);
        let removed = self.custom.remove(index);
        order.retain(|tool| tool.slot() != Some(removed.slot));
        self.set_extra_order(&order);
    }

    pub(super) fn extra_buttons(&self, layout: ToolbarSettings) -> Vec<(Tool, String, usize)> {
        let mut gap = 0;
        let mut output = Vec::new();
        for tool in self.ordered_tools(layout) {
            if tool == Tool::ImageTranslate {
                if self.image_enabled(layout) {
                    output.push((tool, tool.label().to_owned(), gap));
                }
            } else if tool == Tool::Todo {
                if self.todo_enabled(layout) {
                    output.push((tool, tool.label().to_owned(), gap));
                }
            } else if let Some(action) = self.action(tool) {
                if action.enabled {
                    output.push((tool, action.name.clone(), gap));
                }
            } else {
                gap += 1;
            }
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{CUSTOM_LIMIT, CustomAction};

    #[test]
    fn legacy_toolbar_keeps_disabled_state_and_image_is_not_a_custom_action() {
        let mut layout = ToolbarSettings::default();
        let mut s: Toolbar = serde_json::from_str("{}").unwrap();
        assert_eq!(Tool::ImageTranslate.slot(), None);
        assert!(!layout.enabled(Tool::ImageTranslate));
        let before = layout.encode();
        layout.toggle(Tool::ImageTranslate);
        assert_eq!(layout.encode(), before);
        let order = s.ordered_tools(layout);
        assert!(
            order
                .windows(2)
                .any(|pair| pair == [Tool::Translate, Tool::ImageTranslate])
        );
        for action in layout.order {
            if layout.enabled(action) {
                layout.toggle(action);
            }
        }
        assert!(layout.empty());
        assert!(s.extra_buttons(layout).is_empty());
        s.image_button = Some(true);
        assert_eq!(s.extra_buttons(layout).len(), 1);
        s.image_button = Some(false);
        assert!(s.extra_buttons(layout).is_empty());
        assert_eq!(s.extra_buttons(ToolbarSettings::default())[0].0, Tool::Todo);
        s.todo_button = Some(false);
        assert!(s.extra_buttons(ToolbarSettings::default()).is_empty());
    }

    #[test]
    fn image_action_and_all_custom_slots_round_trip_in_any_position() {
        let layout = ToolbarSettings::default();
        let mut s = Toolbar::default();
        for slot in 0..CUSTOM_LIMIT {
            s.custom.push(CustomAction {
                name: format!("test{slot}"),
                prompt: "text".into(),
                slot: slot as u8,
                position: slot + 1,
                id: slot.to_string(),
                enabled: true,
                thinking: 0,
            });
        }
        let mut expected = s.ordered_tools(layout);
        assert_eq!(s.extra_buttons(layout).len(), CUSTOM_LIMIT + 2);
        for i in 0..expected.len() - 1 {
            expected.retain(|t| *t != Tool::ImageTranslate);
            expected.insert(i, Tool::ImageTranslate);
            s.set_extra_order(&expected);
            s.validate().unwrap();
            let decoded: Toolbar =
                serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
            assert_eq!(decoded.ordered_tools(layout), expected);
            let mut sent = layout.order.to_vec();
            for (rank, (tool, _, gap)) in decoded.extra_buttons(layout).into_iter().enumerate() {
                sent.insert(rank + gap, tool);
            }
            assert_eq!(sent, expected);
        }
        s.remove_custom(0, layout);
        s.validate().unwrap();
        expected.retain(|v| *v != Tool::Custom0);
        assert_eq!(s.ordered_tools(layout), expected);
    }

    #[test]
    fn todo_preserves_custom_and_image_positions_across_moves_and_disable() {
        let layout = ToolbarSettings::default();
        let mut s: Toolbar = serde_json::from_str(r#"{"image_position":1}"#).unwrap();
        assert_eq!(s.ordered_tools(layout)[1], Tool::ImageTranslate);
        let mut expected = s.ordered_tools(layout);
        assert_eq!(Tool::Todo.slot(), None);
        for index in 0..expected.len() - 1 {
            expected.retain(|t| *t != Tool::Todo);
            expected.insert(index, Tool::Todo);
            s.set_extra_order(&expected);
            assert_eq!(s.ordered_tools(layout), expected);
            assert_eq!(s.image_position, Some(1));
            assert_eq!(expected.last(), Some(&Tool::Open));
            s.todo_button = Some(false);
            assert!(s.extra_buttons(layout).iter().all(|(t, _, _)| *t != Tool::Todo));
            s.todo_button = Some(true);
        }
    }
}
