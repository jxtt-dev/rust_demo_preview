//! Cache identity key.
//!
//! The key hashes the header fields as tuple text
//! `(url, level, seed, size, checksum)`, with strings in single quotes (or
//! double quotes when the value holds `'` but not `"`) and missing values as
//! `None`. The quoting, separators, and field order are part of the cache key
//! format: the same header must always produce the same key.

use std::fmt::Write as _;

use sha2::Digest as _;

use crate::demo::Header;

/// One tuple string, single-quoted unless it holds `'` without `"`.
fn tuple_str(value: &str) -> String {
    let use_double = value.contains('\'') && !value.contains('"');
    let quote = if use_double { '"' } else { '\'' };
    let mut out = String::with_capacity(value.len() + 2);
    out.push(quote);
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c < '\u{20}') || c == '\u{7f}' => {
                let code = c as u32;
                write!(out, "\\x{code:02x}").expect("writing to a String cannot fail");
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// One tuple `Option<String>`: `None` or a quoted string.
fn tuple_opt_str(value: Option<&str>) -> String {
    match value {
        None => "None".to_owned(),
        Some(text) => tuple_str(text),
    }
}

/// One tuple `Option<u32>`: `None` or the number text.
fn tuple_opt_u32(value: Option<u32>) -> String {
    match value {
        None => "None".to_owned(),
        Some(number) => itoa::Buffer::new().format(number).to_owned(),
    }
}

/// Identity key: SHA-256 hex of the tuple text.
#[must_use]
pub fn map_key(header: &Header) -> String {
    let text = format!(
        "({}, {}, {}, {}, {})",
        tuple_opt_str(header.level_url.as_deref()),
        tuple_opt_str(header.level.as_deref()),
        tuple_opt_u32(header.level_seed),
        tuple_opt_u32(header.level_size),
        tuple_opt_str(header.checksum.as_deref()),
    );
    let digest = sha2::Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

#[cfg(test)]
mod tests;
