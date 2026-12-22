//! Small shared helpers with no dependency on the model or UI layers.

use humansize::{BINARY, DECIMAL, format_size};

/// Formats a byte count either in binary units (IEC: KiB/MiB/GiB) or decimal
/// (SI: KB/MB/GB), per the user's preference.
pub fn format_bytes(size: u64, binary: bool) -> String {
    if binary {
        format_size(size, BINARY)
    } else {
        format_size(size, DECIMAL)
    }
}

/// Formats a count with thousands separators: `1234567` → `1,234,567`.
pub fn format_count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// True if `haystack` contains `needle_lower` case-insensitively; `needle_lower`
/// must already be lowercase. ASCII needles are matched byte-wise without
/// allocating — safe against any UTF-8 haystack, since multi-byte sequences
/// (high bit set) never compare equal to ASCII. Non-ASCII needles fall back to
/// a Unicode lowercase pass (allocates), keeping e.g. Cyrillic search working.
pub fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
    } else {
        haystack.to_lowercase().contains(needle_lower)
    }
}

/// Shortens a long string by replacing the middle with `…`, keeping the head and
/// tail. Operates on `char`s, so it is safe for multi-byte UTF-8 (paths, names).
/// Returns the input unchanged when it already fits in `max` characters.
pub fn truncate_middle(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if s.chars().count() <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(1) / 2;
    let chars: Vec<char> = s.chars().collect();
    let head: String = chars[..keep].iter().collect();
    let tail: String = chars[chars.len() - keep..].iter().collect();
    format!("{head}…{tail}")
}

/// Shortens a string by cutting the end and appending `…` (keeps the start,
/// which for file names is the most identifying part). Char-based, so safe for
/// multi-byte UTF-8. Returns the input unchanged when it already fits.
pub fn truncate_end(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_grouped_by_thousands() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1000), "1,000");
        assert_eq!(format_count(1234567), "1,234,567");
    }

    #[test]
    fn short_string_is_unchanged() {
        assert_eq!(truncate_middle("short", 10), "short");
        assert_eq!(truncate_end("short", 10), "short");
    }

    #[test]
    fn truncate_end_keeps_the_start() {
        let out = truncate_end("abcdefghij", 5);
        assert_eq!(out.chars().count(), 5);
        assert!(out.starts_with("abcd"));
        assert!(out.ends_with('…'));
    }

    #[test]
    fn long_string_is_elided_in_the_middle() {
        let out = truncate_middle("abcdefghijklmnop", 9);
        assert!(out.contains('…'));
        assert!(out.chars().count() <= 9);
        assert!(out.starts_with("abcd"));
        assert!(out.ends_with("mnop"));
    }

    #[test]
    fn handles_multibyte_without_panicking() {
        // Accented chars are multi-byte; truncation must stay on char boundaries.
        let out = truncate_middle("crème_brûlée_à_la_carte_déjà_vu", 11);
        assert!(out.chars().count() <= 11);
    }

    #[test]
    fn zero_budget_yields_empty_not_ellipsis() {
        assert_eq!(truncate_middle("abcdef", 0), "");
        assert_eq!(truncate_end("abcdef", 0), "");
        // A budget of one still fits within it.
        assert_eq!(truncate_middle("abcdef", 1), "…");
    }

    #[test]
    fn contains_ignore_case_matches_ascii_without_alloc_path() {
        assert!(contains_ignore_case("Photo.JPG", "jpg"));
        assert!(contains_ignore_case("README", "readme"));
        assert!(!contains_ignore_case("Photo.JPG", "png"));
        assert!(contains_ignore_case("anything", ""));
        // ASCII needle against a multi-byte haystack: no false positives.
        assert!(!contains_ignore_case("résumé.txt", "resu"));
        assert!(contains_ignore_case("résumé.txt", "txt"));
    }

    #[test]
    fn contains_ignore_case_falls_back_for_unicode_needles() {
        assert!(contains_ignore_case("RÉSUMÉ_2024.docx", "résumé"));
        assert!(!contains_ignore_case("Photo.JPG", "phôto"));
    }
}
