//! ISO 10303-21 string decoding.
//!
//! Part 21 escapes anything outside the base character set, and the parser was passing those
//! escapes through untouched. A Voron 0.2 assembly carries **256 instances** of a part labelled
//! `QFN40_\X\D2\X\FD\X\BD\X\C5` — the tail is `引脚`, "pin". Left encoded it is noise: no lexicon
//! matches it, no manual reference matches it, and it fills a BOM's check list with the same
//! unreadable string 256 times.
//!
//! # The directives
//!
//! | form | meaning |
//! |---|---|
//! | `\X\HH` | one octet, ISO 8859-1 by the standard |
//! | `\X2\HHHH…\X0\` | UTF-16BE code units |
//! | `\X4\HHHHHHHH…\X0\` | UTF-32BE code points |
//! | `\S\c` | `c` with the high bit set |
//! | `\N\`, `\T\` | newline, tab |
//! | `\P?\` | switch the page `\S\` refers to — parsed and skipped |
//!
//! # Where the standard is not what exporters do
//!
//! `\X\` is defined as ISO 8859-1, one octet at a time. Chinese CAD emits **GBK** bytes through it
//! anyway — `\X\D2\X\FD` is one GBK character, not two Latin-1 ones — and decoding that as Latin-1
//! gives `Òý`, which is conformant and useless.
//!
//! So a *run* of consecutive `\X\` octets is decoded as a unit: UTF-8 first (some exporters do
//! that), then GBK when the bytes look like a double-byte codepage and GBK decodes them without
//! loss, and Latin-1 last, which is the standard's answer and always succeeds. The order is by
//! decreasing certainty, and Latin-1 can only be reached when the others have actually failed.

/// Decode Part-21 escapes. Returns the input unchanged when it contains none.
pub fn decode(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('\\') {
        return std::borrow::Cow::Borrowed(s);
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' {
            out.push(b[i] as char);
            i += 1;
            continue;
        }
        match directive(b, i) {
            Some((text, next)) => {
                out.push_str(&text);
                i = next;
            }
            // Not a directive we know: emit the backslash and move on rather than dropping it.
            None => {
                out.push('\\');
                i += 1;
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

fn directive(b: &[u8], i: usize) -> Option<(String, usize)> {
    let rest = &b[i..];
    if rest.starts_with(br"\N\") {
        return Some(("\n".to_owned(), i + 3));
    }
    if rest.starts_with(br"\T\") {
        return Some(("\t".to_owned(), i + 3));
    }
    // `\S\c` — one character, high bit set.
    if rest.starts_with(br"\S\") && rest.len() > 3 {
        let c = rest[3];
        return Some((char::from(c | 0x80).to_string(), i + 4));
    }
    // `\P?\` — page switch for `\S\`. Recorded nowhere because `\S\` is decoded as Latin-1
    // regardless; skipping it is better than emitting `\PA\` into a label.
    if rest.starts_with(br"\P") && rest.len() > 3 && rest[3] == b'\\' {
        return Some((String::new(), i + 4));
    }
    if rest.starts_with(br"\X2\") {
        return wide(b, i + 4, 4);
    }
    if rest.starts_with(br"\X4\") {
        return wide(b, i + 4, 8);
    }
    if rest.starts_with(br"\X\") {
        // Consume the whole RUN of `\X\HH`, then decode it as one byte string.
        let mut bytes = Vec::new();
        let mut j = i;
        while b[j..].starts_with(br"\X\") {
            let Some(v) = hex(b, j + 3, 2) else { break };
            bytes.push(v as u8);
            j += 5;
        }
        if bytes.is_empty() {
            return None;
        }
        return Some((octets(&bytes), j));
    }
    None
}

/// `\X2\`/`\X4\` payload: hex groups until `\X0\`.
fn wide(b: &[u8], mut i: usize, width: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut pending_high: Option<u16> = None;
    loop {
        if b[i..].starts_with(br"\X0\") {
            return Some((out, i + 4));
        }
        let v = hex(b, i, width)?;
        i += width;
        if width == 8 {
            out.push(char::from_u32(v)?);
            continue;
        }
        // UTF-16: surrogate pairs span two groups.
        let u = v as u16;
        match pending_high.take() {
            Some(hi) => {
                let c = 0x10000 + ((hi as u32 - 0xD800) << 10) + (u as u32 - 0xDC00);
                out.push(char::from_u32(c)?);
            }
            None if (0xD800..0xDC00).contains(&u) => pending_high = Some(u),
            None => out.push(char::from_u32(u as u32)?),
        }
        if i >= b.len() {
            // Unterminated. Keep what was decoded rather than discarding the label.
            return Some((out, i));
        }
    }
}

fn hex(b: &[u8], i: usize, n: usize) -> Option<u32> {
    if i + n > b.len() {
        return None;
    }
    std::str::from_utf8(&b[i..i + n])
        .ok()
        .and_then(|s| u32::from_str_radix(s, 16).ok())
}

/// Decode a run of `\X\` octets. See the module note on why this is not simply Latin-1.
fn octets(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_owned();
    }
    // Double-byte codepage shape: every octet high, an even number of them.
    if bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes.iter().all(|c| *c >= 0x80) {
        let (s, _, bad) = encoding_rs::GBK.decode(bytes);
        if !bad {
            return s.into_owned();
        }
    }
    bytes.iter().map(|c| *c as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_string_with_no_escapes_is_untouched_and_not_reallocated() {
        assert!(matches!(decode("M3x8 SHCS"), std::borrow::Cow::Borrowed(_)));
        assert_eq!(decode("M3x8 SHCS"), "M3x8 SHCS");
    }

    #[test]
    fn the_label_that_appeared_256_times_decodes() {
        // Verbatim from the Voron 0.2 assembly. GBK through `\X\`, which the standard says is
        // Latin-1 and Chinese CAD emits anyway.
        assert_eq!(decode(r"QFN40_\X\D2\X\FD\X\BD\X\C5"), "QFN40_引脚");
    }

    #[test]
    fn utf16_pages_decode_including_astral_characters() {
        assert_eq!(decode(r"\X2\00E9\X0\"), "é");
        assert_eq!(decode(r"caf\X2\00E9\X0\ mount"), "café mount");
        // A surrogate pair spans two groups and must not become two replacement characters.
        assert_eq!(decode(r"\X2\D83DDE00\X0\"), "😀");
    }

    #[test]
    fn a_latin1_run_falls_back_rather_than_failing() {
        // 0xFC alone is not valid UTF-8, is an odd-length run, and is `ü` in Latin-1 — the
        // standard's own answer, reached only after the others decline.
        assert_eq!(decode(r"H\X\FCbner"), "Hübner");
    }

    #[test]
    fn an_unknown_backslash_is_kept_rather_than_swallowed() {
        // A label is evidence. Dropping characters that are not understood makes it silently wrong.
        assert_eq!(decode(r"a\Qb"), r"a\Qb");
        // Lowercase `\t` is NOT the `\T\` directive, so it stays literal. Only the exact forms
        // are directives; anything else is a backslash somebody put in a name.
        assert_eq!(decode(r"path\to\thing"), r"path\to\thing");
    }

    #[test]
    fn tabs_and_newlines_decode() {
        assert_eq!(decode(r"a\N\b"), "a\nb");
    }
}
