//! Position a search result before the scroll container registers any hitboxes.
//! Both bounds come from this layout pass, even on a page's first visit.
use super::*;
use gpui::{
    AnyElement, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    ScrollHandle,
};

impl Home {
    fn page_hit<'a>(&'a self, cx: &'a App) -> Option<&'a Highlight> {
        self.highlight.as_ref().or_else(|| match self.page {
            4 => self.models.as_ref()?.read(cx).hit.as_ref(),
            9 => self.usage.as_ref()?.read(cx).hit.as_ref(),
            10 => self.local_search.as_ref()?.read(cx).hit.as_ref(),
            11 => self.video_page.as_ref()?.read(cx).hit.as_ref(),
            _ => None,
        })
    }

    pub(in crate::home) fn position_hit(&self, page: impl IntoElement, cx: &App) -> AnyElement {
        let page = page.into_any_element();
        let Some(hit) = self.page_hit(cx).filter(|h| h.marker.start.get().is_none()) else {
            return page;
        };
        let Some(scroll) = hit.scroll.clone() else {
            return page;
        };
        Anchor {
            child: page,
            role: Role::Page(scroll),
            marker: hit.marker.clone(),
        }
        .into_any_element()
    }
}

pub(super) fn target(hit: &Highlight, canvas: impl IntoElement) -> AnyElement {
    let child = canvas.into_any_element();
    if hit.scroll.is_none() || hit.marker.start.get().is_some() {
        return child;
    }
    Anchor {
        child,
        role: Role::Target,
        marker: hit.marker.clone(),
    }
    .into_any_element()
}

enum Role {
    Page(ScrollHandle),
    Target,
}

struct Anchor {
    child: AnyElement,
    role: Role,
    marker: Rc<Marker>,
}

impl Element for Anchor {
    type RequestLayoutState = Option<LayoutId>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Option<LayoutId>) {
        // A target may not exist until an asynchronous section is ready.
        // Never carry a layout id into another tree or another frame.
        if let Role::Page(_) = self.role {
            self.marker.layout.set(None);
        }
        let id = self.child.request_layout(w, cx);
        match self.role {
            Role::Target => {
                if self.marker.layout.get().is_none() {
                    self.marker.layout.set(Some(id));
                }
                (id, None)
            }
            Role::Page(_) => (id, self.marker.layout.take()),
        }
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        area: Bounds<Pixels>,
        target: &mut Option<LayoutId>,
        w: &mut Window,
        cx: &mut App,
    ) {
        if let Role::Page(scroll) = &self.role
            && let Some(id) = target.take()
        {
            let row = w.layout_bounds(id);
            // GPUI applies and clamps this offset against the new page below.
            // Layout coordinates do not yet contain the previous scroll offset.
            let mut offset = scroll.offset();
            offset.y = if row.size.height + px(24.) >= area.size.height {
                area.top() + px(12.) - row.top()
            } else {
                area.center().y - row.center().y
            };
            scroll.set_offset(offset);
        }
        self.child.prepaint(w, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Option<LayoutId>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(w, cx);
    }
}
