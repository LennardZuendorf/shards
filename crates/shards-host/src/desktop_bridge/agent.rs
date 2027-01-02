use super::{client_error, domain, unknown, CallError, DesktopBridge, Session};
use crate::agent_sessions::hash_executable;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

pub(super) type Activity = BTreeSet<(Option<String>, String)>;

/// Opaque selection captured before opening a native file picker.
pub struct AgentLinkSelection {
    session: Weak<Session>,
    generation: u64,
    vault: String,
    role: Option<String>,
}

/// Executable identity to display in a native trust dialog before confirming.
pub struct PendingLink {
    selection: AgentLinkSelection,
    executable: PathBuf,
    sha256: String,
}

impl PendingLink {
    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub fn role(&self) -> Option<&str> {
        self.selection.role.as_deref()
    }
}

impl DesktopBridge {
    fn agent_target(&self, vault: &str, changes: bool) -> Result<(u64, Arc<Session>), CallError> {
        let state = self.state();
        if state.switching || state.error.is_some() || (changes && state.closing) {
            return Err(unknown("the selected desktop session is unavailable"));
        }
        let binding = state
            .active
            .as_ref()
            .filter(|binding| binding.vault.to_str() == Some(vault))
            .ok_or_else(|| unknown("the selected vault changed"))?;
        if binding.session.native.is_none() {
            return Err(domain("native agent control is unavailable for this vault"));
        }
        Ok((binding.selection, binding.session.clone()))
    }

    fn agent_selection(&self, selection: &AgentLinkSelection) -> Result<Arc<Session>, CallError> {
        let (generation, session) = self.agent_target(&selection.vault, true)?;
        check_target(
            selection.generation,
            &selection.session,
            generation,
            &session,
        )?;
        Ok(session)
    }

    pub fn begin_agent_link(
        &self,
        vault: &str,
        role: Option<&str>,
    ) -> Result<AgentLinkSelection, CallError> {
        let (generation, session) = self.agent_target(vault, true)?;
        if vault.chars().any(char::is_control) {
            return Err(domain("the selected vault path cannot be displayed safely"));
        }
        if role.is_some_and(|role| role.is_empty() || role.chars().any(char::is_control)) {
            return Err(domain("a valid agent role is required"));
        }
        Ok(AgentLinkSelection {
            generation,
            session: Arc::downgrade(&session),
            vault: vault.to_owned(),
            role: role.map(str::to_owned),
        })
    }

    pub fn prepare_agent_link(
        &self,
        vault: &str,
        role: Option<&str>,
        executable: &Path,
    ) -> Result<PendingLink, CallError> {
        let selection = self.begin_agent_link(vault, role)?;
        self.prepare_picked_agent_link(selection, executable)
    }

    pub fn prepare_picked_agent_link(
        &self,
        selection: AgentLinkSelection,
        executable: &Path,
    ) -> Result<PendingLink, CallError> {
        self.agent_selection(&selection)?;
        let executable = executable.canonicalize().map_err(|error| {
            domain(format!(
                "could not resolve the selected ACP adapter ({error})"
            ))
        })?;
        if executable
            .to_str()
            .is_none_or(|path| path.chars().any(char::is_control))
        {
            return Err(domain(
                "the selected adapter path cannot be displayed safely",
            ));
        }
        let sha256 = hash_executable(&executable).map_err(|error| {
            domain(format!(
                "could not verify the selected ACP adapter ({error})"
            ))
        })?;
        self.agent_selection(&selection)?;
        Ok(PendingLink {
            selection,
            executable,
            sha256,
        })
    }

    pub fn confirm_agent_link(&self, link: PendingLink) -> Result<Value, CallError> {
        let session = self.agent_selection(&link.selection)?;
        let _admission = session
            .agent_activity
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.agent_selection(&link.selection)?;
        let result = native_request(
            &session,
            &json!({"op":"link","vault":link.selection.vault,"role":link.selection.role,
                "executable":link.executable,"sha256":link.sha256}),
        );
        self.agent_selection(&link.selection)?;
        result
    }

    pub fn agent(&self, request: &Value) -> Result<Value, CallError> {
        let object = request
            .as_object()
            .ok_or_else(|| domain("invalid agent request"))?;
        if object.keys().any(|key| {
            !matches!(
                key.as_str(),
                "op" | "vault" | "role" | "linkId" | "requestId" | "turn" | "prompt"
            )
        }) {
            return Err(domain("unexpected field in agent request"));
        }
        let op = request["op"]
            .as_str()
            .ok_or_else(|| domain("invalid agent operation"))?;
        let changes = match op {
            "inspect" | "poll" => false,
            "ask" | "stop" => true,
            _ => return Err(domain("use the native file picker to link an adapter")),
        };
        let vault = request["vault"]
            .as_str()
            .ok_or_else(|| domain("the selected vault is required"))?;
        let (generation, session) = self.agent_target(vault, changes)?;
        let still_selected = |changes| {
            let (now, current) = self.agent_target(vault, changes)?;
            check_target(generation, &Arc::downgrade(&session), now, &current)
        };
        let role = match object.get("role") {
            Some(Value::Null) => None,
            Some(Value::String(role)) => Some(role.clone()),
            _ => return Err(domain("the selected agent role is required")),
        };
        if !changes {
            let result = native_request(&session, request)?;
            still_selected(false)?;
            if terminal(&result) {
                if let (Some(link), Ok(mut activity)) =
                    (result["linkId"].as_str(), session.agent_activity.try_lock())
                {
                    activity.remove(&(role, link.to_owned()));
                }
            }
            return Ok(result);
        }
        let id = request["linkId"]
            .as_str()
            .ok_or_else(|| domain("an adapter generation is required"))?;
        let key = (role, id.to_owned());
        let mut activity = session
            .agent_activity
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        still_selected(true)?;
        // Keep a possibly accepted Ask visible to the close guard even if the answer is lost.
        let newly_active = op == "ask" && activity.insert(key.clone());
        let result = native_request(&session, request);
        if let Ok(snapshot) = &result {
            if (newly_active && snapshot["state"].is_null() && snapshot["error"].is_string())
                || terminal(snapshot)
                || (op == "stop" && snapshot["state"] == "unlinked")
            {
                activity.remove(&key);
            }
        }
        still_selected(false)?;
        result
    }

    /// Freeze native mutations and synchronize with any request already being dispatched.
    pub fn begin_close(&self) -> bool {
        let session = {
            let mut state = self.state();
            state.closing = true;
            state
                .active
                .as_ref()
                .map(|binding| (binding.session.clone(), binding.vault.clone()))
        };
        session.is_some_and(|(session, vault)| {
            let activity = session
                .agent_activity
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            // Hidden sessions can expire without another poll. Keep the warning for
            // any ambiguous Ask, including a request whose acknowledgement was lost.
            activity.iter().any(|(role, link)| {
                let request = json!({"op":"poll","vault":vault,"role":role,"linkId":link});
                !native_request(&session, &request).is_ok_and(|snapshot| terminal(&snapshot))
            })
        })
    }

    pub fn cancel_close(&self) {
        self.state().closing = false;
    }

    /// Revoke this UI lease and wait for its native process cleanup before destroying the window.
    pub fn finish_close(&self) -> Result<(), CallError> {
        let binding = {
            let mut state = self.state();
            state.closing = true;
            state.active.take()
        };
        if let Some(binding) = binding {
            binding.session.release().map_err(client_error)?;
        }
        Ok(())
    }
}

fn terminal(snapshot: &Value) -> bool {
    matches!(snapshot["state"].as_str(), Some("stopped" | "failed"))
}

fn check_target(
    generation: u64,
    session: &Weak<Session>,
    current: u64,
    current_session: &Arc<Session>,
) -> Result<(), CallError> {
    if generation != current || !Weak::ptr_eq(session, &Arc::downgrade(current_session)) {
        return Err(unknown(
            "the desktop session changed; inspect the current recipient",
        ));
    }
    Ok(())
}

fn native_request(session: &Session, request: &Value) -> Result<Value, CallError> {
    session
        .native
        .as_ref()
        .ok_or_else(|| domain("native agent control is unavailable"))?
        .request(request)
        .map_err(client_error)
}
