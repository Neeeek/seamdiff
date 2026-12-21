//! Characters that show as nothing but change the text: the viewer makes
//! them visible, and keeps them out of what it hands to herdr.

use std::borrow::Cow;

/// A short name for a character that is invisible on screen but changes the
/// text: bidi controls (Trojan Source), zero-width spaces and joiners, the
/// byte order mark, invisible operators, tag characters, and fillers that
/// pass for blanks.
pub fn invisible_name(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{00AD}' => "SHY",
        '\u{034F}' => "CGJ",
        '\u{061C}' => "ALM",
        '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' => "FILL",
        '\u{17B4}' | '\u{17B5}' => "KIV",
        '\u{180B}'..='\u{180D}' | '\u{180F}' => "FVS",
        '\u{180E}' => "MVS",
        '\u{200B}' => "ZWSP",
        '\u{200C}' => "ZWNJ",
        '\u{200D}' => "ZWJ",
        '\u{200E}' => "LRM",
        '\u{200F}' => "RLM",
        '\u{202A}' => "LRE",
        '\u{202B}' => "RLE",
        '\u{202C}' => "PDF",
        '\u{202D}' => "LRO",
        '\u{202E}' => "RLO",
        '\u{2060}' => "WJ",
        '\u{2061}'..='\u{2064}' => "INV",
        '\u{2065}' | '\u{FFF0}'..='\u{FFF8}' | '\u{E0080}'..='\u{E00FF}' => "NUL",
        '\u{E01F0}'..='\u{E0FFF}' => "NUL",
        '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' => "FMT",
        '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}' => "VS",
        '\u{2066}' => "LRI",
        '\u{2067}' => "RLI",
        '\u{2068}' => "FSI",
        '\u{2069}' => "PDI",
        '\u{206A}'..='\u{206F}' => "FMT",
        '\u{FEFF}' => "BOM",
        '\u{FFF9}'..='\u{FFFB}' => "ANN",
        '\u{E0000}'..='\u{E007F}' => "TAG",
        _ => return None,
    })
}

/// Joiners and variation selectors are part of the writing in emoji, CJK
/// and scripts such as Persian or Mongolian; after an ASCII character they
/// have no business.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}' | '\u{034F}') || is_selector(c)
}

fn is_selector(c: char) -> bool {
    matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}' | '\u{180B}'..='\u{180D}' | '\u{180F}')
}

/// Whether a grapheme hides a character a reviewer should see: one of
/// those above where the writing has no use for it, or more than one
/// variation selector in a row, which no writing needs.
pub fn hides_something(g: &str) -> bool {
    let mut chars = g.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if invisible_name(first).is_some() {
        return true;
    }
    // A keycap emoji: 1, # or * with U+FE0F and U+20E3.
    if first.is_ascii() && g[1..] == *"\u{FE0F}\u{20E3}" {
        return false;
    }
    let ascii = first.is_ascii();
    let mut last_selector = false;
    chars.any(|c| {
        let selector = is_selector(c);
        let twice = selector && last_selector;
        last_selector = selector;
        twice || invisible_name(c).is_some() && (ascii || !is_joiner(c))
    })
}

/// File names are bytes: those that are not UTF-8 travel through the
/// viewer as characters of their own, at the very end of Unicode's private
/// use area, and go back to bytes on their way to git or the disk.
const RAW_BASE: u32 = 0x10FF00;

/// A name's bytes as text, nothing lost (see `RAW_BASE`).
pub fn decode_name(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        out.push_str(chunk.valid());
        for &b in chunk.invalid() {
            out.push(char::from_u32(RAW_BASE + u32::from(b)).unwrap_or('\u{FFFD}'));
        }
    }
    out
}

/// The bytes a name decoded by `decode_name` came from.
pub fn name_bytes(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        match raw_byte(c) {
            Some(b) => out.push(b),
            None => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    out
}

/// The byte a character of `decode_name` stands for.
fn raw_byte(c: char) -> Option<u8> {
    (c as u32)
        .checked_sub(RAW_BASE)
        .and_then(|b| u8::try_from(b).ok())
}

/// For display: control characters become `·`, invisible ones `⟨NAME⟩`.
pub fn reveal(s: &str) -> Cow<'_, str> {
    if !s
        .chars()
        .any(|c| c.is_control() || invisible_name(c).is_some() || raw_byte(c).is_some())
    {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if let Some(b) = raw_byte(c) {
            out.push_str(&format!("\\x{b:02X}"));
        } else if c.is_control() {
            out.push('·');
        } else if let Some(name) = invisible_name(c) {
            out.push('⟨');
            out.push_str(name);
            out.push('⟩');
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// For text handed to herdr (tab labels, notifications): no control or
/// invisible characters at all.
pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|&c| invisible_name(c).is_none() && raw_byte(c).is_none())
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters() {
        assert!(hides_something("\u{202E}"));
        assert!(hides_something("\u{200B}"));
        assert!(hides_something("n\u{200D}"));
        // A family emoji is held together by joiners: nothing hidden.
        assert!(!hides_something("👨\u{200D}👩\u{200D}👧"));
        assert!(!hides_something("é"));
        // Variation selectors: after ASCII, or two in a row, they hide
        // something; an emoji's or a keycap's own are fine.
        assert!(hides_something("n\u{FE01}"));
        assert!(hides_something("\u{FE0F}"));
        assert!(hides_something("漢\u{E0100}\u{E0101}"));
        assert!(!hides_something("❤\u{FE0F}"));
        assert!(!hides_something("漢\u{E0100}"));
        assert!(!hides_something("1\u{FE0F}\u{20E3}"));
        assert!(hides_something("\u{1D173}"));
        assert!(!hides_something("a"));
    }

    #[test]
    fn reveal_and_clean() {
        assert_eq!(reveal("plain"), "plain");
        assert_eq!(reveal("a\u{200B}b\u{1b}c"), "a⟨ZWSP⟩b·c");
        assert_eq!(clean("Diff | x\u{1b}]0;t\u{7}\u{202E}y"), "Diff | x ]0;t y");
    }

    #[test]
    fn names_that_are_not_utf8() {
        let bytes = b"caf\xe9/na\xffme.txt";
        let name = decode_name(bytes);
        assert_eq!(name_bytes(&name), bytes);
        assert_eq!(reveal(&name), "caf\\xE9/na\\xFFme.txt");
        assert_eq!(decode_name("plain é".as_bytes()), "plain é");
    }
}
