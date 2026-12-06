//! Member avatars: `[[members]] avatar` names a PNG, and `host_members` returns it as a
//! `data:image/png;base64,...` URL. Every failure drops the avatar; nothing here errors.

use std::path::{Path, PathBuf};

/// Largest accepted avatar file.
pub const MAX_AVATAR_BYTES: u64 = 512 * 1024;
const PNG_MAGIC: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

/// Resolve and load one avatar as a `data:` URL, or `None` when it is unusable.
///
/// A relative `value` is tried against `config_dir`, then `vault`. The canonical path must sit
/// inside `config_dir` or `vault` (so `..` and symlink escapes are refused, and an absolute
/// path is allowed only inside those roots). The file must be a `.png` of at most 512 KiB that
/// starts with the PNG signature.
pub fn load_avatar(value: &str, config_dir: Option<&Path>, vault: &Path) -> Option<String> {
    let roots: Vec<PathBuf> = config_dir
        .into_iter()
        .chain(std::iter::once(vault))
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .collect();
    let raw = Path::new(value);
    let candidates: Vec<PathBuf> = if raw.is_absolute() {
        vec![raw.to_path_buf()]
    } else {
        config_dir
            .into_iter()
            .chain(std::iter::once(vault))
            .map(|r| r.join(raw))
            .collect()
    };
    for cand in candidates {
        let Ok(real) = std::fs::canonicalize(&cand) else {
            continue;
        };
        if !roots.iter().any(|r| real.starts_with(r)) {
            continue;
        }
        return read_png(&real);
    }
    None
}

fn read_png(path: &Path) -> Option<String> {
    let png_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if !png_ext {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_AVATAR_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if u64::try_from(bytes.len()).ok()? > MAX_AVATAR_BYTES || !bytes.starts_with(&PNG_MAGIC) {
        return None;
    }
    Some(format!("data:image/png;base64,{}", base64(&bytes)))
}

/// Standard base64 with padding (RFC 4648 section 4).
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = u32::from(chunk.first().copied().unwrap_or(0));
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        let sextet = |shift: u32| {
            let idx = usize::try_from((n >> shift) & 63).unwrap_or(0);
            T.get(idx).copied().map_or('=', char::from)
        };
        out.push(sextet(18));
        out.push(sextet(12));
        out.push(if chunk.len() > 1 { sextet(6) } else { '=' });
        out.push(if chunk.len() > 2 { sextet(0) } else { '=' });
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (i, o) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(i.as_bytes()), o);
        }
        assert_eq!(base64(&[0xFF, 0xFE, 0xFD]), "//79");
        assert_eq!(base64(&PNG_MAGIC), "iVBORw0KGgo=");
    }
}
