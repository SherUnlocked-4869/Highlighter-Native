#![windows_subsystem = "windows"]
use highlighter_host::ai;
mod answer;
mod clipboard;
#[cfg(feature = "demo-workspace")]
mod demo;
mod document;
mod file_drag;
mod file_pin;
mod home;
mod input;
mod local_search;
mod motion;
mod palette;
#[cfg(all(test, todo_view_tests))]
mod popup_fixture;
mod panel_chrome;
mod qr;
mod review;
mod selection;
mod split;
mod tones;
mod todo;
mod window_frame;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, ListAlignment, ListState,
    Role, TitlebarOptions, Toggled, Window, WindowBounds, WindowOptions, actions, div, list,
    prelude::*, px, rgb, size,
};
use std::rc::Rc;
const NAME: &str = "Highlighter";
const VERSION: &str = env!("CARGO_PKG_VERSION");

// The Windows GPUI platform owns a shared D3D session and vsync thread even
// after the last window has been destroyed. Keep them through rapid reopens
// only in this opt-in experiment. The host still owns process expiry.
fn release_idle_graphics(cx: &mut App) -> gpui::Task<()> {
    let timer = cx
        .background_executor()
        .timer(std::time::Duration::from_secs(2));
    cx.spawn(async move |cx| {
        timer.await;
        let detach = cx.update(|cx| {
            cx.windows()
                .is_empty()
                .then(|| cx.request_windowing(gpui::WindowingRequest::Headless))
        });
        if let Some(detach) = detach {
            if let Err(error) = detach.await {
                eprintln!("Could not release idle graphics: {error:#}");
            } else if std::env::args_os().any(|arg| arg == "--verify-release") {
                eprintln!("warm-graphics detached");
            }
        }
    })
}

fn main() {
    if std::env::args_os().any(|arg| arg == "--clipboard-isolated-edit")
        && (!cfg!(feature = "input-probe")
            || !std::env::args_os().skip(1).eq([
                "--secondary",
                "--clipboard",
                "--clipboard-isolated-edit",
            ]))
    {
        eprintln!("isolated EDIT requires the input-probe build and exact secondary panel flags");
        std::process::exit(2);
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("{NAME} Native {VERSION}");
        return;
    }

    if let Err(e) = platform_win::initialize() {
        eprintln!("{e}");
        std::process::exit(1)
    };
    #[cfg(feature = "input-probe")]
    if std::env::args_os()
        .skip(1)
        .eq(["--secondary", "--tools-overlap-probe"])
    {
        if let Err(e) = highlighter_host::overlap_probe() {
            eprintln!("tools overlap failed: {e}");
            std::process::exit(3);
        }
        return;
    }
    #[cfg(feature = "input-probe")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--session-link-probe")
    {
        if let Err(e) = highlighter_host::session_probe() {
            eprintln!("session probe: {e}");
            std::process::exit(2);
        }
        return;
    }
    if let Some(arg) = std::env::args_os().nth(1)
        && (arg == "--selection-answer" || arg == "--restore-answer")
    {
        answer::launch(arg == "--restore-answer");
        return;
    }
    if std::env::args_os().skip(1).eq(["--pin-file"]) {
        file_pin::open();
        return;
    }
    if std::env::args_os().skip(1).eq(["--image-translation"]) {
        review::image_translation::launch();
        return;
    }
    if std::env::args_os()
        .skip(1)
        .eq(["--paragraph-review", "--proofread"])
    {
        review::proofread::launch();
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--paragraph-review")
    {
        review::launch();
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--document-ui")
    {
        document::launch();
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--qr-ui")
    {
        qr::launch();
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--split-ui")
    {
        split::launch();
        return;
    }
    if std::env::args_os().skip(1).eq(["--todo-ui"]) {
        todo::launch();
        return;
    }
    if std::env::args_os().skip(1).eq(["--local-search-ui"]) {
        local_search::launch();
        return;
    }
    if std::env::args_os().any(|arg| arg == "--clipboard") {
        clipboard::launch();
        return;
    }
    let inline = std::env::args_os().any(|arg| arg == "--embedded");
    let home = std::env::args_os().any(|arg| arg == "--home-ui");
    let warm = !inline && std::env::args_os().any(|arg| arg == "--warm-ui");
    let secondary = inline
        || warm
        || std::env::args_os().any(|arg| {
            arg == "--secondary"
                || arg == "--frame-probe"
                || arg == "--input-probe"
                || arg == "--ime-probe"
                || arg == "--selection-probe"
        });
    // Running the UI executable by hand must enter the same single-instance
    // route as the installed shortcut. Only the host creates a home child.
    if !secondary && !home {
        highlighter_host::run(None);
        return;
    }
    #[cfg(not(feature = "demo-workspace"))]
    if !home {
        eprintln!("Secondary workspace probes require the demo-workspace feature");
        std::process::exit(2);
    }
    let warm = warm || home;
    let commands = if inline {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || highlighter_host::run(Some(tx)));
        if rx.recv_blocking().is_err() {
            return;
        }
        Some(rx)
    } else if warm {
        let (tx, rx) = async_channel::bounded(1);
        if home {
            // Authenticate before the wake thread starts its blocking read.
            // A failed check leaves privileged requests disabled.
            drop(platform_win::session::host_channel());
        }
        std::thread::spawn(move || {
            use std::io::Read;
            let mut pipe = std::io::stdin().lock();
            let mut signal = [0; 2];
            while pipe.read_exact(&mut signal).is_ok() {
                if signal[0] == b'P' && home {
                    let mut rest = [0; 6];
                    if pipe.read_exact(&mut rest).is_err() {
                        break;
                    }
                    highlighter_host::proxy::reply(signal[1], rest);
                } else if signal != *b"A1" || tx.send_blocking(()).is_err() {
                    break;
                }
            }
        });
        Some(rx)
    } else {
        None
    };
    window_frame::run(move |cx: &mut App| {
        input::bind(cx);
        #[cfg(feature = "demo-workspace")]
        let open: fn(&mut App) -> gpui::Task<()> = if home {
            home::open
        } else {
            demo::bind(cx);
            demo::open
        };
        #[cfg(not(feature = "demo-workspace"))]
        let open = home::open;
        if let Some(commands) = commands {
            cx.set_quit_mode(gpui::QuitMode::Explicit);
            let generation = Rc::new(std::cell::Cell::new(1_u64));
            let trim_gpu = warm && std::env::args_os().any(|arg| arg == "--trim-gpu");
            let idle_graphics = Rc::new(std::cell::Cell::new(None));
            if warm {
                let generation = generation.clone();
                let idle_graphics = idle_graphics.clone();
                cx.on_window_closed(move |cx, _| {
                    if cx.windows().is_empty() {
                        // The private parent pipe carries no text or window contents.
                        // Only the host can decide whether a later wake is in flight.
                        use std::io::Write;
                        let mut out = std::io::stdout().lock();
                        if out
                            .write_all(&generation.get().to_le_bytes())
                            .and_then(|_| out.flush())
                            .is_err()
                        {
                            cx.quit();
                        } else if trim_gpu {
                            idle_graphics.set(Some(release_idle_graphics(cx)));
                        }
                    }
                })
                .detach();
            }
            let initial = open(cx);
            cx.spawn(async move |cx| {
                // GPUI registers windows only when the returned Task runs. Await
                // each request before checking windows() for another wake.
                initial.await;
                while commands.recv().await.is_ok() {
                    generation.set(generation.get().wrapping_add(1));
                    // Dropping a GPUI task cancels the old timer before any
                    // asynchronous open. Windows applies mode switches inline.
                    drop(idle_graphics.take());
                    if trim_gpu {
                        let resume = cx.update(|cx| {
                            cx.graphical_environment().is_none().then(|| {
                                cx.request_windowing(gpui::WindowingRequest::Windowed(
                                    gpui::GraphicalEnvironment::detect(),
                                ))
                            })
                        });
                        if let Some(resume) = resume {
                            if let Err(error) = resume.await {
                                eprintln!("Could not restore graphics: {error:#}");
                                break;
                            }
                            if std::env::args_os().any(|arg| arg == "--verify-release") {
                                eprintln!("warm-graphics attached");
                            }
                        }
                    }
                    let pending = cx.update(|cx| {
                        if let Some(window) = cx.windows().first() {
                            if home {
                                let _ = window.update(cx, |_, w, cx| home::restore(w, cx));
                            }
                            None
                        } else {
                            Some(open(cx))
                        }
                    });
                    if let Some(task) = pending {
                        task.await;
                    }
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        } else {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            open(cx).detach();
        }
    });
}
