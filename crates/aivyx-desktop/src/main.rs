//! `aivyx-desktop` — the native desktop shell for Aivyx.
//!
//! A window that hosts the **Studio** (the web UI the daemon serves) in a
//! system webview, with a tray icon, approval notifications, a global hotkey
//! and the daemon's start and stop. It is native chrome over the web UI, not a
//! second UI: the webview runs the same Studio a browser would.
//!
//! Linux note: the webview is WebKitGTK (`webkit2gtk-4.1`) and the tray uses an
//! appindicator (`libayatana-appindicator`) — the shell's native dependencies.

use std::process::{Command, Stdio};
use std::sync::mpsc;

use auto_launch::AutoLaunchBuilder;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use wry::WebViewBuilder;

mod daemon;
mod first_run;
mod gate_watch;
#[cfg(unix)]
mod single;
mod studio;

use daemon::Request;
use first_run::SetupProblem;
use studio::Studio;

/// Everything the window reacts to besides its own events: the tray, the
/// hotkey, the app's own pages and the threads behind it.
pub(crate) enum UserEvent {
    Menu(MenuEvent),
    /// The tray icon, a notification or a second start: raise the window.
    ShowWindow,
    /// The global hotkey.
    ToggleWindow,
    /// The setup page's **Try again**.
    Retry,
    /// The welcome page's **Open setup**: `aivyx-pa init` in a terminal.
    OpenSetup,
    /// The Studio is up.
    Ready { token: Option<String> },
    /// It isn't, and this is why.
    Problem(SetupProblem),
    /// The daemon this app started has stopped; the app can end.
    Stopped,
}

/// Build the launch-on-login controller for this executable. `None` if the
/// platform autostart entry can't be constructed.
fn auto_launch() -> Option<auto_launch::AutoLaunch> {
    let exe = std::env::current_exe().ok()?;
    AutoLaunchBuilder::new()
        .set_app_name("Aivyx PA")
        .set_app_path(&exe.to_string_lossy())
        .build()
        .ok()
}

/// Whether a tray event is a click that opens the window: the left button,
/// once. The right one opens the menu, and a press is followed by a release.
fn opens_window(event: &TrayIconEvent) -> bool {
    matches!(
        event,
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
    )
}

/// What the app's own pages may ask for. The Studio's page is a web page: it
/// has no business with this, so only the app's own (which have no address)
/// are listened to.
fn asked_by_own_page(page: &str, message: &str) -> Option<UserEvent> {
    match message {
        _ if !page.starts_with("about:") => None,
        "retry" => Some(UserEvent::Retry),
        "setup" => Some(UserEvent::OpenSetup),
        _ => None,
    }
}

/// Watch for approvals on a thread of its own.
fn start_gate_watcher(proxy: EventLoopProxy<UserEvent>, studio: Studio) {
    std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(e) => return eprintln!("aivyx-desktop: no approval notifications: {e}"),
        };
        let for_token = studio.clone();
        runtime.block_on(gate_watch::run(
            studio,
            move || daemon::token(&for_token),
            |gate| {
                let proxy = proxy.clone();
                gate_watch::notify(gate, move || {
                    let _ = proxy.send_event(UserEvent::ShowWindow);
                });
            },
        ));
    });
}

/// What `build` makes, or nothing. The tray's Linux library is loaded when
/// it is first used, and a machine without it makes that panic.
fn or_none<T, E: std::fmt::Display>(build: impl FnOnce() -> Result<T, E>) -> Option<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(build)) {
        Ok(Ok(made)) => Some(made),
        Ok(Err(e)) => {
            eprintln!("aivyx-desktop: {e}");
            None
        }
        Err(_) => None,
    }
}

/// Decode the embedded brand PNG into a tray icon.
fn tray_icon_image() -> tray_icon::Icon {
    let bytes = include_bytes!("../assets/tray-icon.png");
    let decoder = png::Decoder::new(&bytes[..]);
    let mut reader = decoder.read_info().expect("valid tray PNG");
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("decode tray PNG");
    let rgba = buf[..info.buffer_size()].to_vec();
    tray_icon::Icon::from_rgba(rgba, info.width, info.height).expect("RGBA -> tray Icon")
}

fn main() -> wry::Result<()> {
    // Before anything of the window system exists: leaving with that half set
    // up crashes on Linux.
    #[cfg(unix)]
    let listener = match single::socket_path().map(|path| single::claim(&path)) {
        Some(single::Instance::Second) => return Ok(()),
        Some(single::Instance::First(listener)) => listener,
        None => None,
    };
    let env = std::env::var("AIVYX_PA_STUDIO_URL").ok();
    let studio = match Studio::choose(env.as_deref(), daemon::config_file().as_deref()) {
        Ok(studio) => studio,
        Err(e) => {
            eprintln!("aivyx-desktop: {e}");
            std::process::exit(2);
        }
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    #[cfg(unix)]
    if let Some(listener) = listener {
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            single::listen(listener, || {
                let _ = proxy.send_event(UserEvent::ShowWindow);
            });
        });
    }

    let (requests, asked) = mpsc::channel();
    let _ = requests.send(Request::Show);
    let (for_daemon, report) = (studio.clone(), proxy.clone());
    std::thread::spawn(move || {
        daemon::run(for_daemon, asked, |event| {
            let _ = report.send_event(event);
        });
    });

    // Route the tray's global menu/icon events into this event loop.
    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = menu_proxy.send_event(UserEvent::Menu(e));
    }));
    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |e| {
        if opens_window(&e) {
            let _ = tray_proxy.send_event(UserEvent::ShowWindow);
        }
    }));

    // Global hotkey (Ctrl+Shift+A) to summon the window. Best-effort: a
    // Wayland-only session can't grab globally, so a failure is logged and the
    // rest of the app runs normally. The manager must outlive the loop — kept
    // in `_hotkey_manager` (the diverging `run()` below never drops locals).
    let hotkey_proxy = proxy.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed {
            let _ = hotkey_proxy.send_event(UserEvent::ToggleWindow);
        }
    }));
    let _hotkey_manager = match GlobalHotKeyManager::new() {
        Ok(mgr) => {
            let hotkey = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyA);
            if let Err(e) = mgr.register(hotkey) {
                eprintln!("aivyx-desktop: could not register the global hotkey: {e}");
            }
            Some(mgr)
        }
        Err(e) => {
            eprintln!("aivyx-desktop: global hotkeys unavailable (Wayland-only?): {e}");
            None
        }
    };

    // Launch-on-login controller (None if the platform entry can't be built).
    let autostart = auto_launch();

    let window = WindowBuilder::new()
        .with_title("Aivyx PA Studio")
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        .build(&event_loop)
        .expect("failed to create the window");
    let webview = build_webview(&window, &studio, proxy.clone())?;

    // Tray menu: Open Studio · Restart daemon · Quit. Built after the event loop
    // (GTK is initialized by then on Linux).
    let menu = Menu::new();
    let open_item = MenuItem::new("Open Studio", true, None);
    let restart_item = MenuItem::new("Restart daemon", true, None);
    // Reflects the current autostart state; toggling enables/disables it.
    let autostart_checked = autostart
        .as_ref()
        .and_then(|a| a.is_enabled().ok())
        .unwrap_or(false);
    let autostart_item =
        CheckMenuItem::new("Start at login", autostart.is_some(), autostart_checked, None);
    let quit_item = MenuItem::new("Quit Aivyx PA", true, None);
    menu.append_items(&[
        &open_item,
        &PredefinedMenuItem::separator(),
        &restart_item,
        &autostart_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])
    .expect("build tray menu");
    let tray = or_none(|| {
        TrayIconBuilder::new()
            .with_tooltip("Aivyx PA")
            .with_icon(tray_icon_image())
            .with_menu(Box::new(menu))
            .build()
    });
    if tray.is_none() {
        eprintln!(
            "aivyx-desktop: no tray icon, so closing the window quits the app. On Linux the icon \
             needs libayatana-appindicator."
        );
    }

    let open_id = open_item.id().clone();
    let restart_id = restart_item.id().clone();
    let autostart_id = autostart_item.id().clone();
    let quit_id = quit_item.id().clone();

    // Track visibility ourselves so the hotkey can toggle reliably across
    // platforms (avoids the platform-specific `Window::is_visible`).
    let mut visible = true;
    let show = |window: &Window, visible: &mut bool| {
        window.set_visible(true);
        window.set_focus();
        *visible = true;
    };

    let mut watching = false;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let load = |html: String| {
            let _ = webview.load_html(&html);
        };
        match event {
            // Closing the window hides to the tray and keeps the daemon running
            // (the always-on-assistant model) — "Quit Aivyx PA" is the real
            // exit. Without a tray there is no such menu, so closing is it.
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                window.set_visible(false);
                visible = false;
                if tray.is_none() {
                    let _ = requests.send(Request::Quit);
                }
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == open_id {
                    show(&window, &mut visible);
                } else if e.id == restart_id {
                    load(first_run::starting_page_html());
                    let _ = requests.send(Request::Restart);
                } else if e.id == autostart_id {
                    // The CheckMenuItem flipped its own checkmark; sync the
                    // platform autostart entry to the new state.
                    if let Some(a) = autostart.as_ref() {
                        let want_on = autostart_item.is_checked();
                        let res = if want_on { a.enable() } else { a.disable() };
                        if let Err(e) = res {
                            eprintln!("aivyx-desktop: could not update launch-on-login: {e}");
                            autostart_item.set_checked(!want_on); // revert the UI
                        }
                    }
                } else if e.id == quit_id {
                    // Gone at once; the daemon gets the time it needs.
                    window.set_visible(false);
                    let _ = requests.send(Request::Quit);
                }
            }
            Event::UserEvent(UserEvent::Stopped) => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::Ready { token }) => {
                let _ = webview.load_url(&studio.entry_url(token.as_deref()));
                if !watching {
                    watching = true;
                    start_gate_watcher(proxy.clone(), studio.clone());
                }
            }
            Event::UserEvent(UserEvent::Problem(problem)) => load(first_run::setup_page_html(&problem)),
            Event::UserEvent(UserEvent::Retry) => {
                let _ = requests.send(Request::Show);
            }
            // When no terminal starts, the page says so and gives the command.
            Event::UserEvent(UserEvent::OpenSetup) => {
                let proxy = proxy.clone();
                std::thread::spawn(move || {
                    let bin = daemon::aivyx_bin();
                    let commands = first_run::setup_terminal_commands(&bin, cfg!(target_os = "macos"));
                    if !first_run::open_terminal(commands) {
                        let problem = SetupProblem::NotSetUp { bin, terminal_failed: true };
                        let _ = proxy.send_event(UserEvent::Problem(problem));
                    }
                });
            }
            Event::UserEvent(UserEvent::ShowWindow) => show(&window, &mut visible),
            Event::UserEvent(UserEvent::ToggleWindow) => {
                if visible {
                    window.set_visible(false);
                    visible = false;
                } else {
                    show(&window, &mut visible);
                }
            }
            _ => {}
        }
    });
}

/// Build the webview into the window, on the page shown while the daemon
/// starts. On Linux it attaches to the window's GTK vbox (the documented
/// wry+tao pattern); elsewhere it builds from the raw window handle.
fn build_webview(window: &Window, studio: &Studio, proxy: EventLoopProxy<UserEvent>) -> wry::Result<wry::WebView> {
    let shown = studio.clone();
    let builder = WebViewBuilder::new()
        .with_ipc_handler(move |request: wry::http::Request<String>| {
            if let Some(event) = asked_by_own_page(&request.uri().to_string(), request.body()) {
                let _ = proxy.send_event(event);
            }
        })
        // The window shows the Studio; any other link opens in the browser.
        .with_navigation_handler(move |url: String| {
            let stay = shown.may_show(&url);
            if !stay {
                open_in_browser(&url);
            }
            stay
        })
        .with_new_window_req_handler(|url: String, _features| {
            open_in_browser(&url);
            wry::NewWindowResponse::Deny
        })
        .with_html(first_run::starting_page_html());
    #[cfg(not(target_os = "linux"))]
    return builder.build(window);
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().expect("tao window should expose a default GTK vbox on Linux");
        builder.build_gtk(vbox)
    }
}

/// Open an `http`/`https` link in the user's browser, not the app window.
/// Any other scheme is dropped.
fn open_in_browser(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let started = Command::new(opener).arg(url).stdin(Stdio::null()).spawn();
    match started {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("aivyx-desktop: could not open {url} in the browser: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tray_click_opens_the_window_once() {
        let click = |button, button_state| TrayIconEvent::Click {
            id: "t".into(),
            position: Default::default(),
            rect: Default::default(),
            button,
            button_state,
        };
        assert!(opens_window(&click(MouseButton::Left, MouseButtonState::Up)));
        assert!(!opens_window(&click(MouseButton::Left, MouseButtonState::Down)));
        assert!(!opens_window(&click(MouseButton::Right, MouseButtonState::Up)));
    }

    #[test]
    fn a_tray_that_cannot_be_made_is_done_without() {
        assert_eq!(or_none(|| Ok::<_, String>(1)), Some(1));
        assert_eq!(or_none(|| Err::<i32, _>("no")), None);
        assert_eq!(or_none(|| -> Result<i32, String> { panic!("no such library") }), None);
    }

    #[test]
    fn only_the_apps_own_pages_can_ask_it_for_things() {
        assert!(matches!(asked_by_own_page("about:blank", "setup"), Some(UserEvent::OpenSetup)));
        assert!(matches!(asked_by_own_page("about:blank", "retry"), Some(UserEvent::Retry)));
        assert!(asked_by_own_page("about:blank", "other").is_none());
        assert!(asked_by_own_page("http://127.0.0.1:7843/", "setup").is_none());
    }
}
