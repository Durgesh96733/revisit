//! Hidden characters (Phase 7 review).
//!
//! Control characters were already refused in names. Unicode also has
//! invisible "format" characters: zero-width spaces, text-direction
//! overrides, BOMs and similar. With them, "Tea" and "Te\u{200B}a" look the
//! same at the counter but count as two items, and a direction override can
//! make a name display as something else. They are refused wherever a person
//! types a name or note. Zero-width (non-)joiners are allowed because Indian
//! scripts use them, but are ignored when names are compared.

/// True for characters that must never be stored in user-entered text.
pub fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0x00AD              // soft hyphen
            | 0x034F            // combining grapheme joiner
            | 0x061C            // Arabic letter mark
            | 0x115F | 0x1160 | 0x3164 | 0xFFA0 // Hangul fillers (blank-looking)
            | 0x17B4 | 0x17B5
            | 0x180B..=0x180F
            | 0x200B            // zero-width space
            | 0x200E | 0x200F   // direction marks
            | 0x2028 | 0x2029   // line/paragraph separators
            | 0x202A..=0x202E   // direction embeddings/overrides
            | 0x2060..=0x206F   // word joiner, invisible operators, isolates
            | 0xFEFF            // BOM / zero-width no-break space
            | 0xFFF9..=0xFFFB
            | 0xE0000..=0xE007F // tag characters
        )
}

/// The same text with joiners and emoji variation selectors removed, for
/// "is this the same name?" checks.
pub fn compare_key(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c as u32, 0x200C | 0x200D | 0xFE00..=0xFE0F))
        .collect::<String>()
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invisible_characters_are_caught_but_indian_scripts_are_fine() {
        for s in [
            "Te\u{200B}a",
            "Ravi\u{202E}",
            "\u{FEFF}Tea",
            "A\u{2066}B",
            "x\u{00AD}y",
            "a\u{E0041}",
        ] {
            assert!(s.chars().any(hidden), "{s:?}");
        }
        for s in ["क्ष", "ദ്‍", "शक्‍ति", "Café ☕", "❤️ Bakery", "Ñandú", "आशा"]
        {
            assert!(!s.chars().any(hidden), "{s:?}");
        }
        assert_eq!(compare_key("शक्‍ति"), compare_key("शक्ति"));
        assert_eq!(compare_key("TEA"), "tea");
    }
}
