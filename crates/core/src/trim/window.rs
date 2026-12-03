//! Kept time window resolution.

use super::TrimError;

/// Kept time window in milliseconds.
pub(super) struct Window {
    /// First kept time, inclusive.
    pub(super) start: u64,
    /// Last kept time, inclusive.
    pub(super) effective_end: u64,
    /// Duration written to the output header.
    pub(super) new_duration: u64,
    /// Source header duration.
    pub(super) duration: u64,
}

/// Check trim bounds against the recording duration and resolve the kept window.
pub(super) fn resolve_window(
    start_ms: i64,
    end_ms: Option<i64>,
    header_duration_ms: u64,
) -> Result<Window, TrimError> {
    if start_ms < 0 || end_ms.is_some_and(|end| end < 0) {
        return Err(TrimError::BadBounds);
    }
    let start = u64::try_from(start_ms).map_err(|_| TrimError::BadBounds)?;
    let effective_end = match end_ms {
        Some(end) => u64::try_from(end).map_err(|_| TrimError::BadBounds)?,
        None => header_duration_ms,
    };
    if end_ms.is_some() && effective_end > header_duration_ms {
        return Err(TrimError::EndExceedsDuration);
    }
    if start >= effective_end {
        return Err(if end_ms.is_some() {
            TrimError::StartBeforeEnd
        } else {
            TrimError::StartAfterRecording
        });
    }
    if start == 0 && effective_end == header_duration_ms {
        return Err(TrimError::NoCut);
    }
    Ok(Window {
        start,
        effective_end,
        new_duration: effective_end - start,
        duration: header_duration_ms,
    })
}
