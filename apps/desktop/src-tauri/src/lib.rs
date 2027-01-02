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

mod agent;
mod preview;

struct AppState {
    bridge: Arc<DesktopBridge>,
    default_vault: PathBuf,
}

const QUIT_ITEM: &str = "shards-quit";

/// Whether the webview holds typed text that closing would lose, and whether we are asking.
#[derive(Default)]
struct Unsaved {
    dirty: AtomicBool,
    asking: AtomicBool,
}

#[tauri::command]
fn shards_set_unsaved(state: tauri::State<'_, Unsaved>, dirty: bool) {
    state.dirty.store(dirty, Ordering::SeqCst);
}

fn close_prompt(dirty: bool, active_agent: bool) -> Option<(&'static str, &'static str)> {
    match (dirty, active_agent) {
        (false, false) => None,
        (true, false) => Some((
            "Discard unsaved text?",
            "Closing now discards text you have not saved.",
        )),
        (false, true) => Some((
            "Stop agent work and close?",
            "Closing now stops this window's agent conversations.",
        )),
        (true, true) => Some((
            "Stop agent work and close?",
            "Closing now stops this window's agent conversations and discards unsaved text.",
        )),
    }
}

fn confirm_close(window: &Window, dirty: bool, active_agent: bool) -> bool {
    let Some((title, message)) = close_prompt(dirty, active_agent) else {
        return true;
    };
    focus_main(window.app_handle());
    let confirm = if active_agent {
        "Stop and Close"
    } else {
        "Discard"
    };
    let result = window
        .dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .parent(window)
        // Enter and Escape keep the window open. Only an explicit middle-button choice closes.
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            "Keep Open".into(),
            confirm.into(),
            "Cancel".into(),
        ))
        .blocking_show_with_result();
    matches!(result, MessageDialogResult::Custom(label) if label == confirm)
}

fn request_close(window: &Window) {
    let unsaved = window.state::<Unsaved>();
    if unsaved.asking.swap(true, Ordering::AcqRel) {
        return;
    }
    let bridge = window.state::<AppState>().bridge.clone();
    let target = window.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let active = bridge.begin_close();
        let state = target.state::<Unsaved>();
        let dirty = state.dirty.load(Ordering::Acquire);
        if !confirm_close(&target, dirty, active) {
            bridge.cancel_close();
            state.asking.store(false, Ordering::Release);
            return;
        }
        if let Err(error) = bridge.finish_close() {
            eprintln!("desktop session cleanup: {error:?}");
        }
        // This releases the window without raising a second close request.
        let _ = target.destroy();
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
                format!(
                    "Quit {}",
                    app.config().product_name.as_deref().unwrap_or("Shards")
                ),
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
    let bridge = state.bridge.clone();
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
    let bridge = state.bridge.clone();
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
        "configured": state.bridge.configured(),
        "default_vault": state.default_vault.display().to_string(),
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
    let bridge = state.bridge.clone();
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
    state.bridge.can_change_vault(env_vault().as_deref())?;
    let Some(folder) = pick_folder(&app).await? else {
        return Ok(Value::Null);
    };
    let bridge = state.bridge.clone();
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
    let context = tauri::generate_context!();
    let preview = context.config().identifier == preview::IDENTIFIER;
    if preview {
        if let Err(error) = preview::prepare_launch() {
            eprintln!("Shards Preview startup: {error}");
            std::process::exit(1);
        }
    }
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
        .manage(agent::LinkDialog::default())
        .on_window_event(|window, event| {
            let WindowEvent::CloseRequested { api, .. } = event else {
                return;
            };
            if window.label() == "main" {
                api.prevent_close();
                request_close(window);
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let (config, default_vault) = if preview {
                let (config, vault) = preview::paths(&app.path().home_dir()?)?;
                (Some(config), vault)
            } else {
                (config, shards_host::desktop_bridge::default_vault())
            };
            // Stable follows the CLI and agent vault override. Preview starts without it.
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
            app.manage(AppState {
                bridge,
                default_vault,
            });
            if cfg!(target_os = "macos") {
                if let Err(error) = replace_quit_item(app.handle()) {
                    eprintln!("quit menu item: {error}");
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            shards_call,
            agent::shards_agent,
            shards_open,
            host_pick_vault,
            shards_setup_status,
            shards_setup,
            shards_pick_folder,
            shards_set_unsaved
        ])
        .run(context)
        .unwrap_or_else(|e| eprintln!("tauri: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_confirmation_covers_unsaved_text_and_active_conversations() {
        assert_eq!(close_prompt(false, false), None);
        assert!(close_prompt(true, false).is_some_and(|(title, _)| title.contains("unsaved")));
        assert!(close_prompt(false, true).is_some_and(|(title, _)| title.contains("agent")));
        assert!(close_prompt(true, true)
            .is_some_and(|(_, message)| message.contains("agent") && message.contains("unsaved")));
    }
}
