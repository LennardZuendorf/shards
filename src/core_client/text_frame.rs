//! Local CLI transfer for a Markdown text argument whose JSON escaping exceeds the request
//! budget. The body is a length-prefixed descriptor followed by raw UTF-8. Nothing is staged
//! on disk and abandoning an incomplete HTTP request cannot create or modify a vault file.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MIME: &str = "application/vnd.shards.cli-text-v1";
pub const MAX_WIRE: usize = 16 * 1024 * 1024;
const MAX_TEXT: usize = crate::storage::walk::MAX_FILE_BYTES as usize;

/// Serialize up to one wire request. Stop at the limit even when a small input contains
/// enough control characters to expand sixfold during JSON escaping.
pub fn bounded_json(request: &Value) -> Result<Option<Vec<u8>>, String> {
    struct Buffer(Vec<u8>);
    impl std::io::Write for Buffer {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if data.len() > MAX_WIRE.saturating_sub(self.0.len()) {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut buffer = Buffer(Vec::new());
    match serde_json::to_writer(&mut buffer, request) {
        Ok(()) => Ok(Some(buffer.0)),
        Err(e) if e.io_error_kind() == Some(std::io::ErrorKind::FileTooLarge) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    request: Value,
    field: String,
}

fn candidates(value: &Value, path: &str, best: &mut Option<(String, usize)>) {
    if let Some(fields) = value.as_object() {
        for (key, value) in fields {
            // CLI field and command names are built-in identifiers, never caller supplied paths.
            if !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                continue;
            }
            let path = format!("{path}/{key}");
            if matches!(key.as_str(), "text" | "body" | "content") {
                if let Some(text) = value.as_str() {
                    if best.as_ref().is_none_or(|b| text.len() > b.1) {
                        *best = Some((path, text.len()));
                    }
                }
            } else {
                candidates(value, &path, best);
            }
        }
    }
}

pub fn encode(request: &Value) -> Result<Vec<u8>, String> {
    let mut best = None;
    candidates(
        request.get("command").ok_or("missing CLI command")?,
        "/command",
        &mut best,
    );
    let (field, size) = best.ok_or("CLI input exceeds the wire limit")?;
    if size > MAX_TEXT {
        return Err(format!("CLI text exceeds its {MAX_TEXT}-byte limit"));
    }
    let mut descriptor = Descriptor {
        request: request.clone(),
        field,
    };
    let text = descriptor
        .request
        .pointer_mut(&descriptor.field)
        .ok_or("invalid text field")?
        .take();
    let text = text.as_str().ok_or("expected a UTF-8 text field")?;
    let header = serde_json::to_vec(&descriptor).map_err(|e| e.to_string())?;
    if header.len().saturating_add(text.len()).saturating_add(4) > MAX_WIRE {
        return Err("CLI text transfer exceeds the wire limit".into());
    }
    let mut frame = Vec::with_capacity(4 + header.len() + text.len());
    frame.extend_from_slice(&(header.len() as u32).to_be_bytes());
    frame.extend_from_slice(&header);
    frame.extend_from_slice(text.as_bytes());
    Ok(frame)
}

pub fn decode(frame: &[u8]) -> Result<Value, String> {
    if frame.len() > MAX_WIRE {
        return Err("CLI text transfer exceeds the wire limit".into());
    }
    let (length, bytes) = frame
        .split_at_checked(4)
        .ok_or("truncated CLI text frame")?;
    let size = u32::from_be_bytes(length.try_into().map_err(|_| "invalid frame length")?) as usize;
    let (header, bytes) = bytes
        .split_at_checked(size)
        .ok_or("truncated CLI text descriptor")?;
    if bytes.len() > MAX_TEXT {
        return Err("CLI text exceeds its readable limit".into());
    }
    let mut descriptor: Descriptor = serde_json::from_slice(header).map_err(|e| e.to_string())?;
    let field = &descriptor.field;
    if !field.starts_with("/command/")
        || !matches!(field.rsplit('/').next(), Some("text" | "body" | "content"))
    {
        return Err("descriptor must refer to a CLI command text field".into());
    }
    let slot = descriptor
        .request
        .pointer_mut(field)
        .filter(|v| v.is_null())
        .ok_or("invalid CLI text placeholder")?;
    let text = std::str::from_utf8(bytes).map_err(|_| "CLI text must be UTF-8")?;
    *slot = Value::String(text.to_owned());
    Ok(descriptor.request)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn escaped_text_can_cross_the_json_limit_in_one_bounded_local_frame() {
        let data = serde_json::json!({"command":{"note":{"sub":{"new":{"title":"large","body":"\u{1}".repeat(3*1024*1024)}}}}});
        assert!(serde_json::to_vec(&data).unwrap().len() > MAX_WIRE);
        let frame = encode(&data).unwrap();
        assert!(frame.len() < MAX_WIRE);
        assert_eq!(decode(&frame).unwrap(), data);
        assert!(decode(&[0, 0, 0, 255, 1, 2]).is_err());
    }
}
