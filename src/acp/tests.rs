#![allow(clippy::unwrap_used)]

use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufReader, BufWriter, Cursor};

struct Peer(RefCell<Script>);

struct Script {
    script: VecDeque<(Value, Vec<Value>)>,
    pending: Vec<u8>,
    incoming: Cursor<Vec<u8>>,
}

impl Read for &Peer {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.0.borrow_mut().incoming.read(data)
    }
}

impl Write for &Peer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().pending.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut peer = self.0.borrow_mut();
        let (expected, replies) = peer.script.pop_front().unwrap();
        assert_eq!(peer.pending.last(), Some(&b'\n'));
        assert_eq!(
            serde_json::from_slice::<Value>(&peer.pending).unwrap(),
            expected
        );
        peer.pending.clear();
        let mut next = Vec::new();
        // Keep unread frames from the current batch before adding new replies.
        peer.incoming.read_to_end(&mut next)?;
        for reply in replies {
            writeln!(next, "{reply}")?;
        }
        peer.incoming = Cursor::new(next);
        Ok(())
    }
}

#[test]
fn streams_only_session_text_and_cancels_permissions() {
    let update = |session, kind, text| {
        json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":session,"update":{"sessionUpdate":kind,"content":{"type":"text","text":text}}
        }})
    };
    let peer = Peer(RefCell::new(Script {
        script: VecDeque::from([
            (
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                    "protocolVersion":1,"clientCapabilities":{}
                }}),
                vec![json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}})],
            ),
            (
                json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{
                    "cwd":"/agent","mcpServers":[]
                }}),
                vec![json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"ours"}})],
            ),
            (
                json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{
                    "sessionId":"ours","prompt":[{"type":"text","text":"Hello"}]
                }}),
                vec![
                    update("other", "agent_message_chunk", "ignore"),
                    update("ours", "agent_thought_chunk", "private"),
                    update("ours", "agent_message_chunk", "Hi"),
                    json!({"jsonrpc":"2.0","id":"permission","method":"session/request_permission","params":{
                        "sessionId":"ours","options":[{"optionId":"allow","kind":"allow_once","name":"Allow"}],"toolCall":{"toolCallId":"tool"}
                    }}),
                ],
            ),
            (
                json!({"jsonrpc":"2.0","id":"permission","result":{"outcome":{"outcome":"cancelled"}}}),
                vec![
                    json!({"jsonrpc":"2.0","id":7,"method":"fs/read_text_file","params":{
                        "sessionId":"ours","path":"/private"
                    }}),
                ],
            ),
            (
                json!({"jsonrpc":"2.0","id":7,"error":{"code":-32601,"message":"Unsupported request"}}),
                vec![
                    update("ours", "agent_message_chunk", "!"),
                    json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}),
                ],
            ),
        ]),
        pending: Vec::new(),
        incoming: Cursor::default(),
    }));
    let mut visible = String::new();
    let result = run_turn(
        BufReader::new(&peer),
        BufWriter::new(&peer),
        Path::new("/agent"),
        "Hello",
        |text| visible.push_str(text),
    );
    assert_eq!(result.unwrap(), StopReason::EndTurn);
    assert!(peer.0.borrow().script.is_empty());
    assert_eq!(visible, "Hi!");
}

fn run_script(input: &[u8], output: &mut Vec<u8>, prompt: &str) -> Result<StopReason, Error> {
    run_turn(
        Cursor::new(input),
        output,
        Path::new("/agent"),
        prompt,
        |_| {},
    )
}

#[test]
fn validates_peer_envelopes_and_excludes_raw_adapter_errors() {
    for frame in [
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}",
        "{bad json}\n",
        "[]\n",
        "{\"jsonrpc\":\"1.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"protocolVersion\":1}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{},\"error\":{\"code\":-32000}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"callback\",\"result\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"callback\",\"error\":{\"code\":-32601}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notice\",\"params\":null}\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":2}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"callback\",\"params\":3}\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":2}}\n",
    ] {
        assert!(matches!(
            run_script(frame.as_bytes(), &mut Vec::new(), "Hi"),
            Err(Error::MalformedFrame)
        ));
    }
    let wrong_version = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":2}}\n";
    assert!(matches!(
        run_script(wrong_version, &mut Vec::new(), "Hi"),
        Err(Error::UnsupportedVersion)
    ));
    let raw = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32000,\"message\":\"private\",\"data\":{\"token\":\"secret\"}}}\n";
    let err = run_script(raw, &mut Vec::new(), "Hi").unwrap_err();
    assert!(matches!(err, Error::Adapter(-32000)));
    assert_eq!(err.to_string(), "ACP adapter error (-32000)");
}

#[test]
fn bounds_frames_in_both_directions() {
    let input = vec![b' '; 1024 * 1024 + 1];
    assert!(matches!(
        run_script(&input, &mut Vec::new(), "Hi"),
        Err(Error::FrameTooLarge)
    ));

    let replies = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"ours\"}}\n",
    );
    let mut output = Vec::new();
    assert!(matches!(
        run_script(replies.as_bytes(), &mut output, &"\n".repeat(600_000)),
        Err(Error::FrameTooLarge)
    ));
    assert!(!String::from_utf8_lossy(&output).contains("session/prompt"));
}

#[test]
fn rejects_missing_session_and_stop_reason() {
    let initialize = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n";
    let missing_session = format!("{initialize}{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{}}}}\n");
    assert!(matches!(
        run_script(missing_session.as_bytes(), &mut Vec::new(), "Hi"),
        Err(Error::MalformedFrame)
    ));

    let missing_stop = format!("{initialize}{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"s\"}}}}\n{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{}}}}\n");
    assert!(matches!(
        run_script(missing_stop.as_bytes(), &mut Vec::new(), "Hi"),
        Err(Error::MalformedFrame)
    ));
}

#[test]
fn rejects_an_unknown_stop_reason_without_exposing_its_contents() {
    let replies = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"ours\"}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"stopReason\":\"private info\"}}\n",
    );
    let error = run_script(replies.as_bytes(), &mut Vec::new(), "Hi").unwrap_err();
    assert!(matches!(error, Error::MalformedFrame));
    assert_eq!(error.to_string(), "Malformed ACP frame");
}

#[test]
fn rejects_missing_or_non_string_visible_text_for_the_current_session() {
    for content in [json!({"type":"text"}), json!({"type":"text","text":17})] {
        let frames = [
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
            json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"ours"}}),
            json!({"jsonrpc":"2.0","method":"session/update","params":{
                "sessionId":"ours","update":{"sessionUpdate":"agent_message_chunk","content":content}
            }}),
            json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}),
        ];
        let mut input = Vec::new();
        for frame in frames {
            writeln!(input, "{frame}").unwrap();
        }
        assert!(matches!(
            run_script(&input, &mut Vec::new(), "Hi"),
            Err(Error::MalformedFrame)
        ));
    }
}

#[test]
fn bounds_traffic_without_visible_text() {
    let mut replies = Vec::new();
    replies.extend_from_slice(
        concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"ours\"}}\n",
        )
        .as_bytes(),
    );
    let update = json!({"jsonrpc":"2.0","method":"session/update","params":{
        "sessionId":"ours","update":{"sessionUpdate":"agent_thought_chunk", "content":{
            "type":"text", "text":"x".repeat(512 * 1024)
        }}
    }});
    let update = format!("{update}\n");
    for _ in 0..40 {
        replies.extend_from_slice(update.as_bytes());
    }
    replies.extend_from_slice(
        b"{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"stopReason\":\"end_turn\"}}\n",
    );
    assert!(matches!(
        run_script(&replies, &mut Vec::new(), "Hi"),
        Err(Error::TrafficLimit)
    ));
}
