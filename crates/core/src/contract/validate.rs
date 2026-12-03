//! Version-1 contract validation: event, activity, and manifest checks plus JSON limits.
//!
//! Entry points are `validate_event_fields`, `validate_activity_fields`,
//! `validate_manifest`, `validate_entry_path`, and `from_slice_typed`.

mod bounded;
mod event;
mod json;
mod manifest;

pub(crate) use bounded::{JsonReadError, from_slice_typed};
pub(crate) use event::{validate_activity_fields, validate_event_fields};
pub(crate) use json::JsonKind;
#[cfg(test)]
pub(crate) use json::check_json_limits;
pub(crate) use manifest::{validate_entry_path, validate_manifest};

#[cfg(test)]
mod tests;
