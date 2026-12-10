//! PremiereAI desktop app (GPUI, no WebView).
// No console window behind the app on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod components;
mod media;
mod screens;
mod services;
mod shell;
mod state;
mod theme;

use gpui::{App, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use state::{AppState, Screen};

fn main() {
    Application::new().with_assets(assets::Assets).run(|cx: &mut App| {
        if let Err(err) = assets::load_fonts(cx) {
            eprintln!("failed to load bundled fonts: {err:#}");
        }
        components::text_input::bind_keys(cx);

        let state = cx.new(|_| {
            let mut state = AppState::new();
            // `PREMIEREAI_SCREEN=editor` opens a specific screen (handy for UI work and screenshots).
            if let Some(screen) = std::env::var("PREMIEREAI_SCREEN").ok().and_then(|s| Screen::from_name(&s)) {
                state.screen = screen;
            }
            // `premiereai path/to/project.premiere` opens a project.
            if let Some(path) = std::env::args().nth(1).map(std::path::PathBuf::from) {
                match premiere_core::Project::load(&path) {
                    Ok(project) => {
                        state.project = project;
                        state.project_path = Some(path);
                        if std::env::var_os("PREMIEREAI_SCREEN").is_none() {
                            state.screen = Screen::Editor;
                        }
                    }
                    Err(err) => eprintln!("could not open {}: {err}", path.display()),
                }
            }
            state
        });
        let config = state.read(cx).config.clone();
        services::init(&config, cx);

        // `PREMIEREAI_WINDOW=1280x1024` overrides the initial window size.
        let (w, h) = std::env::var("PREMIEREAI_WINDOW")
            .ok()
            .and_then(|v| {
                let (w, h) = v.split_once('x')?;
                Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
            })
            .unwrap_or((1440., 900.));
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1100.), px(720.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("PremiereAI".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| shell::Shell::new(state, window, cx)),
        )
        .expect("failed to open the main window");
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
