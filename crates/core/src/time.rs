//! Parsing and formatting of decimal second values.
//!
//! The CLI and the launcher accept the same timestamp syntax. This module is
//! the only place that defines it.

/// Largest accepted time text length in bytes.
const MAX_TIME_TEXT_BYTES: usize = 64;

/// Message for text that is not a nonnegative decimal number of seconds.
const FORMAT_MESSAGE: &str = "time must be finite nonnegative decimal seconds";

/// Message for a fraction below one millisecond that is not zero.
const WHOLE_MILLISECONDS_MESSAGE: &str = "time must resolve to whole milliseconds";

/// Message for a value that does not fit in `u64` milliseconds.
const TOO_LARGE_MESSAGE: &str = "time must fit in u64 milliseconds";

/// Parse nonnegative decimal seconds into exact whole milliseconds.
///
/// The whole part is required. The fraction part is optional and accepts more
/// than three digits only when every extra digit is zero, so no value rounds.
///
/// # Errors
///
/// Returns a message when the text is empty, is longer than 64 bytes, holds a
/// character other than an ASCII digit or one decimal point, overflows `u64`
/// milliseconds, or does not resolve to whole milliseconds.
pub fn parse_seconds(text: &str) -> Result<u64, String> {
    if text.is_empty() || text.len() > MAX_TIME_TEXT_BYTES {
        return Err(FORMAT_MESSAGE.to_owned());
    }
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    if whole.is_empty() || !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(FORMAT_MESSAGE.to_owned());
    }
    let fraction_ms = match fraction {
        None => 0,
        Some(fraction) => fraction_milliseconds(fraction)?,
    };
    // The whole part holds only ASCII digits, so a parse failure means overflow.
    let whole_ms = whole
        .parse::<u64>()
        .map_err(|_| TOO_LARGE_MESSAGE.to_owned())?;
    whole_ms
        .checked_mul(1000)
        .and_then(|value| value.checked_add(fraction_ms))
        .ok_or_else(|| TOO_LARGE_MESSAGE.to_owned())
}

/// Milliseconds held by the fraction digits, which need at most three.
fn fraction_milliseconds(fraction: &str) -> Result<u64, String> {
    if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(FORMAT_MESSAGE.to_owned());
    }
    if fraction.len() > 3 && fraction.bytes().skip(3).any(|byte| byte != b'0') {
        return Err(WHOLE_MILLISECONDS_MESSAGE.to_owned());
    }
    let digits = &fraction[..fraction.len().min(3)];
    let value = digits
        .parse::<u64>()
        .map_err(|_| FORMAT_MESSAGE.to_owned())?;
    let scale = 10_u64.pow(3 - u32::try_from(digits.len()).expect("three digits fit in u32"));
    Ok(value * scale)
}

/// Format a millisecond timestamp as seconds without trailing zeros.
///
/// The CLI, the launcher, and trim default file names use this label.
#[must_use]
pub fn format_seconds_label(ms: u64) -> String {
    if ms.is_multiple_of(1000) {
        return (ms / 1000).to_string();
    }
    let secs = ms / 1000;
    let rem = ms % 1000;
    let frac = format!("{rem:03}").trim_end_matches('0').to_owned();
    format!("{secs}.{frac}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_seconds_to_milliseconds() {
        for (text, want) in [
            ("0", 0),
            ("7", 7_000),
            ("1.5", 1_500),
            ("1.5000", 1_500),
            ("0.001", 1),
        ] {
            assert_eq!(parse_seconds(text).expect("time parses"), want, "{text}");
        }
        for text in ["", "-1", "abc", "1.", "1.2.3"] {
            assert_eq!(
                parse_seconds(text),
                Err(FORMAT_MESSAGE.to_owned()),
                "{text}"
            );
        }
        assert_eq!(
            parse_seconds("1.0001"),
            Err(WHOLE_MILLISECONDS_MESSAGE.to_owned())
        );
        assert_eq!(
            parse_seconds(&"1".repeat(MAX_TIME_TEXT_BYTES + 1)),
            Err(FORMAT_MESSAGE.to_owned())
        );
        assert_eq!(
            parse_seconds("18446744073709552"),
            Err(TOO_LARGE_MESSAGE.to_owned()),
            "millisecond overflow"
        );
        assert_eq!(
            parse_seconds("18446744073709551616"),
            Err(TOO_LARGE_MESSAGE.to_owned()),
            "whole part above u64::MAX"
        );
    }

    #[test]
    fn formats_seconds_without_trailing_zeros() {
        for (milliseconds, want) in [
            (0, "0"),
            (1, "0.001"),
            (1_500, "1.5"),
            (2_000, "2"),
            (2_700_000, "2700"),
        ] {
            assert_eq!(format_seconds_label(milliseconds), want, "{milliseconds}");
        }
    }
}
