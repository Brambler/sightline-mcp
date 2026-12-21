//! Cleaning text that came from Sightline before it reaches the model.
//!
//! Sightline already cleans player names (research §28.5 T3); the add-on does
//! it again so a newer or buggy Sightline can't put a fake line break or a
//! reordering character into the client's display.

use serde_json::Value;

/// Control characters (C0, C1) and the bidirectional controls U+202A-U+202E,
/// U+2066-U+2069, which can make text display in a different order.
pub fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || ('\u{202a}'..='\u{202e}').contains(&c)
        || ('\u{2066}'..='\u{2069}').contains(&c)
}

/// Replaces unsafe characters with U+FFFD and cuts at `max` characters.
pub fn clean(s: &str, max: usize) -> String {
    s.chars()
        .take(max)
        .map(|c| if is_unsafe_char(c) { '\u{fffd}' } else { c })
        .collect()
}

/// Whether `s` is already clean (used to refuse names the model sends).
pub fn is_clean(s: &str) -> bool {
    !s.chars().any(is_unsafe_char)
}

/// Cleans every string in a JSON value, keys included, without cutting
/// them. Used on replies the add-on passes through without a typed shape
/// (the movie commands).
pub fn clean_value(v: &mut Value) {
    match v {
        Value::String(s) => {
            if !is_clean(s) {
                *s = clean(s, usize::MAX);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(clean_value),
        Value::Object(map) => {
            if map.keys().any(|k| !is_clean(k)) {
                let old = std::mem::take(map);
                for (k, mut v) in old {
                    clean_value(&mut v);
                    map.insert(clean(&k, usize::MAX), v);
                }
            } else {
                map.values_mut().for_each(clean_value);
            }
        }
        _ => {}
    }
}

/// Lowercase hex of exactly `len` digits.
pub fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_controls_and_bidi_and_cuts() {
        assert_eq!(
            clean("a\nb\u{202e}c\u{2067}d\u{85}", 64),
            "a\u{fffd}b\u{fffd}c\u{fffd}d\u{fffd}"
        );
        assert_eq!(clean(&"x".repeat(100), 64).chars().count(), 64);
        assert_eq!(clean("plain name", 64), "plain name");
    }

    #[test]
    fn cleans_nested_json() {
        let mut v = serde_json::json!({"a\n": ["b\u{202a}", {"c": "ok"}], "n": 1});
        clean_value(&mut v);
        assert_eq!(
            v,
            serde_json::json!({"a\u{fffd}": ["b\u{fffd}", {"c": "ok"}], "n": 1})
        );
    }

    #[test]
    fn hex() {
        assert!(is_hex("0a", 2));
        assert!(!is_hex("0A", 2));
        assert!(!is_hex("0a0", 2));
    }
}
