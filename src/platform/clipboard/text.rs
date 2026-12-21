//! Shared pure text helpers for clipboard backends.
//!
//! Windows conventions use CRLF and NUL-terminated UTF-16, while the sync
//! engine and the phone bridge speak LF-terminated UTF-8.

/// Convert incoming Windows CRLF line endings to the internal LF form.
pub fn normalize_crlf_to_lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Convert internal LF line endings to CRLF for the Windows clipboard.
/// Existing CRLF pairs are preserved, so the function is idempotent.
pub fn normalize_lf_to_crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                out.push('\r');
                if chars.peek() == Some(&'\n') {
                    out.push('\n');
                    chars.next();
                }
            }
            '\n' => out.push_str("\r\n"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(any(target_os = "windows", test))]
pub fn encode_utf16_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(any(target_os = "windows", test))]
pub fn decode_utf16_nul(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crlf_to_lf_handles_mixed_endings() {
        assert_eq!(normalize_crlf_to_lf("a\r\nb\nc\rd"), "a\nb\nc\rd");
        assert_eq!(normalize_crlf_to_lf("a\r\nb"), "a\nb");
    }

    #[test]
    fn lf_to_crlf_is_idempotent_and_keeps_lone_cr() {
        let once = normalize_lf_to_crlf("a\nb\n");
        assert_eq!(once, "a\r\nb\r\n");
        assert_eq!(normalize_lf_to_crlf(&once), once);
        assert_eq!(normalize_lf_to_crlf("a\rb"), "a\rb");
        assert_eq!(normalize_lf_to_crlf("a\r\nb\nc"), "a\r\nb\r\nc");
    }

    #[test]
    fn round_trip_through_windows_line_endings() {
        let original = "第一行\nsecond line\n\n😀 emoji";
        let crlf = normalize_lf_to_crlf(original);
        assert_eq!(normalize_crlf_to_lf(&crlf), original);
    }

    #[test]
    fn utf16_round_trip_covers_emoji_and_nul_terminator() {
        let original = "中文 mixed 😀\nline two";
        let units = encode_utf16_nul(original);
        assert_eq!(*units.last().unwrap(), 0);
        assert_eq!(decode_utf16_nul(&units), original);
    }

    #[test]
    fn decode_utf16_stops_at_first_nul_and_tolerates_missing_one() {
        assert_eq!(decode_utf16_nul(&[0x4f60, 0x597d, 0, 0x41]), "你好");
        assert_eq!(decode_utf16_nul(&[0x41, 0x42]), "AB");
        assert_eq!(decode_utf16_nul(&[]), "");
    }
}
