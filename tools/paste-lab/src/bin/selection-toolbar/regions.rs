//! Geometry-only UI Automation worker. Start at the window captured before
//! the overlay opened: ElementFromPoint would now hit the overlay itself.
use platform_win::session::regions::{self, Bounds, Query};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::HWND,
    UI::Accessibility::{
        IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationTreeWalker,
        UIA_BoundingRectanglePropertyId, UIA_IsOffscreenPropertyId,
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

pub(super) fn run() -> Option<()> {
    let (_apartment, client) = super::automation()?;
    unsafe {
        client.SetConnectionTimeout(150).ok()?;
        client.SetTransactionTimeout(120).ok()?;
        let walker = client.ContentViewWalker().ok()?;
        let cache = client.CreateCacheRequest().ok()?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
        cache.AddProperty(UIA_IsOffscreenPropertyId).ok()?;
        regions::serve(|q| hit(&client, &walker, &cache, q)).ok()
    }
}

fn hit(
    client: &IUIAutomation2,
    walker: &IUIAutomationTreeWalker,
    cache: &IUIAutomationCacheRequest,
    query: Query,
) -> Vec<Bounds> {
    let mut path = Vec::new();
    let hwnd = HWND(query.window as _);
    let until = Instant::now() + Duration::from_millis(245);
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd.0, &mut pid) == 0
            || pid != query.pid
            || IsWindowVisible(hwnd.0) == 0
            || IsIconic(hwnd.0) != 0
        {
            return path;
        }
        let Ok(mut parent) = client.ElementFromHandle(hwnd) else {
            return path;
        };
        // Pick the smallest visible sibling containing the pointer, then
        // descend into it. Skip repeated bounds without losing their children.
        let mut remaining = 1024;
        for _ in 0..regions::DEPTH {
            if remaining == 0 || Instant::now() >= until {
                break;
            }
            let mut current = walker.GetFirstChildElementBuildCache(&parent, cache);
            let mut best = None;
            let mut smallest = u64::MAX;
            while let Ok(child) = current {
                if !child.CachedIsOffscreen().is_ok_and(|flag| flag.as_bool())
                    && let Ok(r) = child.CachedBoundingRectangle()
                    && (r.left..r.right).contains(&query.x)
                    && (r.top..r.bottom).contains(&query.y)
                {
                    let area =
                        u64::from(r.right.abs_diff(r.left)) * u64::from(r.bottom.abs_diff(r.top));
                    if area < smallest {
                        smallest = area;
                        best = Some((child.clone(), [r.left, r.top, r.right, r.bottom]));
                    }
                }
                remaining -= 1;
                if remaining == 0 || Instant::now() >= until {
                    break;
                }
                current = walker.GetNextSiblingElementBuildCache(&child, cache);
            }
            let Some((next, rect)) = best else { break };
            if !path.contains(&rect) {
                path.push(rect);
            }
            parent = next;
        }
    }
    path
}
