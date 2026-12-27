//! Numbers and text in a fixed width.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Shown for every value that is not known.
pub const MISSING: &str = "n/a";

/// Bytes in at most five characters: `17B`, `9.8M`, `512G`.
pub fn bytes(value: f64) -> String {
    const UNITS: [&str; 6] = ["B", "K", "M", "G", "T", "P"];
    let mut value = value.max(0.0);
    let mut unit = 0;
    // 999.5 would be rounded to four digits.
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit > 0 && value < 9.95 {
        format!("{value:.1}{}", UNITS[unit])
    } else {
        format!("{value:.0}{}", UNITS[unit])
    }
}

pub fn size(value: u64) -> String {
    bytes(value as f64)
}

pub fn optional<T>(value: Option<T>, format: impl FnOnce(T) -> String) -> String {
    value.map_or_else(|| MISSING.to_owned(), format)
}

/// Right-aligned in four characters: ` 31%`, `100%`, ` n/a`.
pub fn percent(value: Option<f64>) -> String {
    let text = optional(value, |value| format!("{value:.0}%"));
    format!("{text:>4}")
}

/// CPU time as `m:ss`, `h:mm:ss` or `12d 3h`.
pub fn duration(seconds: f64) -> String {
    let all = seconds.max(0.0) as u64;
    let (minutes, seconds) = (all / 60, all % 60);
    let hours = minutes / 60;
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        1..100 => format!("{hours}:{:02}:{seconds:02}", minutes % 60),
        _ => format!("{}d {}h", hours / 24, hours % 24),
    }
}

/// Exactly `width` cells: cut with `…` or filled with spaces.
pub fn fit(text: &str, width: usize) -> String {
    let have = text.width();
    if have <= width {
        return format!("{text}{}", " ".repeat(width - have));
    }
    let mut result = String::new();
    let mut used = 0;
    for c in text.chars() {
        let next = c.width().unwrap_or(0);
        if used + next + 1 > width {
            break;
        }
        used += next;
        result.push(c);
    }
    if width > 0 {
        result.push('…');
        used += 1;
    }
    result.push_str(&" ".repeat(width.saturating_sub(used)));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_never_exceed_five_characters() {
        assert_eq!(bytes(0.0), "0B");
        assert_eq!(bytes(1000.0), "1.0K");
        assert_eq!(bytes(1023.0 * 1024.0), "1.0M");
        assert_eq!(size(12_777_000_000), "12G");
        for power in 0..60 {
            for offset in [-1.0, 0.0, 1.0] {
                let text = bytes(2_f64.powi(power) + offset);
                assert!(text.len() <= 5, "{text}");
            }
        }
    }

    #[test]
    fn missing_is_not_zero() {
        assert_eq!(percent(None), " n/a");
        assert_eq!(percent(Some(0.0)), "  0%");
    }

    #[test]
    fn fit_respects_wide_characters() {
        assert_eq!(fit("abc", 5), "abc  ");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("日本語", 4), "日… ");
        assert_eq!(fit("abc", 0), "");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(75.0), "1:15");
        assert_eq!(duration(3661.0), "1:01:01");
        assert_eq!(duration(400_000.0), "4d 15h");
    }
}
