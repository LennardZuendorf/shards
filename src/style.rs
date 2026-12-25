//! Terminal styling for a human at a tty (spec: flows/cli/product-cli-tty-styling.md).
//!
//! One seam decides whether anything is styled; every human renderer asks it. Machine output
//! (`--json`, `--quiet`) and piped output never pass through it. Only SGR 1 (bold), SGR 2 (dim)
//! and one foreground accent (carnelian) are ever emitted; a background is never set.

use std::io::IsTerminal;

/// The colour depth the accent is rendered at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Depth {
    /// `#E8622C` as a 24-bit foreground.
    Truecolor,
    /// 256-colour index 202.
    Ansi256,
    /// 16-colour yellow.
    Ansi16,
}

/// What the terminal and environment allow, detected once per invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caps {
    stdout_tty: bool,
    stderr_tty: bool,
    /// `NO_COLOR` set non-empty, or `TERM=dumb`.
    suppressed: bool,
    depth: Depth,
}

impl Caps {
    /// Styling off everywhere (tests, MCP).
    pub const OFF: Caps = Caps {
        stdout_tty: false,
        stderr_tty: false,
        suppressed: true,
        depth: Depth::Ansi16,
    };

    /// Detect from the process: the two streams and the environment.
    pub fn detect() -> Caps {
        Caps::from_parts(
            |key| std::env::var(key).ok(),
            std::io::stdout().is_terminal(),
            std::io::stderr().is_terminal(),
        )
    }

    /// The injectable constructor: an environment lookup and the two tty facts.
    pub fn from_parts(
        env: impl Fn(&str) -> Option<String>,
        stdout_tty: bool,
        stderr_tty: bool,
    ) -> Caps {
        let no_color = env("NO_COLOR").is_some_and(|v| !v.is_empty());
        let term = env("TERM").unwrap_or_default();
        let depth = match env("COLORTERM").as_deref() {
            Some("truecolor" | "24bit") => Depth::Truecolor,
            _ if term.contains("256color") => Depth::Ansi256,
            _ => Depth::Ansi16,
        };
        Caps {
            stdout_tty,
            stderr_tty,
            suppressed: no_color || term == "dumb",
            depth,
        }
    }

    /// The effective style for stdout under these flags.
    pub fn stdout(&self, json: bool, quiet: bool) -> Style {
        self.style(self.stdout_tty, json, quiet)
    }

    /// The effective style for stderr under these flags.
    pub fn stderr(&self, json: bool, quiet: bool) -> Style {
        self.style(self.stderr_tty, json, quiet)
    }

    fn style(&self, tty: bool, json: bool, quiet: bool) -> Style {
        Style {
            enabled: tty && !self.suppressed && !json && !quiet,
            depth: self.depth,
        }
    }
}

/// Whether and how to style one stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub enabled: bool,
    pub depth: Depth,
}

const RESET: &str = "\x1b[0m";

impl Style {
    /// A disabled style: every helper returns its input unchanged.
    pub const PLAIN: Style = Style {
        enabled: false,
        depth: Depth::Ansi16,
    };

    fn wrap(&self, code: &str, text: &str) -> String {
        if self.enabled && !text.is_empty() {
            format!("\x1b[{code}m{text}{RESET}")
        } else {
            text.to_string()
        }
    }

    /// SGR 2.
    pub fn dim(&self, text: &str) -> String {
        self.wrap("2", text)
    }

    /// SGR 1.
    pub fn bold(&self, text: &str) -> String {
        self.wrap("1", text)
    }

    /// The one accent, at the detected depth.
    pub fn carnelian(&self, text: &str) -> String {
        let code = match self.depth {
            Depth::Truecolor => "38;2;232;98;44",
            Depth::Ansi256 => "38;5;202",
            Depth::Ansi16 => "33",
        };
        self.wrap(code, text)
    }

    /// Unstyled text, for symmetry at call sites.
    pub fn plain(&self, text: &str) -> String {
        text.to_string()
    }

    /// Pad a tab-separated row set into aligned columns. Column 0 and `-` cells are dim, the
    /// columns in `bold_cols` are bold, the last column is never padded. Disabled: rows are
    /// returned untouched, tabs included.
    pub fn table(&self, lines: &[String], bold_cols: &[usize]) -> Vec<String> {
        if !self.enabled {
            return lines.to_vec();
        }
        let cells: Vec<Vec<&str>> = lines.iter().map(|l| l.split('\t').collect()).collect();
        let mut widths: Vec<usize> = Vec::new();
        for row in &cells {
            for (i, cell) in row.iter().enumerate() {
                let w = cell.chars().count();
                match widths.get_mut(i) {
                    Some(slot) => *slot = (*slot).max(w),
                    None => widths.push(w),
                }
            }
        }
        cells
            .iter()
            .map(|row| {
                let last = row.len().saturating_sub(1);
                let mut out = String::new();
                for (i, cell) in row.iter().enumerate() {
                    let styled = if i == 0 || *cell == "-" {
                        self.dim(cell)
                    } else if bold_cols.contains(&i) {
                        self.bold(cell)
                    } else {
                        (*cell).to_string()
                    };
                    out.push_str(&styled);
                    if i != last {
                        let pad = widths.get(i).copied().unwrap_or(0) - cell.chars().count();
                        out.push_str(&" ".repeat(pad + 2));
                    }
                }
                out
            })
            .collect()
    }

    /// A dim footer such as `3 tasks · 1 claimed`.
    pub fn footer(&self, parts: &[String]) -> String {
        self.dim(&parts.join(" · "))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn gating_matrix() {
        let base = [("TERM", "xterm-256color")];
        let on = Caps::from_parts(env(&base), true, true);
        assert!(on.stdout(false, false).enabled);
        assert!(on.stderr(false, false).enabled);
        assert!(!on.stdout(true, false).enabled, "--json");
        assert!(!on.stdout(false, true).enabled, "--quiet");
        let piped = Caps::from_parts(env(&base), false, true);
        assert!(!piped.stdout(false, false).enabled, "stdout piped");
        assert!(piped.stderr(false, false).enabled, "stderr still a tty");
        let no_color = Caps::from_parts(env(&[("TERM", "xterm"), ("NO_COLOR", "1")]), true, true);
        assert!(!no_color.stdout(false, false).enabled);
        let empty = Caps::from_parts(env(&[("TERM", "xterm"), ("NO_COLOR", "")]), true, true);
        assert!(
            empty.stdout(false, false).enabled,
            "empty NO_COLOR is unset"
        );
        let dumb = Caps::from_parts(env(&[("TERM", "dumb")]), true, true);
        assert!(!dumb.stdout(false, false).enabled);
        assert!(!Caps::OFF.stdout(false, false).enabled);
    }

    #[test]
    fn depth_detection() {
        let d = |pairs: &[(&str, &str)]| Caps::from_parts(env(pairs), true, true).depth;
        assert_eq!(
            d(&[("COLORTERM", "truecolor"), ("TERM", "xterm")]),
            Depth::Truecolor
        );
        assert_eq!(d(&[("COLORTERM", "24bit")]), Depth::Truecolor);
        assert_eq!(d(&[("TERM", "screen-256color")]), Depth::Ansi256);
        assert_eq!(d(&[("TERM", "xterm")]), Depth::Ansi16);
    }

    #[test]
    fn helpers_emit_only_sgr_and_no_background() {
        let mut style = Style {
            enabled: true,
            depth: Depth::Truecolor,
        };
        assert_eq!(style.dim("x"), "\x1b[2mx\x1b[0m");
        assert_eq!(style.bold("x"), "\x1b[1mx\x1b[0m");
        assert_eq!(style.carnelian("x"), "\x1b[38;2;232;98;44mx\x1b[0m");
        style.depth = Depth::Ansi256;
        assert_eq!(style.carnelian("x"), "\x1b[38;5;202mx\x1b[0m");
        style.depth = Depth::Ansi16;
        assert_eq!(style.carnelian("x"), "\x1b[33mx\x1b[0m");
        assert_eq!(style.plain("x"), "x");
        assert_eq!(Style::PLAIN.bold("x"), "x");
    }

    #[test]
    fn table_pads_and_dims_when_enabled_only() {
        let lines = vec![
            "t-1\topen\tbob\t-\tTitle one".to_string(),
            "t-22\tdone\t-\t2026-01-01\tTwo".to_string(),
        ];
        assert_eq!(Style::PLAIN.table(&lines, &[2]), lines);
        let style = Style {
            enabled: true,
            depth: Depth::Ansi16,
        };
        let rows = style.table(&lines, &[2]);
        assert_eq!(
            rows[0],
            "\x1b[2mt-1\x1b[0m   open  \x1b[1mbob\x1b[0m  \x1b[2m-\x1b[0m           Title one"
        );
        assert!(!rows[0].contains('\t'));
        assert!(rows[1].contains("\x1b[2m-\x1b[0m    2026-01-01  Two"));
    }
}
