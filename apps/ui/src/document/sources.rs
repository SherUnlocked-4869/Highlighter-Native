//! A region always names its original. Reordering and removing review rows
//! cannot change the identity of a page, even for equal-sized screenshots.
use super::*;
use std::sync::mpsc;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

pub(super) struct Request {
    page: Option<transfer::Page>,
    deadline: u64,
    result: mpsc::SyncSender<u8>,
}

// One blocking pipe read while the document window is alive, no polling
// and no pixel buffers waiting behind a second transfer.
pub(super) fn receive(
    inbox: transfer::Inbox,
    send: async_channel::Sender<Request>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("document-source".into())
        .spawn(move || {
            let _ = inbox.serve(|deadline, page| {
                let (result, recv) = mpsc::sync_channel(1);
                if send
                    .send_blocking(Request {
                        page,
                        deadline,
                        result,
                    })
                    .is_err()
                {
                    return transfer::FINISHED;
                }
                recv.recv().unwrap_or(transfer::FINISHED)
            });
        })?;
    Ok(())
}

pub(super) fn listen(
    requests: async_channel::Receiver<Request>,
    w: &mut Window,
    cx: &mut Context<Document>,
) {
    cx.spawn_in(w, async move |this, cx| {
        while let Ok(request) = requests.recv().await {
            if this
                .update_in(cx, |this, w, cx| {
                    let status = if unsafe { GetTickCount64() } >= request.deadline {
                        transfer::EXPIRED
                    } else {
                        this.accept(request.page, w, cx)
                    };
                    let _ = request.result.send(status);
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

#[derive(Clone)]
pub(super) struct Source {
    pub(super) number: usize,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: Arc<Vec<u8>>,
}

impl Source {
    pub(super) fn full(&self) -> Rect {
        [0, 0, self.width, self.height]
    }

    pub(super) fn thumbnail(&self, rect: Rect, edge: u32) -> Arc<RenderImage> {
        stage::thumbnail(self.width, self.height, &self.pixels, rect, edge)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Region {
    pub(super) source: usize,
    pub(super) rect: Rect,
}

impl Document {
    fn accept(
        &mut self,
        page: Option<transfer::Page>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> u8 {
        if !self.review {
            return transfer::FINISHED;
        }
        if self.draw.is_some() || self.drag.is_some() || self.adjusting.is_some() {
            return transfer::BUSY;
        }
        if self.regions.len() >= MAX_REGIONS || self.sources.len() >= transfer::MAX_SOURCES {
            return transfer::LIMIT;
        }
        if let Some(transfer::Page {
            width,
            height,
            pixels,
        }) = page
        {
            let source = self.sources.len();
            self.sources.push(Source {
                number: source + 1,
                width,
                height,
                pixels: Arc::new(pixels),
            });
            self.regions.push(Region {
                source,
                rect: [0, 0, width, height],
            });
            self.set_region(self.regions.len() - 1, cx);
            self.scroll.scroll_to_bottom();
            self.show_result = false;
            self.status.clear();
            home::restore(w, cx);
            w.focus(&self.focus, cx);
        }
        transfer::ACCEPTED
    }

    // Restore-preview needs every original until confirmation. Thereafter
    // even a retry or export may only reference an explicitly retained page.
    pub(super) fn keep_confirmed_sources(&mut self) {
        let regions = &self.regions;
        let mut remap = [0usize; transfer::MAX_SOURCES];
        let mut kept = 0;
        let mut old = 0;
        self.sources.retain(|_| {
            let index = old;
            old += 1;
            if !regions.iter().any(|region| region.source == index) {
                return false;
            }
            remap[index] = kept;
            kept += 1;
            true
        });
        for region in &mut self.regions {
            region.source = remap[region.source];
        }
        // The selected preview was switched to the first confirmed region
        // before releasing unused images. It can keep its existing texture.
        self.source = self.regions[0].source;
    }

    pub(super) fn region_label(&self, index: usize) -> String {
        let mut name = format!("{} {}", tr("选区"), index + 1);
        let number = self.sources[self.regions[index].source].number;
        if self.sources.len() > 1 || number > 1 {
            name.push_str(&format!(" · {} {}", tr("源图"), number));
        }
        name
    }

    fn display_source(&mut self, source: usize, rect: Rect, cx: &mut Context<Self>) {
        self.stop_draw();
        if self.review {
            self.status.clear();
        }
        if self.source != source || self.displayed != rect {
            let next = self.sources[source].thumbnail(rect, 1600);
            cx.drop_image(std::mem::replace(&mut self.display, next), None);
            self.source = source;
            self.displayed = rect;
        }
        cx.notify();
    }

    pub(super) fn set_region(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(&Region { source, rect }) = self.regions.get(index) else {
            return;
        };
        self.region = index;
        if self.selected.is_some_and(|id| {
            !self
                .rows
                .iter()
                .any(|row| row.id == id && row.region == index)
        }) {
            self.selected = None;
        }
        let view = if self.review {
            self.sources[source].full()
        } else {
            rect
        };
        self.display_source(source, view, cx);
    }

    fn review_source(&mut self, source: usize, cx: &mut Context<Self>) {
        // The original stays available after its last review row is removed.
        // In that case no row is highlighted until the user draws another.
        self.region = self
            .regions
            .iter()
            .position(|r| r.source == source)
            .unwrap_or(self.regions.len());
        self.display_source(source, self.sources[source].full(), cx);
    }

    pub(super) fn remove_region(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.review || index >= self.regions.len() {
            return;
        }
        self.regions.remove(index);
        if index == self.region {
            self.review_source(self.source, cx);
        } else {
            if index < self.region {
                self.region -= 1;
            }
            self.stop_draw();
            cx.notify();
        }
    }

    pub(super) fn source_picker(&self, cx: &Context<Self>) -> Stateful<Div> {
        let (title, n) = if self.review {
            (tr("源图"), self.source)
        } else {
            (tr("选区"), self.region)
        };
        div()
            .id("pick-source")
            .cursor_pointer()
            .flex_none()
            .px_2()
            .py_1()
            .bg(rgb(PAPER))
            .rounded_sm()
            .child(format!("{title} {} ▾", n + 1))
            .on_click(cx.listener(|this, _, w, cx| {
                let names = if this.review {
                    this.sources
                        .iter()
                        .enumerate()
                        .map(|(index, image)| {
                            format!(
                                "{} {} · {} × {} px",
                                tr("源图"),
                                index + 1,
                                image.width,
                                image.height
                            )
                        })
                        .collect::<Vec<_>>()
                } else {
                    (0..this.regions.len())
                        .map(|index| this.region_label(index))
                        .collect()
                };
                let active = if this.review {
                    this.source
                } else {
                    this.region
                };
                if let Some(i) = home::toolbar::choose(
                    &names.iter().map(String::as_str).collect::<Vec<_>>(),
                    active,
                    w,
                )
                .filter(|&i| i != active && i < names.len())
                {
                    if this.review {
                        this.review_source(i, cx);
                    } else {
                        this.set_region(i, cx);
                        if let Some(index) = this.rows.iter().position(|row| row.region == i) {
                            this.list.scroll_to_reveal_item(index);
                        }
                    }
                }
            }))
    }
}
