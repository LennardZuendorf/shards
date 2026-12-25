//! The native shell forwards vault work and relays change events from the selected daemon.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::string_slice
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use shards_host::desktop_bridge::{env_vault, BridgeEvent, DesktopBridge};
use shards_host::CallError;
use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Emitter, Manager, Window, WindowEvent};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use tauri_plugin_opener::OpenerExt;

struct AppState(Arc<DesktopBridge>);

const QUIT_ITEM: &str = "shards-quit";

/// Whether the webview holds typed text that closing would lose, and whether we are asking.
#[derive(Default)]
struct Unsaved {
    dirty: AtomicBool,
    asking: AtomicBool,
}

#[derive(Debug, PartialEq)]
enum OnClose {
    Allow,
    Ask,
    Wait,
}

fn on_close(dirty: bool, asking: bool) -> OnClose {
    match (dirty, asking) {
        (false, _) => OnClose::Allow,
        (true, false) => OnClose::Ask,
        (true, true) => OnClose::Wait,
    }
}

#[tauri::command]
fn shards_set_unsaved(state: tauri::State<'_, Unsaved>, dirty: bool) {
    state.dirty.store(dirty, Ordering::SeqCst);
}

/// Non-blocking: this runs on the main thread. The safe answer is the Enter and Escape default.
fn ask_to_discard(window: &Window) {
    let dialog = window
        .dialog()
        .message("Closing now discards text you have not saved.")
        .title("Discard unsaved text?")
        .kind(MessageDialogKind::Warning)
        .parent(window);
    let target = window.clone();
    // `destroy` sends no second close request.
    let answer = move |discard: bool| {
        target
            .state::<Unsaved>()
            .asking
            .store(false, Ordering::SeqCst);
        if discard {
            let _ = target.destroy();
        }
    };
    // The first button is the Enter default (NSAlert and GTK both) and Escape answers with the
    // last one, so both ends keep the text and only the middle button discards it.
    dialog
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            "Keep editing".into(),
            "Discard".into(),
            "Cancel".into(),
        ))
        .show_with_result(move |result| {
            answer(matches!(result, MessageDialogResult::Custom(label) if label == "Discard"))
        });
}

/// Cmd+Q in the default macOS menu calls `terminate:`, which cannot be vetoed. Swap it for an
/// item that closes the window, so the close request above runs.
fn replace_quit_item(app: &AppHandle) -> tauri::Result<()> {
    let menu = Menu::default(app)?;
    if let Some(first) = menu.items()?.first().and_then(|item| item.as_submenu()) {
        if let Some(last) = first.items()?.len().checked_sub(1) {
            first.remove_at(last)?;
            first.append(&MenuItem::with_id(
                app,
                QUIT_ITEM,
                "Quit Shards",
                true,
                Some("CmdOrCtrl+Q"),
            )?)?;
        }
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        if event.id() == QUIT_ITEM {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.close();
            }
        }
    });
    Ok(())
}

fn unknown(message: impl Into<String>) -> CallError {
    CallError::Unknown {
        message: message.into(),
    }
}

/// One generic command: exact parity with the stdio MCP tool surface plus the `host_*` tools.
/// `async` + spawn_blocking: the core is synchronous and a sync command would run on the main
/// thread.
#[tauri::command]
async fn shards_call(
    state: tauri::State<'_, AppState>,
    tool: String,
    args: Value,
) -> Result<Value, CallError> {
    let bridge = state.0.clone();
    // `SHARDS_DESKTOP_TRACE=1`: one stderr line per call, so a headless smoke run can prove the
    // page loaded under the CSP and reached Rust through the capability.
    if std::env::var_os("SHARDS_DESKTOP_TRACE").is_some() {
        eprintln!("shards_call {tool}");
    }
    tauri::async_runtime::spawn_blocking(move || bridge.call(&tool, &args))
        .await
        .map_err(|e| unknown(e.to_string()))?
}

/// "Open in" (R41): open one vault file outside the app. `with` = `obsidian` (the file in
/// Obsidian), `default` (the system default app) or `reveal` (Finder). The path must be a
/// regular file inside an enabled space root, so the webview needs no `opener:allow-open-path`
/// scope of its own.
#[tauri::command]
async fn shards_open(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    path: String,
    with: String,
) -> Result<(), CallError> {
    let bridge = state.0.clone();
    let real = tauri::async_runtime::spawn_blocking(move || bridge.openable_path(&path))
        .await
        .map_err(|e| unknown(e.to_string()))??;
    let opener = app.opener();
    let done = match with.as_str() {
        "obsidian" => opener.open_url(shards_host::obsidian_url(&real), None::<&str>),
        "default" => opener.open_path(real.display().to_string(), None::<&str>),
        "reveal" => opener.reveal_item_in_dir(&real),
        other => return Err(unknown(format!("unknown open target '{other}'"))),
    };
    done.map_err(|e| unknown(e.to_string()))
}

/// What the first screen needs: whether to show setup, and what to prefill.
#[tauri::command]
fn shards_setup_status(state: tauri::State<'_, AppState>) -> Value {
    json!({
        "configured": state.0.configured(),
        "default_vault": shards_host::desktop_bridge::default_vault().display().to_string(),
        "env_vault": env_vault(),
    })
}

/// First run: write the config (never over an existing one) and connect.
#[tauri::command]
async fn shards_setup(
    state: tauri::State<'_, AppState>,
    vault: String,
    name: String,
) -> Result<Value, CallError> {
    let bridge = state.0.clone();
    let vault = tauri::async_runtime::spawn_blocking(move || {
        bridge.first_run(&PathBuf::from(vault), &name, env_vault().as_deref())
    })
    .await
    .map_err(|e| unknown(e.to_string()))??;
    Ok(json!({ "vault": vault.display().to_string() }))
}

/// The system folder dialog; `None` when the person cancelled.
async fn pick_folder(app: &AppHandle) -> Result<Option<PathBuf>, CallError> {
    let dialog = app.dialog().clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        dialog
            .file()
            .set_title("Choose a Shards vault folder")
            .blocking_pick_folder()
    })
    .await
    .map_err(|e| unknown(e.to_string()))?;
    picked
        .map(|p| {
            p.into_path()
                .map_err(|e| unknown(format!("not a local folder: {e}")))
        })
        .transpose()
}

#[tauri::command]
async fn shards_pick_folder(app: AppHandle) -> Result<Option<String>, CallError> {
    Ok(pick_folder(&app)
        .await?
        .map(|folder| folder.display().to_string()))
}

/// "Change folder…": pick one, write it to the config so the CLI and agents follow, and switch.
/// Returns `{vault}` on a switch, `null` when the user cancelled.
#[tauri::command]
async fn host_pick_vault(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Value, CallError> {
    // Before the dialog: a choice that cannot take effect is not offered.
    state.0.can_change_vault(env_vault().as_deref())?;
    let Some(folder) = pick_folder(&app).await? else {
        return Ok(Value::Null);
    };
    let bridge = state.0.clone();
    let vault = tauri::async_runtime::spawn_blocking(move || {
        bridge.change_vault(&folder, env_vault().as_deref())
    })
    .await
    .map_err(|e| unknown(e.to_string()))??;
    Ok(json!({ "vault": vault.display().to_string() }))
}

fn focus_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn run() {
    let config = std::env::var_os("SHARDS_CONFIG_PATH").map(PathBuf::from);
    let mut builder = tauri::Builder::default();
    // single-instance must be the first plugin: a second launch focuses the running window.
    #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            focus_main(app);
        }));
    }
    builder
        .plugin(tauri_plugin_window_state::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Unsaved::default())
        .on_window_event(|window, event| {
            let WindowEvent::CloseRequested { api, .. } = event else {
                return;
            };
            let state = window.state::<Unsaved>();
            let dirty = state.dirty.load(Ordering::SeqCst);
            match on_close(dirty, state.asking.load(Ordering::SeqCst)) {
                OnClose::Allow => {}
                OnClose::Wait => api.prevent_close(),
                OnClose::Ask => {
                    api.prevent_close();
                    state.asking.store(true, Ordering::SeqCst);
                    focus_main(window.app_handle());
                    ask_to_discard(window);
                }
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            // $SHARDS_VAULT wins, else the config: the one choice the CLI and agents share.
            // Nothing else is remembered, so an old desktop.json cannot override it.
            let vault = env_vault().map(PathBuf::from);
            let bridge = DesktopBridge::new(config.as_deref(), move |event| match event {
                BridgeEvent::Changed(change) => {
                    let _ = handle.emit("vault://changed", change);
                }
                BridgeEvent::State(status) => {
                    let _ = handle.emit("vault://connection", status);
                }
            });
            if let Err(error) = bridge.select(vault.as_deref()) {
                eprintln!("vault daemon connection: {error:?}");
            }
            app.manage(AppState(bridge));
            if cfg!(target_os = "macos") {
                if let Err(error) = replace_quit_item(app.handle()) {
                    eprintln!("quit menu item: {error}");
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            shards_call,
            shards_open,
            host_pick_vault,
            shards_setup_status,
            shards_setup,
            shards_pick_folder,
            shards_set_unsaved
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| eprintln!("tauri: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_asks_once_and_only_with_unsaved_text() {
        assert_eq!(on_close(false, false), OnClose::Allow);
        assert_eq!(on_close(true, false), OnClose::Ask);
        assert_eq!(on_close(true, true), OnClose::Wait);
        assert_eq!(on_close(false, true), OnClose::Allow);
    }
}
