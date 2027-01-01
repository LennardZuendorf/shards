//! ACP v1 over a caller-supplied, newline-delimited JSON-RPC transport.

use std::io::{self, BufRead, Read, Write};
use std::path::Path;

use serde_json::{json, Value};

const MAX_FRAME: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("ACP requires an absolute UTF-8 working directory")]
    InvalidDirectory,
    #[error("ACP transport I/O failed")]
    Io(#[from] io::Error),
    #[error("ACP adapter disconnected")]
    Disconnected,
    #[error("Malformed ACP frame")]
    MalformedFrame,
    #[error("ACP frame too large")]
    FrameTooLarge,
    #[error("Unsupported ACP protocol version")]
    UnsupportedVersion,
    #[error("ACP adapter error ({0})")]
    Adapter(i64),
}

/// Run one prompt in a newly opened session. The caller owns transport deadlines and shutdown.
/// The callback receives only visible assistant text for the new session.
pub fn run_turn(
    input: impl BufRead,
    output: impl Write,
    cwd: &Path,
    prompt: &str,
    mut on_text: impl FnMut(&str),
) -> Result<StopReason, Error> {
    let cwd = cwd
        .to_str()
        .filter(|_| cwd.is_absolute())
        .ok_or(Error::InvalidDirectory)?;
    if prompt.len() > MAX_FRAME || cwd.len() > MAX_FRAME {
        return Err(Error::FrameTooLarge);
    }

    let mut wire = Wire { input, output };
    wire.send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":1,"clientCapabilities":{}
        }}),
    )?;
    let initialized = wire.response(1, |_| Ok(()))?;
    if initialized["protocolVersion"] != 1 {
        return Err(Error::UnsupportedVersion);
    }

    wire.send(
        json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{
            "cwd":cwd,"mcpServers":[]
        }}),
    )?;
    let session = wire.response(2, |_| Ok(()))?;
    let session_id = required_text(&session["sessionId"])?;
    wire.send(
        json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{
            "sessionId":session_id,"prompt":[{"type":"text","text":prompt}]
        }}),
    )?;
    let mut finished = wire.response(3, |msg| {
        let params = &msg["params"];
        let update = &params["update"];
        if msg["method"] == "session/update"
            && params["sessionId"] == session_id
            && update["sessionUpdate"] == "agent_message_chunk"
            && update["content"]["type"] == "text"
        {
            let text = update["content"]["text"]
                .as_str()
                .ok_or(Error::MalformedFrame)?;
            on_text(text);
        }
        Ok(())
    })?;
    serde_json::from_value(finished["stopReason"].take()).map_err(|_| Error::MalformedFrame)
}

fn required_text(value: &Value) -> Result<&str, Error> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or(Error::MalformedFrame)
}

struct Wire<R, W> {
    input: R,
    output: W,
}

impl<R: BufRead, W: Write> Wire<R, W> {
    fn send(&mut self, message: Value) -> Result<(), Error> {
        let mut frame = serde_json::to_vec(&message).map_err(|_| Error::MalformedFrame)?;
        if frame.len() > MAX_FRAME {
            return Err(Error::FrameTooLarge);
        }
        frame.push(b'\n');
        self.output.write_all(&frame)?;
        self.output.flush()?;
        Ok(())
    }

    fn receive(&mut self) -> Result<Value, Error> {
        let mut frame = Vec::new();
        (&mut self.input)
            .take((MAX_FRAME + 1) as u64)
            .read_until(b'\n', &mut frame)?;
        if frame.is_empty() {
            return Err(Error::Disconnected);
        }
        if frame.pop() != Some(b'\n') {
            return Err(if frame.len() == MAX_FRAME {
                Error::FrameTooLarge
            } else {
                Error::MalformedFrame
            });
        }
        let message: Value = serde_json::from_slice(&frame).map_err(|_| Error::MalformedFrame)?;
        if message["jsonrpc"] != "2.0" {
            return Err(Error::MalformedFrame);
        }
        Ok(message)
    }

    fn response(
        &mut self,
        expected_id: u64,
        mut notify: impl FnMut(&Value) -> Result<(), Error>,
    ) -> Result<Value, Error> {
        loop {
            let mut message = self.receive()?;
            if let Some(method) = message.get("method") {
                if message.get("result").is_some() || message.get("error").is_some() {
                    return Err(Error::MalformedFrame);
                }
                if message
                    .get("params")
                    .is_some_and(|params| !params.is_object() && !params.is_array())
                {
                    return Err(Error::MalformedFrame);
                }
                let method = required_text(method)?;
                match message.get("id") {
                    Some(id) if id.is_string() || id.is_number() => {
                        let reply = if method == "session/request_permission" {
                            json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}})
                        } else {
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported request"}})
                        };
                        self.send(reply)?;
                    }
                    Some(_) => return Err(Error::MalformedFrame),
                    None => notify(&message)?,
                }
                continue;
            }

            if message["id"].as_u64() != Some(expected_id) {
                return Err(Error::MalformedFrame);
            }
            return match (message.get("result"), message.get("error")) {
                (Some(result), None) if result.is_object() => Ok(message["result"].take()),
                (None, Some(error)) if error["message"].is_string() => {
                    let code = error["code"].as_i64().ok_or(Error::MalformedFrame)?;
                    Err(Error::Adapter(code))
                }
                _ => Err(Error::MalformedFrame),
            };
        }
    }
}

#[cfg(test)]
mod tests;
