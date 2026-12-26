//! Terminal styling for a human at a tty (spec: flows/cli/product-cli-tty-styling.md).
//!
//! One seam decides whether anything is styled; every human renderer asks it. Machine output
//! (`--json`, `--quiet`) and piped output never pass through it. Only SGR 1 (bold), SGR 2 (dim)
//! and foreground hues are ever emitted; a background is never set. Carnelian means something
//! needs you, moss means you; the two grey hues exist only inside the mark.

use std::io::IsTerminal;

/// The colour depth the accent is rendered at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Depth {
    /// 24-bit foregrounds.
    Truecolor,
    /// The 256-colour palette.
    Ansi256,
    /// The 16 basic colours.
    Ansi16,
}

/// A foreground hue, with one value per [`Depth`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hue {
    /// Conflict, error, needs you; the tasks piece of the mark.
    Carnelian,
    /// You, and the pane in focus.
    Moss,
    /// The memories piece of the mark.
    Memories,
    /// The scratch piece of the mark.
    Scratch,
}

/// One hue's value at each depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shades {
    pub rgb: (u8, u8, u8),
    pub ansi256: u8,
    /// The SGR foreground code of the 16-colour fallback.
    pub sgr16: u8,
}

impl Hue {
    pub fn shades(self) -> Shades {
        let (rgb, ansi256, sgr16) = match self {
            Hue::Carnelian => ((217, 95, 45), 166, 33),
            Hue::Moss => ((135, 147, 117), 101, 32),
            Hue::Memories => ((163, 156, 144), 248, 37),
            Hue::Scratch => ((110, 103, 93), 242, 90),
        };
        Shades {
            rgb,
            ansi256,
            sgr16,
        }
    }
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
    /// The terminal can show the mark: not `TERM=dumb`, and a UTF-8 locale.
    /// Never sent: only the client draws, and a daemon from an earlier build rejects
    /// fields it does not know.
    #[serde(default, skip_serializing)]
    glyphs: bool,
    /// `TERM=dumb`. Never sent, as above.
    #[serde(default, skip_serializing)]
    dumb: bool,
}

impl Caps {
    /// Styling off everywhere (tests, MCP).
    pub const OFF: Caps = Caps {
        stdout_tty: false,
        stderr_tty: false,
        suppressed: true,
        depth: Depth::Ansi16,
        glyphs: false,
        dumb: true,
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
        let dumb = term == "dumb";
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .find_map(|key| env(key).filter(|v| !v.is_empty()))
            .unwrap_or_default()
            .to_ascii_lowercase();
        Caps {
            stdout_tty,
            stderr_tty,
            suppressed: no_color || dumb,
            depth,
            glyphs: !dumb && (locale.contains("utf-8") || locale.contains("utf8")),
            dumb,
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

    /// Whether a person is reading stdout: a terminal that is not dumb, with no machine flag.
    /// `NO_COLOR` does not change this; it only removes the colour from [`Caps::stdout`].
    pub fn reader(&self, json: bool, quiet: bool) -> bool {
        self.stdout_tty && !self.dumb && !json && !quiet
    }

    /// The style to draw the mark in on stdout, or `None` where the mark must not appear.
    pub fn mark(&self, json: bool, quiet: bool) -> Option<Style> {
        (self.glyphs && self.reader(json, quiet)).then(|| self.stdout(json, quiet))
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

/// How your own identity reads in a styled row.
pub const YOU: &str = "you";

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

    /// The SGR parameters of a hue at the detected depth.
    fn code(&self, hue: Hue) -> String {
        let shades = hue.shades();
        match self.depth {
            Depth::Truecolor => {
                let (r, g, b) = shades.rgb;
                format!("38;2;{r};{g};{b}")
            }
            Depth::Ansi256 => format!("38;5;{}", shades.ansi256),
            Depth::Ansi16 => shades.sgr16.to_string(),
        }
    }

    /// Text in one hue.
    pub fn paint(&self, hue: Hue, text: &str) -> String {
        self.wrap(&self.code(hue), text)
    }

    /// The accent: something needs you.
    pub fn carnelian(&self, text: &str) -> String {
        self.paint(Hue::Carnelian, text)
    }

    /// Your own identity in a row: bold moss.
    pub fn you(&self) -> String {
        self.wrap(&format!("1;{}", self.code(Hue::Moss)), YOU)
    }

    /// Unstyled text, for symmetry at call sites.
    pub fn plain(&self, text: &str) -> String {
        text.to_string()
    }

    /// Pad a tab-separated row set into aligned columns. Column 0 and `-` cells are dim, the
    /// columns in `bold_cols` hold actors: bold, and `you` in moss where the cell is `me`. The
    /// last column is never padded. Disabled: rows are returned untouched, tabs included.
    pub fn table(&self, lines: &[String], bold_cols: &[usize], me: Option<&str>) -> Vec<String> {
        if !self.enabled {
            return lines.to_vec();
        }
        let mine = |i: usize, cell: &str| bold_cols.contains(&i) && me == Some(cell);
        let cells: Vec<Vec<&str>> = lines
            .iter()
            .map(|l| {
                l.split('\t')
                    .enumerate()
                    .map(|(i, cell)| if mine(i, cell) { YOU } else { cell })
                    .collect()
            })
            .collect();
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
            .zip(lines)
            .map(|(row, line)| {
                let raw: Vec<&str> = line.split('\t').collect();
                let last = row.len().saturating_sub(1);
                let mut out = String::new();
                for (i, cell) in row.iter().enumerate() {
                    let styled = if i == 0 || *cell == "-" {
                        self.dim(cell)
                    } else if raw.get(i).is_some_and(|value| mine(i, value)) {
                        self.you()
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
    fn the_mark_needs_a_reader_and_utf8_and_keeps_no_color_plain() {
        let utf8 = [("TERM", "xterm"), ("LANG", "en_US.UTF-8")];
        let on = Caps::from_parts(env(&utf8), true, true);
        assert!(on.mark(false, false).is_some_and(|s| s.enabled));
        assert!(on.mark(true, false).is_none(), "--json");
        assert!(on.mark(false, true).is_none(), "--quiet");
        assert!(Caps::from_parts(env(&utf8), false, true)
            .mark(false, false)
            .is_none());
        let none: [&[(&str, &str)]; 4] = [
            &[("TERM", "dumb"), ("LANG", "en_US.UTF-8")],
            &[("TERM", "xterm")],
            &[("TERM", "xterm"), ("LANG", "C")],
            &[("TERM", "xterm"), ("LC_ALL", "POSIX"), ("LANG", "C.UTF-8")],
        ];
        for pairs in none {
            assert!(
                Caps::from_parts(env(pairs), true, true)
                    .mark(false, false)
                    .is_none(),
                "{pairs:?}"
            );
        }
        let plain = [("TERM", "xterm"), ("LC_CTYPE", "utf8"), ("NO_COLOR", "1")];
        let no_color = Caps::from_parts(env(&plain), true, true);
        assert!(no_color.mark(false, false).is_some_and(|s| !s.enabled));
        assert!(Caps::OFF.mark(false, false).is_none());
    }

    #[test]
    fn your_own_identity_reads_as_you_in_bold_moss() {
        let lines = vec![
            "t-1\tclaimed\tada\t-\t-\tada".to_string(),
            "t-2\tclaimed\tops-agent\t-\t-\tTwo".to_string(),
        ];
        let style = Style {
            enabled: true,
            depth: Depth::Ansi16,
        };
        let rows = style.table(&lines, &[2], Some("ada"));
        assert!(rows[0].contains("\x1b[1;32myou\x1b[0m        "), "{rows:?}");
        assert!(rows[0].ends_with("  ada"), "the title is untouched");
        assert!(rows[1].contains("\x1b[1mops-agent\x1b[0m"), "{rows:?}");
        assert_eq!(Style::PLAIN.table(&lines, &[2], Some("ada")), lines);
    }

    #[test]
    fn the_wire_form_an_older_daemon_reads_is_unchanged() {
        let env = env(&[("TERM", "xterm"), ("LANG", "en_US.UTF-8")]);
        let wire = serde_json::to_value(Caps::from_parts(env, true, true)).unwrap();
        let keys: Vec<&str> = wire
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["stdout_tty", "stderr_tty", "suppressed", "depth"]);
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
        assert_eq!(style.carnelian("x"), "\x1b[38;2;217;95;45mx\x1b[0m");
        assert_eq!(
            style.paint(Hue::Moss, "x"),
            "\x1b[38;2;135;147;117mx\x1b[0m"
        );
        style.depth = Depth::Ansi256;
        assert_eq!(style.carnelian("x"), "\x1b[38;5;166mx\x1b[0m");
        assert_eq!(style.paint(Hue::Moss, "x"), "\x1b[38;5;101mx\x1b[0m");
        style.depth = Depth::Ansi16;
        assert_eq!(style.carnelian("x"), "\x1b[33mx\x1b[0m");
        assert_eq!(style.paint(Hue::Moss, "x"), "\x1b[32mx\x1b[0m");
        assert_eq!(style.plain("x"), "x");
        assert_eq!(Style::PLAIN.bold("x"), "x");
    }

    #[test]
    fn table_pads_and_dims_when_enabled_only() {
        let lines = vec![
            "t-1\topen\tbob\t-\tTitle one".to_string(),
            "t-22\tdone\t-\t2026-01-01\tTwo".to_string(),
        ];
        assert_eq!(Style::PLAIN.table(&lines, &[2], Some("bob")), lines);
        let style = Style {
            enabled: true,
            depth: Depth::Ansi16,
        };
        let rows = style.table(&lines, &[2], None);
        assert_eq!(
            rows[0],
            "\x1b[2mt-1\x1b[0m   open  \x1b[1mbob\x1b[0m  \x1b[2m-\x1b[0m           Title one"
        );
        assert!(!rows[0].contains('\t'));
        assert!(rows[1].contains("\x1b[2m-\x1b[0m    2026-01-01  Two"));
    }
}
