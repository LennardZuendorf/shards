//! The Shards mark in quarter-block characters (spec: flows/cli/product-cli-tty-styling.md).
//! Foreground colours only. Where it may appear is decided by [`crate::style::Caps::mark`].

use crate::style::{Hue, Style};

/// One of the mark's four pieces, or the space between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Gap,
    /// Top left, in the terminal's own colour so the mark works on light and dark.
    Notes,
    /// Top right.
    Tasks,
    /// Bottom right.
    Memories,
    /// Bottom left.
    Scratch,
}

impl Piece {
    /// The hue of this piece; `None` is the terminal's foreground.
    pub fn hue(self) -> Option<Hue> {
        match self {
            Piece::Tasks => Some(Hue::Carnelian),
            Piece::Memories => Some(Hue::Memories),
            Piece::Scratch => Some(Hue::Scratch),
            Piece::Gap | Piece::Notes => None,
        }
    }
}

/// One row: runs of characters, each belonging to one piece.
pub type Row = &'static [(Piece, &'static str)];

use Piece::{Gap as G, Memories as M, Notes as N, Scratch as S, Tasks as T};

/// 12 by 6: `shards init`, the first time.
pub const LARGE: &[Row] = &[
    &[(N, "▟██████"), (G, " "), (T, "▐█▄"), (G, " ")],
    &[(N, "██████▛"), (G, " "), (T, "▝▜██")],
    &[(N, "█████▛"), (G, " "), (M, "▗▄▖"), (G, " "), (T, "▀")],
    &[(N, "█▛▀▀▘"), (G, " "), (M, "▗████▄")],
    &[(S, "▗▄▄▄█▖"), (G, " "), (M, "▜████")],
    &[(S, "▜█████▖"), (M, "▝███▛")],
];

/// 8 by 4: `shards` with no command.
pub const MEDIUM: &[Row] = &[
    &[(N, "▟███▌"), (T, "▐█▄")],
    &[(N, "███▛"), (G, " "), (M, "▄"), (T, "▝▀")],
    &[(N, "▀▀▘"), (G, " "), (M, "▐██▙")],
    &[(S, "▜██▙"), (G, " "), (M, "▜█▛")],
];

/// 6 by 3: the dashboard header.
pub const SMALL: &[Row] = &[
    &[(N, "███▌"), (T, "▐▙")],
    &[(N, "█▛▀"), (M, "▗▙▄")],
    &[(S, "▄█▙"), (M, "▝██")],
];

/// The rows as printable lines, every one the full width of its size.
pub fn lines(size: &[Row], style: Style) -> Vec<String> {
    size.iter()
        .map(|row| {
            row.iter()
                .map(|(piece, text)| match piece.hue() {
                    Some(hue) => style.paint(hue, text),
                    None => (*text).to_string(),
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::style::Depth;

    fn plain(size: &[Row]) -> Vec<String> {
        lines(size, Style::PLAIN)
    }

    #[test]
    fn the_three_sizes_are_the_designed_characters() {
        let large = [
            "▟██████ ▐█▄ ",
            "██████▛ ▝▜██",
            "█████▛ ▗▄▖ ▀",
            "█▛▀▀▘ ▗████▄",
            "▗▄▄▄█▖ ▜████",
            "▜█████▖▝███▛",
        ];
        let medium = ["▟███▌▐█▄", "███▛ ▄▝▀", "▀▀▘ ▐██▙", "▜██▙ ▜█▛"];
        let small = ["███▌▐▙", "█▛▀▗▙▄", "▄█▙▝██"];
        assert_eq!(plain(LARGE), large);
        assert_eq!(plain(MEDIUM), medium);
        assert_eq!(plain(SMALL), small);
        for (size, width) in [(LARGE, 12), (MEDIUM, 8), (SMALL, 6)] {
            assert!(plain(size).iter().all(|l| l.chars().count() == width));
        }
    }

    #[test]
    fn pieces_take_their_hues_and_notes_keeps_the_foreground() {
        let style = Style {
            enabled: true,
            depth: Depth::Ansi256,
        };
        let drawn = lines(MEDIUM, style).join("\n");
        assert!(drawn.starts_with("▟███▌\x1b[38;5;166m▐█▄"), "{drawn:?}");
        for code in ["38;5;166", "38;5;248", "38;5;242"] {
            assert!(drawn.contains(code), "{code}");
        }
        assert!(!drawn.contains("\x1b[4"), "no background");
    }
}
