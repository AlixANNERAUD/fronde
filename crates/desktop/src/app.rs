//! The application: the node in this process, the window that shows it, the tray icon and the
//! notifications.

use crate::{autostart, navigation, notices, setup};
use anyhow::Context as _;
use fronde_requests::Requests;
use secrecy::ExposeSecret as _;
use std::collections::HashSet;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::webview::cookie::SameSite;
use tauri::webview::{Cookie, NewWindowResponse};
use tauri::{
    AppHandle, Manager as _, RunEvent, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tauri_plugin_notification::NotificationExt as _;
use tracing_subscriber::layer::{Layer as _, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;

const WINDOW: &str = "main";
/// The window that says why the node did not start.
const ERROR_WINDOW: &str = "error";
/// How often the application looks for new cards.
const POLL: Duration = Duration::from_secs(2);
/// How long quitting waits for blocking work still running, as `fronde serve` does.
const SHUTDOWN: Duration = Duration::from_secs(3);

/// The node while it runs, kept as Tauri's state.
struct Running(Mutex<Option<Serving>>);

/// What the window shows, kept as Tauri's state: the node and the chat's sign-in.
struct Shown {
    node: Url,
    session: Option<fronde::node::Session>,
}

struct Serving {
    runtime: tokio::runtime::Runtime,
    stop: tokio::sync::oneshot::Sender<()>,
    node: tokio::task::JoinHandle<()>,
    notices: tokio::task::AbortHandle,
}

/// Runs the application until the owner quits it. `hidden` shows no window at first, and `quit`
/// only stops the application that runs.
pub fn run(hidden: bool, quit: bool) -> ExitCode {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(fronde::log_filter()),
        )
        .init();
    // Before the node reads any secret.
    let checked = fronde::refuse_this_testing_build().and_then(|()| fronde::hardening::harden());
    if let Err(error) = checked {
        tracing::error!("{error:#}");
        return ExitCode::FAILURE;
    }
    let application = tauri::Builder::default()
        // First, so that a second launch does nothing but reach the first.
        .plugin(tauri_plugin_single_instance::init(|app, arguments, _| {
            if arguments.iter().any(|argument| argument == crate::QUIT) {
                app.exit(0);
            } else {
                show(app);
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .on_window_event(|window, event| {
            // Closing the window keeps the node running in the tray. Without a node there is no
            // tray: the error's window then closes the application.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.try_state::<Running>().is_some()
            {
                api.prevent_close();
                if let Err(error) = window.hide() {
                    tracing::warn!("cannot hide the window: {error}");
                }
            }
        })
        .setup(move |app| {
            if quit {
                app.handle().exit(0);
            } else if let Err(error) = start(app, hidden) {
                tracing::error!("{error:#}");
                show_error(app, &error)?;
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    match application {
        Ok(application) => {
            application.run(|app, event| {
                if let RunEvent::Exit = event {
                    stop(app);
                }
            });
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!("cannot start the application: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Starts the node, then shows it.
fn start(app: &tauri::App, hidden: bool) -> anyhow::Result<()> {
    let data = fronde_hub::config::default_data_dir()
        .context("cannot work out the data directory: there is no home directory")?;
    // Tauri makes this directory open to others: close it before Tauri makes it, and remove the
    // cookies that an earlier build left there. The error's window is incognito and writes nothing.
    if let Ok(default) = app.path().app_local_data_dir()
        && let Err(error) = setup::close_default_storage(&default)
    {
        tracing::warn!("{error:#}");
    }
    let directory = setup::directory(&data);
    setup::private_directory(&directory)?;
    // The web view writes its cookies, the signed-in one among them, with the user's umask: only
    // a directory closed to others keeps them private.
    let storage = directory.join("webview");
    setup::private_directory(&storage)?;
    let resources = app
        .path()
        .resource_dir()
        .context("cannot find the application's files")?;
    let components = resources.join("components");
    if components.is_dir() {
        let kept = directory.join("components");
        setup::copy_components(&components, &kept)?;
        fronde_hub::config::set_shipped_directory(kept);
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "me".to_owned());
    let path = setup::configuration(&directory, &user, &fronde::init::system_timezone())?;
    let mut config = fronde_hub::config::load(&path)?;

    let executable = std::env::current_exe().context("cannot find the application")?;
    // Set by an AppImage; another one's, inherited from whoever started this binary, is not ours.
    let appimage = std::env::var_os("APPDIR")
        .map(PathBuf::from)
        .filter(|mounted| executable.starts_with(mounted));
    let program = appimage
        .as_ref()
        .and_then(|_| std::env::var_os("APPIMAGE"))
        .map_or_else(|| executable.clone(), PathBuf::from);

    let port_file = directory.join("port");
    let port = setup::port(
        std::fs::read_to_string(&port_file).ok().as_deref(),
        |port| TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok(),
    );
    let python = Some(resources.join("python")).filter(|dir| dir.join("python.wasm").is_file());
    setup::adapt(&mut config, port, python, appimage)?;
    for missing in fronde::missing_agent_programs(&config) {
        tracing::warn!("{missing}");
    }
    let helper = setup::install_command(&directory, &executable)?;
    // Without the bundle's files, as from `cargo run`, where `fronde serve` looks.
    let site = Some(resources.join("site"))
        .filter(|dir| dir.join("index.html").is_file())
        .unwrap_or_else(fronde::default_site_root);

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    let node = runtime.block_on(fronde::start_node(config, &helper, &site))?;
    let address = node.address();
    tracing::info!("listening on http://{address} (MCP at /mcp)");
    if let Err(error) = fronde_fs::write_atomic(&port_file, address.port().to_string()) {
        tracing::warn!("cannot save the port: {error}");
    }

    let shown = Shown {
        node: format!("http://{address}/").parse()?,
        session: node.session(),
    };
    open_window(app, &shown, storage, hidden)?;
    app.manage(shown);
    let notices = runtime
        .spawn(notify(app.handle().clone(), node.requests()))
        .abort_handle();
    runtime.spawn(quit_on_signal(app.handle().clone()));
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let node = runtime.spawn(node.run_until(async {
        let _ = stopped.await;
    }));
    app.manage(Running(Mutex::new(Some(Serving {
        runtime,
        stop,
        node,
        notices,
    }))));
    // The window works without it.
    if let Err(error) = tray(app, program) {
        tracing::warn!("no tray icon: {error:#}");
    }
    Ok(())
}

/// Stops the node and then its runtime, which stops the connections and the agents.
fn stop(app: &AppHandle) {
    let Some(running) = app.try_state::<Running>() else {
        return;
    };
    let serving = running
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(serving) = serving else {
        return;
    };
    serving.notices.abort();
    let _ = serving.stop.send(());
    if let Err(error) = serving.runtime.block_on(serving.node) {
        tracing::error!("the node did not stop cleanly: {error}");
    }
    serving.runtime.shutdown_timeout(SHUTDOWN);
}

/// The window on the node's interface, signed in. The node's sign-in stays for every other
/// client.
fn open_window(
    app: &tauri::App,
    shown: &Shown,
    storage: PathBuf,
    hidden: bool,
) -> anyhow::Result<()> {
    let (navigated, opened) = (shown.node.clone(), shown.node.clone());
    let window =
        WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External("about:blank".parse()?))
            .title("Fronde")
            .data_directory(storage)
            .inner_size(1200.0, 800.0)
            .min_inner_size(360.0, 480.0)
            .visible(!hidden)
            // The page takes the files dropped on it: Tauri's own handler would keep them.
            .disable_drag_drop_handler()
            .on_navigation(move |target| {
                let stays = navigation::stays(&navigated, target);
                if !stays {
                    open_outside(target);
                }
                stays
            })
            .on_new_window(move |target, _| {
                open_outside(&navigation::outside(&opened, &target));
                NewWindowResponse::Deny
            })
            .build()?;
    sign_in(&window, shown)?;
    Ok(())
}

/// Gives the window the cookie of the current password, then loads the chat.
fn sign_in(window: &WebviewWindow, shown: &Shown) -> anyhow::Result<()> {
    if let (Some(session), Some(host)) = (&shown.session, shown.node.host_str()) {
        let (name, value) = session.cookie();
        let cookie = Cookie::build((name, value.expose_secret().to_owned()))
            .domain(host.to_owned())
            .path("/")
            .http_only(true)
            .same_site(SameSite::Lax)
            .build();
        window.set_cookie(cookie)?;
    }
    window.navigate(shown.node.clone())?;
    Ok(())
}

/// Opens a web or mail address in the owner's own programs.
fn open_outside(url: &Url) {
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return;
    }
    if let Err(error) = open::that_detached(url.as_str()) {
        tracing::warn!("cannot open a link in the browser: {error}");
    }
}

fn show(app: &AppHandle) {
    // After a failed start, the window to show is the one that says why.
    let window = app
        .get_webview_window(ERROR_WINDOW)
        .or_else(|| app.get_webview_window(WINDOW));
    let Some(window) = window else {
        return;
    };
    let raised = window
        .show()
        .and_then(|()| window.unminimize())
        .and_then(|()| window.set_focus());
    if let Err(error) = raised {
        tracing::warn!("cannot show the window: {error}");
    }
    // Signed out meanwhile, by a new password from another browser or by the owner: the
    // application does not ask for the password, so it signs its window in again.
    if let Some(shown) = app.try_state::<Shown>()
        && window
            .url()
            .is_ok_and(|url| navigation::signed_out(&shown.node, &url))
        && let Err(error) = sign_in(&window, &shown)
    {
        tracing::warn!("cannot sign the window in again: {error:#}");
    }
}

/// Whether the owner cannot see the window.
fn out_of_sight(app: &AppHandle) -> bool {
    app.get_webview_window(WINDOW).is_none_or(|window| {
        !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(false)
    })
}

/// Sends a notification for the cards that start to wait while the window is hidden.
async fn notify(app: AppHandle, requests: Option<Arc<Requests>>) {
    let Some(requests) = requests else {
        return;
    };
    let mut seen = HashSet::new();
    let mut ticks = tokio::time::interval(POLL);
    loop {
        ticks.tick().await;
        let pending = match requests.pending_before(chrono::Utc::now()).await {
            Ok(pending) => pending,
            Err(error) => {
                tracing::warn!("cannot read the cards that wait: {error:#}");
                continue;
            }
        };
        let new = notices::fresh(&mut seen, &pending);
        let Some(body) = notices::body(&new) else {
            continue;
        };
        if !out_of_sight(&app) {
            continue;
        }
        let sent = app
            .notification()
            .builder()
            .title(notices::TITLE)
            .body(body)
            .show();
        if let Err(error) = sent {
            tracing::warn!("cannot send a notification: {error}");
        }
    }
}

/// Quits as the tray's entry does when the session ends or a terminal interrupts.
async fn quit_on_signal(app: AppHandle) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let Ok(mut terminate) = signal(SignalKind::terminate()) else {
            return;
        };
        tokio::select! {
            _ = terminate.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
    }
    #[cfg(not(unix))]
    if tokio::signal::ctrl_c().await.is_err() {
        return;
    }
    app.exit(0);
}

/// The tray icon and its menu. `program` is what starting at login runs.
fn tray(app: &tauri::App, program: PathBuf) -> anyhow::Result<()> {
    let entry = autostart::file(
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
        std::env::home_dir(),
    );
    let enabled = entry.as_ref().is_some_and(|file| file.exists());
    // An application that moved, such as a new AppImage, keeps starting at login.
    if let Some(file) = entry.as_ref().filter(|_| enabled)
        && let Err(error) = autostart::set(file, &program, true)
    {
        tracing::warn!("{error:#}");
    }
    let open = MenuItem::with_id(app, "open", "Ouvrir Fronde", true, None::<&str>)?;
    let at_login = CheckMenuItem::with_id(
        app,
        "at-login",
        "Lancer à l'ouverture de session",
        entry.is_some(),
        enabled,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &at_login, &separator, &quit])?;
    let icon = app
        .default_window_icon()
        .context("the application has no icon")?
        .clone();
    TrayIconBuilder::new()
        .icon(icon)
        .tooltip("Fronde")
        .menu(&menu)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => show(app),
            "quit" => app.exit(0),
            "at-login" => {
                let Some(file) = &entry else {
                    return;
                };
                // The box has already changed: it says what is asked.
                let asked = at_login.is_checked().unwrap_or(false);
                if let Err(error) = autostart::set(file, &program, asked) {
                    tracing::warn!("{error:#}");
                    let _ = at_login.set_checked(!asked);
                }
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}

/// A window that says why the node did not start: the application has no terminal.
fn show_error(app: &tauri::App, error: &anyhow::Error) -> anyhow::Result<()> {
    let message = serde_json::to_string(&format!("{error:#}"))?;
    WebviewWindowBuilder::new(app, ERROR_WINDOW, WebviewUrl::App("error.html".into()))
        .title("Fronde")
        .inner_size(640.0, 400.0)
        // The private storage may be what failed, and this page keeps nothing.
        .incognito(true)
        .initialization_script(format!(
            "addEventListener('DOMContentLoaded', () => {{ \
             document.getElementById('error').textContent = {message}; }});"
        ))
        .build()?;
    Ok(())
}
