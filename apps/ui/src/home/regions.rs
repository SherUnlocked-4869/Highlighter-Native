//! Only the currently visible page is retained. The sidebar owns its
//! animation frames, so moving its selection does not rebuild the form.
use super::*;
use gpui::{StyleRefinement, WeakEntity};

pub(super) struct Regions {
    pub(super) sidebar: Entity<Sidebar>,
    page: Entity<Page>,
}

pub(super) struct Sidebar(WeakEntity<Home>);
struct Page(WeakEntity<Home>);

impl Regions {
    pub(super) fn new(cx: &mut Context<Home>) -> Self {
        let owner = cx.entity();
        Self {
            sidebar: cx.new(|_| Sidebar(owner.downgrade())),
            page: cx.new(|cx| {
                // Home owns the forms and navigation state. GPUI handles
                // invalidation from nested views, scrolling and size changes.
                cx.observe(&owner, |_, _, cx| cx.notify()).detach();
                Page(owner.downgrade())
            }),
        }
    }

    pub(super) fn page(&self) -> impl IntoElement + use<> {
        self.page
            .clone()
            .cached(StyleRefinement::default().flex_1().min_h_0().w_full())
    }
}

impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.0.update(cx, |home, cx| home.page_content(w, cx)).ok();
        div().size_full().flex().flex_col().children(content)
    }
}

impl Render for Sidebar {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0
            .update(cx, |home, cx| {
                let width = if home.drawer {
                    232.
                } else {
                    navigation::sidebar_width(window_frame::breakpoint_width(w).into())
                };
                home.sidebar(width, cx)
            })
            .unwrap_or_else(|_| div())
    }
}
