//! Positions: LSP counts columns in UTF-16 code units, the compiler and our ranges in characters.

use tower_lsp::lsp_types::{Position, Range};

/// The byte offset of each line's start.
pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        LineIndex { starts }
    }

    pub fn line_of(&self, offset: usize) -> usize {
        match self.starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i - 1,
        }
    }

    pub fn position(&self, text: &str, offset: usize) -> Position {
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = self.line_of(offset);
        let start = self.starts[line];
        let col: usize = text[start..offset].chars().map(|c| c.len_utf16()).sum();
        Position::new(line as u32, col as u32)
    }

    pub fn range(&self, text: &str, start: usize, end: usize) -> Range {
        Range::new(self.position(text, start), self.position(text, end))
    }

    pub fn offset(&self, text: &str, pos: Position) -> usize {
        let Some(&start) = self.starts.get(pos.line as usize) else { return text.len() };
        let line_end = self.starts.get(pos.line as usize + 1).copied().unwrap_or(text.len());
        let mut units = 0u32;
        for (i, c) in text[start..line_end].char_indices() {
            if units >= pos.character {
                return start + i;
            }
            units += c.len_utf16() as u32;
        }
        line_end
    }
}

/// A character column on a line, in UTF-16 units.
pub fn char_to_utf16(line: &str, col: u32) -> u32 {
    line.chars().take(col as usize).map(|c| c.len_utf16() as u32).sum::<u32>()
        + col.saturating_sub(line.chars().count() as u32)
}

/// The identifier around a byte offset.
pub fn word_at(text: &str, offset: usize) -> Option<(usize, usize, &str)> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let offset = offset.min(text.len());
    let start = text[..offset].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map(|(i, _)| i).unwrap_or(offset);
    let end = text[offset..].char_indices().find(|(_, c)| !is_word(*c)).map(|(i, _)| offset + i).unwrap_or(text.len());
    if start == end {
        return None;
    }
    Some((start, end, &text[start..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_round_trip() {
        let text = "ab\n  ensures { x ≡ 𝓁 } y\n";
        let idx = LineIndex::new(text);
        let y = text.find(" y").unwrap() + 1;
        let pos = idx.position(text, y);
        assert_eq!(pos, Position::new(1, 21));
        assert_eq!(idx.offset(text, pos), y);
        assert_eq!(char_to_utf16("x ≡ 𝓁 z", 6), 7);
    }

    #[test]
    fn words() {
        assert_eq!(word_at("let x = search(a)", 10).map(|w| w.2), Some("search"));
        assert_eq!(word_at("a + b", 2), None);
    }
}
