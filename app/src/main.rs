//! The Quick Calc window. All calculation and storage lives in the engine; this file
//! connects it to the web UI, the clipboard, the tray and the global hotkey.

#![windows_subsystem = "windows"]

mod ai;
mod clipboard;

use qcalc_engine::book::{default_path, CellView, ConsoleLine, Edit, Rect};
use qcalc_engine::command::{self, Reply};
use qcalc_engine::complete::Suggestion;
use qcalc_engine::{rates, value::Value, Book};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, Theme, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

const YOU: &str = "you";

struct Inner {
    book: Book,
    /// What the UI already has for the tab on screen, so that only changes are sent.
    sent_tab: i64,
    sent: HashMap<(u32, u32), CellView>,
    /// Settings as last applied to the window, hotkey and tray.
    applied: Option<[String; 3]>,
    hotkey_error: Option<String>,
}

struct App {
    inner: Mutex<Inner>,
    /// The `ai` request being worked on. When both locks are needed, this one is taken first.
    ai: Mutex<Option<ai::Run>>,
    started: Instant,
    shown_once: AtomicBool,
    start_hidden: bool,
}

impl App {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // The book reloads itself from disk after an error, so a poisoned lock is still usable.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn ai(&self) -> MutexGuard<'_, Option<ai::Run>> {
        self.ai.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Serialize)]
struct TabInfo {
    id: i64,
    name: String,
}

/// Everything the UI needs to catch up with the workbook.
#[derive(Serialize)]
struct Sync {
    tabs: Vec<TabInfo>,
    tab: i64,
    full: bool,
    cells: Vec<CellView>,
    removed: Vec<(u32, u32)>,
    widths: BTreeMap<u32, f64>,
    config: BTreeMap<&'static str, String>,
    rates_day: Option<String>,
    console: Vec<ConsoleLine>,
    hotkey_error: Option<String>,
}

type Cmd<T> = Result<T, String>;

#[tauri::command(async)]
fn sync(app: State<App>, tab: Option<i64>, full: bool) -> Cmd<Sync> {
    let mut guard = app.lock();
    let s = &mut *guard;
    s.book.refresh()?;
    let tab = tab.filter(|t| s.book.tab(*t).is_some()).unwrap_or_else(|| s.book.active_tab());
    let full = full || tab != s.sent_tab;
    if full {
        s.sent.clear();
        s.sent_tab = tab;
        s.book.set_setting("active_tab", Some(&tab.to_string()))?;
    }
    let now: HashMap<_, _> = s.book.view(tab, None).into_iter().map(|c| ((c.row, c.col), c)).collect();
    let removed = s.sent.keys().filter(|k| !now.contains_key(k)).copied().collect();
    let cells = now.iter().filter(|(k, c)| s.sent.get(k) != Some(c)).map(|(_, c)| c.clone()).collect();
    s.sent = now;
    Ok(Sync {
        tabs: s.book.tabs.iter().map(|t| TabInfo { id: t.id, name: t.meta.name.clone() }).collect(),
        tab,
        full,
        cells,
        removed,
        widths: s.book.tab(tab).map(|t| t.widths.clone()).unwrap_or_default(),
        config: command::CONFIG.iter().map(|c| (c.0, command::config(&s.book, c.0))).collect(),
        rates_day: s.book.rates_day(),
        console: s.book.console(200)?,
        hotkey_error: s.hotkey_error.clone(),
    })
}

#[tauri::command(async)]
fn edit(app: State<App>, label: String, edits: Vec<Edit>) -> Cmd<bool> {
    app.lock().book.edit_all(YOU, &label, edits)
}

/// Runs a console line. `log` is false for keys such as `u`, which reuse commands quietly.
#[tauri::command(async)]
fn exec(handle: AppHandle, app: State<App>, tab: i64, line: String, log: bool) -> Cmd<Reply> {
    let mut reply = command::run(&mut app.lock().book, tab, YOU, &line);
    if reply.code == Some("#RATES") && app.lock().book.rates().is_empty() {
        match rates::fetch().and_then(|r| app.lock().book.store_rates(&r)) {
            Ok(()) => reply = command::run(&mut app.lock().book, tab, YOU, &line),
            Err(e) => reply.output = e,
        }
    }
    if log && !line.trim().eq_ignore_ascii_case("cls") {
        app.lock().book.log_console(YOU, &line, &reply.output, reply.ok)?;
    }
    apply_config(&handle);
    Ok(reply)
}

#[derive(Serialize)]
struct Peek {
    text: String,
    kind: &'static str,
}

/// The result of an unfinished line, for the live preview.
#[tauri::command(async)]
fn peek(app: State<App>, tab: i64, text: String) -> Peek {
    let s = app.lock();
    let v = s.book.evaluate(tab, &text);
    let text = if let Value::Err(e) = &v { e.msg.clone() } else { v.display(s.book.date_format()) };
    Peek { text, kind: v.kind() }
}

#[tauri::command(async)]
fn complete(app: State<App>, tab: i64, before: String) -> Vec<Suggestion> {
    qcalc_engine::complete::complete(&app.lock().book, tab, &before)
}

#[tauri::command(async)]
fn copy(app: State<App>, tab: i64, rect: Rect, rows: bool, plain: bool) -> Cmd<()> {
    let data = clipboard::build(&app.lock().book, tab, rect, rows, plain);
    clipboard::write(data)
}

#[tauri::command(async)]
fn read_clipboard() -> Cmd<clipboard::Contents> {
    clipboard::read()
}

/// The UI has drawn its first frame, so the window can appear without a white flash.
#[tauri::command]
fn ready(handle: AppHandle, app: State<App>) -> u128 {
    if !app.shown_once.swap(true, Ordering::Relaxed) && !app.start_hidden {
        show(&handle);
    }
    app.started.elapsed().as_millis()
}

#[tauri::command]
fn hide(handle: AppHandle) {
    close(&handle);
}

fn show(handle: &AppHandle) {
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = handle.emit("shown", ());
    }
}

/// Hides to the tray, or quits when the tray is turned off.
fn close(handle: &AppHandle) {
    let tray = command::config(&handle.state::<App>().lock().book, "tray");
    if tray == "off" {
        handle.exit(0);
    } else if let Some(w) = handle.get_webview_window("main") {
        let _ = w.hide();
    }
}

fn toggle(handle: &AppHandle) {
    let Some(w) = handle.get_webview_window("main") else { return };
    if w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) {
        close(handle);
    } else {
        show(handle);
        let _ = handle.emit("console", ());
    }
}

/// Brings the theme, hotkey and tray in line with the settings.
fn apply_config(handle: &AppHandle) {
    let app = handle.state::<App>();
    let (now, old) = {
        let mut s = app.lock();
        let now = ["theme", "hotkey", "tray"].map(|k| command::config(&s.book, k));
        let old = s.applied.replace(now.clone());
        (now, old)
    };
    let changed = |i: usize| old.as_ref().is_none_or(|o| o[i] != now[i]);
    if changed(0) {
        if let Some(w) = handle.get_webview_window("main") {
            let _ = w.set_theme(match now[0].as_str() {
                "dark" => Some(Theme::Dark),
                "light" => Some(Theme::Light),
                _ => None,
            });
        }
    }
    if changed(1) {
        let keys = handle.global_shortcut();
        let _ = keys.unregister_all();
        let result = if now[1] == "off" {
            Ok(())
        } else {
            keys.on_shortcut(now[1].as_str(), |h, _, e| {
                if e.state == ShortcutState::Pressed {
                    toggle(h);
                }
            })
        };
        app.lock().hotkey_error = result.err().map(|e| {
            format!("The hotkey {} could not be used ({e}). Choose another with: config hotkey ctrl+alt+k", now[1])
        });
    }
    if changed(2) {
        if let Some(t) = handle.tray_by_id("main") {
            let _ = t.set_visible(now[2] != "off");
        }
    }
}

fn make_tray(handle: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(handle, "open", "Open Quick Calc", true, None::<&str>)?;
    let on = handle.autolaunch().is_enabled().unwrap_or(false);
    let login = CheckMenuItem::with_id(handle, "login", "Start with Windows", true, on, None::<&str>)?;
    let quit = MenuItem::with_id(handle, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(handle, &[&open, &login, &quit])?;
    TrayIconBuilder::with_id("main")
        .icon(handle.default_window_icon().expect("the icon is bundled").clone())
        .tooltip("Quick Calc")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |h, e| match e.id.as_ref() {
            "open" => show(h),
            "quit" => h.exit(0),
            "login" => {
                let auto = h.autolaunch();
                let _ = if auto.is_enabled().unwrap_or(false) { auto.disable() } else { auto.enable() };
                let _ = login.set_checked(auto.is_enabled().unwrap_or(false));
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show(tray.app_handle());
            }
        })
        .build(handle)?;
    Ok(())
}

/// Notices changes made by `qcalc` or an agent while the window is open.
fn watch_file(handle: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(300));
        let visible = handle.get_webview_window("main").is_some_and(|w| w.is_visible().unwrap_or(false));
        if visible && handle.state::<App>().lock().book.refresh().unwrap_or(false) {
            apply_config(&handle);
            let _ = handle.emit("changed", ());
        }
    });
}

fn keep_rates_fresh(handle: AppHandle) {
    std::thread::spawn(move || loop {
        let app = handle.state::<App>();
        let due = app.lock().book.rates_due();
        if due {
            if let Ok(r) = rates::fetch() {
                let _ = app.lock().book.store_rates(&r);
                let _ = handle.emit("changed", ());
            }
        }
        std::thread::sleep(Duration::from_secs(600));
    });
}

/// Shows an error when there is no window yet to show it in.
fn fatal(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (text, title) = (wide(message), wide("Quick Calc"));
        // SAFETY: both strings end in zero and outlive the call.
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
    }
    eprintln!("{message}");
}

fn main() {
    let started = Instant::now();
    let book = match Book::open(&default_path()) {
        Ok(b) => b,
        Err(e) => {
            fatal(&format!("Quick Calc could not open its data.\n\n{e}"));
            std::process::exit(1);
        }
    };
    let inner = Inner { book, sent_tab: 0, sent: HashMap::new(), applied: None, hotkey_error: None };
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|h, _, _| show(h)))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .manage(App {
            inner: Mutex::new(inner),
            ai: Mutex::new(None),
            started,
            shown_once: AtomicBool::new(false),
            start_hidden: std::env::args().any(|a| a == "--hidden"),
        })
        .invoke_handler(tauri::generate_handler![sync, edit, exec, ai::ai, peek, complete, copy, read_clipboard, ready, hide])
        .setup(|app| {
            let handle = app.handle().clone();
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Quick Calc")
                .inner_size(1000.0, 680.0)
                .min_inner_size(420.0, 320.0)
                .visible(false)
                .build()?;
            make_tray(&handle)?;
            apply_config(&handle);
            watch_file(handle.clone());
            keep_rates_fresh(handle);
            Ok(())
        })
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                close(w.app_handle());
            }
        })
        .build(tauri::generate_context!())
        .expect("Quick Calc could not start")
        .run(|handle, e| {
            if let RunEvent::Exit = e {
                ai::stop(handle);
            }
        });
}
