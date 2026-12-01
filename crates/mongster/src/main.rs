#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod assets;
mod chrome;
mod editor_analysis;
mod editor_scrollbar;
mod fonts;
mod input;
mod modal;
mod popover;
mod pulse;
mod settings;
mod theme;
mod update;
mod updater;
mod window_state;

use gpui::{
    App, AppContext, KeyBinding, TitlebarOptions, WindowHandle, WindowOptions, actions, point, px,
    size,
};
use std::sync::{Arc, Mutex};

/// libmalloc keeps freed large spans dirty; mimalloc 2 returns them.
#[cfg(target_os = "macos")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The app's name, as it introduces itself to GitHub when it checks for updates.
pub(crate) const APP_NAME: &str = "Mongster";

actions!(application, [Quit]);

fn main() {
    let mut args = std::env::args().skip(1);
    if let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("Mongster {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--help" | "-h" => {
                println!(
                    "mongster [--version]\n\
                     MONGSTER_DATA_DIR sets the data folder.\n\
                     MONGSTER_CONNECT_URI=<uri> connects to a server at startup."
                );
                return;
            }
            _ => {
                eprintln!("Unknown option: {arg}");
                std::process::exit(2);
            }
        }
    }
    let database = app::store::data_dir().join("mongster.db");
    let store = app::store::Store::open(&database).unwrap_or_else(|error| {
        eprintln!("Cannot open {}: {error}", database.display());
        std::process::exit(1);
    });
    // Passwords live in the OS secret store, opened off the main thread: a
    // locked keyring may ask to be unlocked, and the window must not wait
    // for it.
    std::thread::spawn(|| {
        if let Err(error) = app::secrets::init() {
            eprintln!("No secret store; passwords will be asked for: {error}");
        }
    });
    let db = Arc::new(Mutex::new(store));
    app::secrets::attach(db.clone());
    let platform = gpui_platform::current_platform(false);
    gpui::Application::with_platform(platform)
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            input::bind(cx);
            popover::bind(cx);
            cx.set_prompt_builder(modal::prompt_builder);
            fonts::init(cx);
            let modifier = if cfg!(target_os = "macos") {
                "cmd"
            } else {
                "ctrl"
            };
            cx.bind_keys([KeyBinding::new(&format!("{modifier}-q"), Quit, None)]);
            cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
            // Closing the last window quits the app.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.set_global(app::state::LiveState::default());
            app::collection_view::start_history(db.clone(), cx);
            app::find::bind(cx);
            app::collection_view::bind(cx);
            updater::init(cx);
            let window = open_window(db.clone(), cx).unwrap_or_else(|error| {
                eprintln!("Cannot open the Mongster window: {error}");
                std::process::exit(1);
            });
            if let Some(uri) = std::env::var_os("MONGSTER_CONNECT_URI") {
                let uri = uri.to_string_lossy().to_string();
                let _ = window.update(cx, |shell, _, cx| shell.connect_uri(uri, cx));
            }
            cx.activate(true);
            updater::check_after_launch(cx);
        });
}

/// Opens a Mongster window with a fresh shell. The open servers live in the
/// app's shared state, so a new window finds them open and they survive the
/// window.
pub(crate) fn open_window(
    db: Arc<Mutex<app::store::Store>>,
    cx: &mut App,
) -> anyhow::Result<WindowHandle<app::shell::AppShell>> {
    let options = WindowOptions {
        window_bounds: Some(window_state::WindowState::default().bounds(cx)),
        window_min_size: Some(size(px(900.), px(560.))),
        window_decorations: settings::Preferences::default()
            .wayland_decorations(cx.compositor_name()),
        // Matches the .desktop file's name and StartupWMClass, so Linux
        // desktops show the app icon and group the windows.
        app_id: Some("app.mongster".into()),
        window_background: theme::window_backdrop(false),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        titlebar: Some(TitlebarOptions {
            title: Some("Mongster".into()),
            appears_transparent: cfg!(any(target_os = "macos", target_os = "windows")),
            traffic_light_position: if cfg!(target_os = "macos") {
                Some(point(px(12.), px((theme::TITLE_BAR_HEIGHT - 14.) / 2.)))
            } else {
                None
            },
        }),
        ..Default::default()
    };
    cx.open_window(options, |_window, cx| {
        cx.new(|cx| app::shell::AppShell::new(db, cx))
    })
}
