//! Decoder startup may probe files and load FFmpeg. Keep one startup in
//! progress and coalesce scrubs to the last requested frame.
use super::*;
use host_recording::{Clip, ExportAudio, PlayerSession, Presentation, PreviewEffects, Zoom};

#[derive(Default)]
pub(super) struct Preview {
    starting: Option<Arc<AtomicBool>>,
    pending: Option<Request>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(cancel) = &self.starting {
            cancel.store(true, Ordering::Release);
        }
    }
}

struct Request {
    path: String,
    source: Option<host_recording::FrameSource>,
    seek: u64,
    end: u64,
    audio: Option<ExportAudio>,
    canvas: Presentation,
    zooms: Vec<Zoom>,
    clips: Vec<Clip>,
    dimensions: (u32, u32),
}

impl Request {
    fn start(self, cancelled: Arc<AtomicBool>) -> Result<PlayerSession, &'static str> {
        let _held = self.source.map(|s|s.hold_if_current(&self.path)).transpose()?;
        host_recording::start_player(
            &self.path,
            self.seek,
            12,
            960,
            self.audio.is_some(),
            self.end,
            self.audio.as_ref(),
            PreviewEffects {
                cancelled,
                canvas: self.canvas,
                zooms: &self.zooms,
                clips: &self.clips,
                dimensions: self.dimensions,
            },
        )
    }
}

impl PlayerState {
    pub(super) fn stop_preview(&mut self, cx: &mut Context<Page>) {
        self.audition = None;
        self.preview.pending = None;
        if let Some(cancel) = &self.preview.starting {
            cancel.store(true, Ordering::Release);
        }
        if let Some(session) = self.session.take() {
            session.silence();
            cx.background_spawn(async move { drop(session) }).detach();
        }
    }

    fn launch_preview(&mut self, cx: &mut Context<Page>) {
        if self.preview.starting.is_some() {
            return;
        }
        let Some(request) = self.preview.pending.take() else {
            return;
        };
        let token = Arc::new(AtomicBool::new(false));
        self.preview.starting = Some(token.clone());
        cx.spawn(async move |this, cx| {
            let cancel = token.clone();
            let mut result = Some(
                cx.background_spawn(async move { request.start(cancel) })
                    .await,
            );
            let _ = this.update(cx, |this, cx| {
                let Some(p) = &mut this.player else { return };
                if !p
                    .preview
                    .starting
                    .as_ref()
                    .is_some_and(|v| Arc::ptr_eq(v, &token))
                {
                    return;
                }
                p.preview.starting = None;
                if token.load(Ordering::Acquire) {
                    p.launch_preview(cx);
                    return;
                }
                match result.take().unwrap() {
                    Ok(session) => p.session = Some(session),
                    Err(message) => {
                        p.clear_image(cx);
                        p.loading = false;
                        p.playing = false;
                        p.error = Some(message.into());
                        if message == host_recording::MIX_CONFIRMATION {
                            p.audio.split = false;
                            p.audio.reset();
                            p.audio.prompt = Some(AudioAction::Preview);
                        }
                    }
                }
                cx.notify();
            });
            if let Some(Ok(stale)) = result {
                cx.background_spawn(async move { drop(stale) }).await;
            }
        })
        .detach();
    }
}

impl Page {
    pub(super) fn player_seek_to(&mut self, position_ms: u64, cx: &mut Context<Self>) {
        self.player_seek_part(position_ms, None, cx);
    }

    pub(super) fn player_seek_part(
        &mut self,
        position_ms: u64,
        part: Option<pauses::Audition>,
        cx: &mut Context<Self>,
    ) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        if player.steps.is_some() {
            return;
        }
        let audio = if player.playing {
            let audio = player.audio.preview();
            if audio.is_none() {
                player.playing = false;
                self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            }
            audio
        } else {
            None
        };
        let position = player
            .timeline
            .locate(position_ms.min(player.duration_ms), player.playing);
        player.stop_preview(cx);
        player.audition = part;
        player.presented = None;
        player.pin_task = None;
        player.position_ms = position;
        player.start_ms = position;
        player.play_started = None;
        player.loading = true;
        player.error = None;
        if part.is_some() && !player.playing {
            // Keep only the requested range until the existing audio consent
            // UI decides whether the original mix may be previewed.
            player.loading = false;
            cx.notify();
            return;
        }
        let picking = player.pick_zoom.is_some();
        player.preview.pending = Some(Request {
            path: player.target.path.clone(),
            source: part.map(|a|a.source),
            seek: if player.playing {
                position
            } else {
                position.min(player.duration_ms.saturating_sub(80))
            },
            end: part.map_or_else(
                || player.timeline.continuous_run().map_or(player.duration_ms, |(_, end)| end),
                |a| a.range.end,
            ),
            audio,
            canvas: if picking {
                Default::default()
            } else {
                player.options.canvas
            },
            zooms: if picking {
                Vec::new()
            } else {
                player.options.zooms.clone()
            },
            clips: player.timeline.clips.clone(),
            dimensions: player.dimensions,
        });
        player.launch_preview(cx);
        cx.notify();
    }
}
