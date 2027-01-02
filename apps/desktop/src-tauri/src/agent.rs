use super::{unknown, AppState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shards_host::CallError;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::Window;
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

#[derive(Default)]
pub(crate) struct LinkDialog(AtomicBool);

struct DialogLease<'a>(&'a AtomicBool);

impl Drop for DialogLease<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Operation {
    Inspect,
    Link,
    Ask,
    Poll,
    Stop,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AgentRequest {
    op: Operation,
    vault: String,
    #[serde(deserialize_with = "Option::deserialize")]
    role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    turn: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
}

impl AgentRequest {
    fn validate(&self) -> Result<(), CallError> {
        let ask_fields = (
            self.request_id.is_some(),
            self.turn.is_some(),
            self.prompt.is_some(),
        );
        let required = matches!(self.op, Operation::Ask);
        let with_link = matches!(self.op, Operation::Ask | Operation::Stop | Operation::Poll);
        if self.link_id.is_some() != with_link || ask_fields != (required, required, required) {
            return Err(unknown(
                "invalid fields for the requested native agent operation",
            ));
        }
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn shards_agent(
    window: Window,
    state: tauri::State<'_, AppState>,
    dialog: tauri::State<'_, LinkDialog>,
    request: AgentRequest,
) -> Result<Value, CallError> {
    if window.label() != "main" {
        return Err(unknown("native agent control requires the main window"));
    }
    request.validate()?;
    let bridge = state.bridge.clone();
    if !matches!(request.op, Operation::Link) {
        let request = serde_json::to_value(request).map_err(|error| unknown(error.to_string()))?;
        return tauri::async_runtime::spawn_blocking(move || bridge.agent(&request))
            .await
            .map_err(|error| unknown(error.to_string()))?;
    }
    let selection = bridge.begin_agent_link(&request.vault, request.role.as_deref())?;
    if dialog.0.swap(true, Ordering::AcqRel) {
        return Err(unknown("an ACP adapter selection is already open"));
    }
    let _picker_lease = DialogLease(&dialog.0);
    tauri::async_runtime::spawn_blocking(move || {
        let picked = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Choose a local text-only ACP adapter")
            .blocking_pick_file();
        let Some(picked) = picked else {
            return Ok(Value::Null);
        };
        let executable = picked
            .into_path()
            .map_err(|error| unknown(format!("the adapter must be a local file ({error})")))?;
        let pending = bridge.prepare_picked_agent_link(selection, &executable)?;
        let recipient = pending.role().map_or_else(
            || "Shards Assistant".to_owned(),
            |role| format!("the {role} role"),
        );
        let message = format!(
            concat!(
                "Link this adapter for {recipient}?\n\nAdapter: {adapter}\nVault: {vault}\n\n",
                "Verify that the adapter disables inherited tools and MCP servers. Shards runs ",
                "this code as your OS user. It can access files and services available to your ",
                "account and send prompts and supplied instructions to its model provider."
            ),
            recipient = recipient,
            adapter = pending.executable().display(),
            vault = request.vault,
        );
        let answer = window
            .dialog()
            .message(message)
            .title("Trust this ACP adapter?")
            .kind(MessageDialogKind::Warning)
            .parent(&window)
            .buttons(MessageDialogButtons::YesNoCancelCustom(
                "Keep Unlinked".into(),
                "Trust and Link".into(),
                "Cancel".into(),
            ))
            .blocking_show_with_result();
        if !matches!(answer, MessageDialogResult::Custom(label) if label == "Trust and Link") {
            return Ok(Value::Null);
        }
        bridge.confirm_agent_link(pending)
    })
    .await
    .map_err(|error| unknown(error.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn link_request_accepts_only_the_recipient_and_vault_from_the_webview() {
        let link = json!({"op":"link","vault":"/example/vault","role":null});
        assert!(serde_json::from_value::<AgentRequest>(link.clone())
            .is_ok_and(|request| request.validate().is_ok()));
        for field in ["executable", "sha256", "args", "bootstrap"] {
            let mut injected = link.clone();
            injected[field] = json!("unexpected");
            assert!(serde_json::from_value::<AgentRequest>(injected).is_err());
        }
        let mut extra = link;
        extra["prompt"] = json!("unexpected");
        assert!(serde_json::from_value::<AgentRequest>(extra)
            .is_ok_and(|request| request.validate().is_err()));
        assert!(
            serde_json::from_value::<AgentRequest>(json!({"op":"link","vault":"/vault"})).is_err()
        );
    }
}
