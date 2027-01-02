//! Text-only ACP adapter for the local Ollama server. Build with `cargo build --example ollama_acp`.

use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::time::Duration;

const ENDPOINT: &str = "http://127.0.0.1:11434/api/chat";
const MODEL: &str = "llama3.2:3b";
const SESSION: &str = "ollama";
const MAX_ACP_FRAME: usize = 1024 * 1024 + 1;
const MAX_OLLAMA_FRAME: usize = 64 * 1024;
const MAX_OLLAMA_BODY: u64 = 4 * 1024 * 1024;
const MAX_HISTORY: usize = 2 * 1024 * 1024;
const MAX_REPLY: usize = 1024 * 1024;

fn main() -> io::Result<()> {
    serve(io::stdin().lock(), io::stdout().lock(), ENDPOINT)
}

fn serve(mut input: impl BufRead, mut output: impl Write, endpoint: &str) -> io::Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(10 * 60)))
        .build()
        .into();
    let mut initialized = false;
    let mut history = None;
    while let Some(request) = read_frame(&mut input, MAX_ACP_FRAME)? {
        if request["jsonrpc"] != "2.0" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Expected JSON-RPC 2.0",
            ));
        }
        let Some(id) = request
            .get("id")
            .filter(|id| id.is_number() || id.is_string())
        else {
            continue;
        };
        let params = &request["params"];
        let invalid =
            || json!({"error":{"code":-32602,"message":"Unsupported parameters or session state"}});
        let mut reply = match request["method"].as_str() {
            Some("initialize") if !initialized && params["protocolVersion"] == 1 => {
                initialized = true;
                json!({"result":{"protocolVersion":1,"agentCapabilities":{}}})
            }
            Some("session/new")
                if initialized && history.is_none() && params["mcpServers"] == json!([]) =>
            {
                history = Some(Vec::new());
                json!({"result":{"sessionId":SESSION}})
            }
            Some("session/prompt") if params["sessionId"] == SESSION => {
                match (history.as_mut(), prompt_text(&params["prompt"])) {
                    (Some(messages), Some(text)) => {
                        match stream_turn(&agent, endpoint, messages, text, &mut output) {
                            Ok(reason) => json!({"result":{"stopReason":reason}}),
                            Err(error) => {
                                eprintln!("Ollama inference failed: {error}");
                                json!({"error":{"code":-32000,"message":"Ollama inference failed"}})
                            }
                        }
                    }
                    _ => invalid(),
                }
            }
            Some("initialize" | "session/new" | "session/prompt") => invalid(),
            _ => json!({"error":{"code":-32601,"message":"Unsupported method"}}),
        };
        reply["jsonrpc"] = json!("2.0");
        reply["id"] = id.clone();
        send_frame(&mut output, reply)?;
    }
    Ok(())
}

fn prompt_text(prompt: &Value) -> Option<&str> {
    let [block] = prompt.as_array()?.as_slice() else {
        return None;
    };
    if block["type"] != "text" {
        return None;
    }
    block["text"].as_str()
}

fn stream_turn(
    agent: &ureq::Agent,
    endpoint: &str,
    history: &mut Vec<Value>,
    text: &str,
    output: &mut impl Write,
) -> Result<&'static str, Box<dyn std::error::Error>> {
    // Commit both messages only once Ollama finishes the turn.
    let mut messages = history.clone();
    messages.push(json!({"role":"user","content":text}));
    let body = serde_json::to_vec(&json!({
        "model": MODEL, "messages": messages, "stream": true, "options": {"num_predict":2048}
    }))?;
    if body.len() > MAX_HISTORY {
        return Err("Conversation limit reached. Start a new session.".into());
    }
    let response = agent
        .post(endpoint)
        .header("Content-Type", "application/json")
        .send(body.as_slice())?;
    if !response.status().is_success() {
        return Err("Unexpected Ollama HTTP status".into());
    }
    let mut input = BufReader::new(response.into_body().into_reader().take(MAX_OLLAMA_BODY));
    let mut reply = String::new();
    while let Some(chunk) = read_frame(&mut input, MAX_OLLAMA_FRAME)? {
        let Some(done) = chunk["done"].as_bool() else {
            return Err("Invalid response from Ollama".into());
        };
        if let Some(text) = chunk["message"]["content"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            if reply.len() + text.len() > MAX_REPLY {
                return Err("Ollama reply limit reached".into());
            }
            reply.push_str(text);
            send_frame(
                output,
                json!({
                    "jsonrpc":"2.0", "method":"session/update", "params":{
                        "sessionId":SESSION, "update":{
                            "sessionUpdate":"agent_message_chunk", "content":{"type":"text","text":text}
                        }
                    }
                }),
            )?;
        }
        if done {
            messages.push(json!({"role":"assistant","content":reply}));
            *history = messages;
            return Ok(if chunk["done_reason"] == "length" {
                "max_tokens"
            } else {
                "end_turn"
            });
        }
    }
    Err("Ollama stream ended before completion".into())
}

fn read_frame(input: &mut impl BufRead, limit: usize) -> io::Result<Option<Value>> {
    let mut frame = Vec::new();
    input.take(limit as u64).read_until(b'\n', &mut frame)?;
    if frame.is_empty() {
        return Ok(None);
    }
    if frame.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Incomplete or oversized NDJSON frame",
        ));
    }
    Ok(Some(serde_json::from_slice(&frame)?))
}

fn send_frame(output: &mut impl Write, frame: Value) -> io::Result<()> {
    serde_json::to_writer(&mut *output, &frame)?;
    output.write_all(b"\n")?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn incomplete_or_oversized_frames_are_rejected() {
        assert!(read_frame(&mut &b"{}"[..], 3).is_err());
        assert!(read_frame(&mut &b"{}\n"[..], 2).is_err());
        assert_eq!(read_frame(&mut &b"{}\n"[..], 3).unwrap(), Some(json!({})));
    }

    #[test]
    fn two_turns_stream_visible_text_and_keep_history() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/api/chat", listener.local_addr().unwrap());
        let questions = ["Remember the word obsidian.", "What word did I give you?"];
        let answers = [["I will ", "remember it."], ["The word was ", "obsidian."]];
        let backend = std::thread::spawn(move || {
            for (turn, stream) in listener.incoming().take(2).enumerate() {
                let mut stream = stream.unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = BufReader::new(&mut stream);
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                assert_eq!(line.trim_end(), "POST /api/chat HTTP/1.1");
                let mut length = None;
                loop {
                    line.clear();
                    assert_ne!(request.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    let (name, value) = line.split_once(':').unwrap();
                    if name.eq_ignore_ascii_case("content-length") {
                        length = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
                let mut body = vec![0; length.unwrap()];
                request.read_exact(&mut body).unwrap();
                let request: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(request["model"], MODEL);
                assert_eq!(request["stream"], true);
                assert!(request.get("tools").is_none());
                let mut messages = vec![json!({"role":"user","content":questions[0]})];
                if turn == 1 {
                    messages.push(json!({"role":"assistant","content":answers[0].concat()}));
                    messages.push(json!({"role":"user","content":questions[1]}));
                }
                assert_eq!(request["messages"], json!(messages));
                let response = format!(
                    "{}\n{}\n{}\n",
                    json!({"message":{"content":answers[turn][0]},"done":false}),
                    json!({"message":{"content":answers[turn][1]},"done":false}),
                    json!({"done":true,"done_reason":"stop"})
                );
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
            }
        });
        let mut requests = Vec::new();
        let mut request = |id, method, params| {
            send_frame(
                &mut requests,
                json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            )
            .unwrap()
        };
        request(1, "initialize", json!({"protocolVersion":1}));
        request(2, "session/new", json!({"cwd":"/unused","mcpServers":[]}));
        for (turn, text) in questions.iter().enumerate() {
            request(
                turn + 3,
                "session/prompt",
                json!({"sessionId":SESSION,"prompt":[{"type":"text","text":text}]}),
            );
        }
        let mut output = Vec::new();
        serve(requests.as_slice(), &mut output, &endpoint).unwrap();
        let frames: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(frames.len(), 8);
        assert_eq!(frames[0]["result"]["protocolVersion"], 1);
        assert_eq!(frames[1]["result"]["sessionId"], SESSION);
        for (turn, answer) in answers.iter().enumerate() {
            for (frame, text) in frames[2 + turn * 3..][..2].iter().zip(answer) {
                assert_eq!(frame["method"], "session/update");
                assert_eq!(
                    frame["params"]["update"]["content"],
                    json!({"type":"text","text":text})
                );
            }
            assert_eq!(frames[4 + turn * 3]["result"]["stopReason"], "end_turn");
        }
        backend.join().unwrap();
    }
}
