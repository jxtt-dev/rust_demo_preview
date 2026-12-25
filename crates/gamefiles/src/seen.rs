//! How much the detail levels of a model really differ to the eye.
//!
//! The game notes the distance between a reduced surface and the original one.
//! That says nothing about parts that vanish, such as the wire on a barricade, or
//! about a level that has another picture on it. So every level was drawn next to
//! the original at falling sizes, until both pictures agreed within fixed limits.
//! `data/levels.txt` holds the results: numbers only, one line for each model with
//! the triangles of its levels, and the error of each level after the first one, or
//! `-` for a level that never looks right.
//!
//! The triangles tell whether a line still fits. After a game update that changes
//! a model, or for a new one, a cautious factor on the game's own error counts.

use std::collections::HashMap;
use std::sync::LazyLock;

/// Factor for models that nobody measured. Three of four levels need less.
pub(crate) const UNMEASURED: f64 = 4.0;

const TABLE: &str = include_str!("../data/levels.txt");

struct Row {
    triangles: Vec<usize>,
    errors: Vec<Option<f64>>,
}

fn row(line: &str) -> Option<(&str, Row)> {
    let mut fields = line.split('\t');
    let path = fields.next()?;
    let triangles = fields.next()?.split(',').map(|number| number.parse().ok());
    let errors = fields.next()?.split(',').map(|number| match number {
        "-" => Some(None),
        number => number.parse().ok().map(Some),
    });
    let row = Row {
        triangles: triangles.collect::<Option<_>>()?,
        errors: errors.collect::<Option<_>>()?,
    };
    Some((path, row))
}

static ROWS: LazyLock<HashMap<&'static str, Row>> =
    LazyLock::new(|| TABLE.lines().filter_map(row).collect());

/// Measured errors in metres of every level after the first one, `None` for a level
/// to leave out. No result for a model that is new or differs from the measured one.
pub(crate) fn errors(
    path: &str,
    triangles: impl Iterator<Item = usize>,
) -> Option<&'static [Option<f64>]> {
    let row = ROWS.get(path)?;
    let same = row.triangles.iter().copied().eq(triangles);
    (same && row.errors.len() + 1 == row.triangles.len()).then_some(&row.errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_the_table_is_read() {
        assert!(ROWS.len() > 500);
        assert_eq!(ROWS.len(), TABLE.lines().count());
        for (path, row) in ROWS.iter() {
            assert_eq!(row.errors.len() + 1, row.triangles.len(), "{path}");
        }
    }

    #[test]
    fn a_changed_model_has_no_measured_errors() {
        let (path, row) = ROWS.iter().next().expect("a row");
        let same = || row.triangles.iter().copied();
        assert!(errors(path, same()).is_some());
        assert!(errors(path, same().map(|number| number + 1)).is_none());
        assert!(errors(path, same().skip(1)).is_none());
        assert!(errors("unknown", same()).is_none());
    }
}
