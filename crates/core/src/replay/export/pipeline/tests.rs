use super::*;
use crate::contract::{Event, F32};
use crate::decode::{PositionPayload, TickPayload};
use crate::limits::{CHECKPOINT_INTERVAL_MS, MAX_RECORD_BYTES};
use crate::state::CollectSink;
use crate::state::test_helpers::*;

struct ReductionPair {
    full: Normalizer,
    export: Normalizer,
    full_sink: CollectSink,
    export_sink: ExportSink,
}

fn spawned_pair() -> ReductionPair {
    let steam = 9_007_199_254_740_995_u64;
    let header = test_header(31_000, Some(steam));
    let mut full = Normalizer::new(&header);
    let mut export = Normalizer::new(&header);
    let mut full_sink = CollectSink::default();
    let mut export_sink = ExportSink::new(header.duration_ms);
    let spawn = entity_observation(0, 1, player_parts(steam, "Rec"));
    full.observe(spawn.clone(), &mut full_sink).expect("spawn");
    export.observe(spawn, &mut export_sink).expect("spawn");
    assert_eq!(full_sink.take_events().len(), 1);
    ReductionPair {
        full,
        export,
        full_sink,
        export_sink,
    }
}

fn assert_patch_matches(full_out: &[Event], fresh: &[ExportItem]) {
    if full_out.is_empty() {
        assert!(fresh.is_empty(), "no patch when full emits nothing");
        return;
    }
    assert_eq!(full_out.len(), 1);
    assert_eq!(fresh.len(), 1);
    let ExportItem::TransformPatch(patch) = &fresh[0] else {
        panic!("live patch buffers no full event");
    };
    let Event::Patch(body) = &full_out[0] else {
        panic!("expected patch");
    };
    assert_eq!(patch.t_ms, body.t_ms);
    assert_eq!(patch.seq, body.seq);
    assert_eq!(Some(patch.source.clone()), body.source);
    assert_eq!(patch.entity, body.entity);
    assert_eq!(patch.transform, body.set.transform);
    assert_eq!(patch.parent, body.set.parent);
    assert_eq!(patch.model_state, body.set.model_state);
}

#[test]
fn export_into_matches_full_reduction() {
    let mut pair = spawned_pair();
    assert_eq!(pair.export_sink.pending_events.len(), 1);
    let ExportItem::Full(first) = &pair.export_sink.pending_events[0] else {
        panic!("spawn buffers a full event");
    };
    assert!(matches!(first.as_ref(), Event::Spawn(_)));
    let live_observations = [
        position_observation(
            1,
            1,
            PositionPayload {
                position: [finite_f32(1.0), F32::ZERO, F32::ZERO],
                rotation: [F32::ZERO; 3],
                parent_id: None,
            },
        ),
        tick_observation(
            2,
            TickPayload {
                position: Some([finite_f32(2.0), F32::ZERO, F32::ZERO].map(Some)),
                model_state: None,
                parent: None,
            },
        ),
        position_observation(
            3,
            1,
            PositionPayload {
                position: [finite_f32(3.0), F32::ZERO, F32::ZERO],
                rotation: [F32::ZERO; 3],
                parent_id: None,
            },
        ),
    ];
    for observation in live_observations {
        pair.full
            .observe(observation.clone(), &mut pair.full_sink)
            .expect("full reduction");
        let full_out = pair.full_sink.take_events();
        let before = pair.export_sink.pending_events.len();
        pair.export
            .observe(observation.clone(), &mut pair.export_sink)
            .expect("export reduction");
        let fresh = &pair.export_sink.pending_events[before..];
        assert_eq!(
            pair.export.world().after_seq(),
            pair.full.world().after_seq()
        );
        assert_eq!(pair.export.world().entities(), pair.full.world().entities());
        assert_eq!(pair.export.world().t_ms(), pair.full.world().t_ms());
        assert_patch_matches(&full_out, fresh);
    }
    assert!(
        pair.export_sink.drain().is_empty(),
        "no checkpoint below the interval"
    );
}

#[test]
fn export_emits_checkpoint_at_interval() {
    let mut pair = spawned_pair();
    let pre_seq = pair.full.world().after_seq();
    let crossed = position_observation(
        CHECKPOINT_INTERVAL_MS + 1,
        1,
        PositionPayload {
            position: [finite_f32(2.0), F32::ZERO, F32::ZERO],
            rotation: [finite_f32(1.0), F32::ZERO, F32::ZERO],
            parent_id: None,
        },
    );
    pair.full
        .observe(crossed.clone(), &mut pair.full_sink)
        .expect("full reduction");
    assert_eq!(pair.full_sink.take_events().len(), 1);
    pair.export
        .observe(crossed, &mut pair.export_sink)
        .expect("export reduction");
    let mut checkpoints = Vec::new();
    let mut event_batches = 0;
    for batch in pair.export_sink.drain() {
        match batch {
            WriterMessage::Checkpoint(request) => {
                assert_eq!(request.checkpoint_index, 1);
                assert_eq!(request.at, CHECKPOINT_INTERVAL_MS);
                assert_eq!(
                    request.after_seq, pre_seq,
                    "checkpoint runs before mutation"
                );
                checkpoints.push(request.at);
            }
            WriterMessage::Events(_) => event_batches += 1,
            _ => panic!("unexpected batch"),
        }
    }
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(event_batches, 1);
    assert_eq!(
        pair.export.world().after_seq(),
        pair.full.world().after_seq()
    );
    assert_eq!(pair.export.world().entities(), pair.full.world().entities());
}

#[test]
fn normalize_reports_dead_archive_lane() {
    let header = test_header(31_000, None);
    let (batch_tx, batch_rx) = std::sync::mpsc::sync_channel::<WriterMessage>(8);
    drop(batch_rx);
    let (wave_tx, wave_rx) = std::sync::mpsc::sync_channel::<DecodeWave>(1);
    drop(wave_tx);
    let mut stage = NormalizerStage {
        normalizer: Normalizer::new(&header),
        sink: ExportSink::new(header.duration_ms),
        players: PlayerCatalog::new(None),
        assets: RequiredAssets::default(),
        waves: wave_rx,
        batches: batch_tx,
        progress: None,
    };
    stage.sink.pending_activity.push(ActivityRow {
        t_ms: 0,
        seq: 0,
        bytes: b"row".to_vec(),
    });
    let result = normalize_waves(stage);
    assert!(matches!(result, Err(NormalizeError::ArchiveGone)));
}

#[test]
fn archive_thread_surfaces_apply_error() {
    let (batch_tx, batch_rx) = std::sync::mpsc::sync_channel::<WriterMessage>(1);
    let mut bytes = vec![b'x'; MAX_RECORD_BYTES + 1];
    bytes.push(b'\n');
    batch_tx
        .send(WriterMessage::Activity(vec![ActivityRow {
            t_ms: 0,
            seq: 7,
            bytes,
        }]))
        .expect("lane open");
    drop(batch_tx);
    let error = run_archive(batch_rx).expect_err("oversized row must fail");
    let text = error.to_string();
    assert!(
        text.contains("activity log")
            && text.contains("record byte limit")
            && text.contains("seq 7"),
        "the error names the log, the row, and the limit: {text}"
    );
}

/// Build a stage that feeds the given observations and keeps every batch.
fn stage_with(
    duration_ms: u64,
    observations: Vec<crate::decode::Observation>,
) -> (
    NormalizerStage<'static>,
    std::sync::mpsc::Receiver<WriterMessage>,
) {
    let header = Header {
        duration_ms,
        ..test_header(31_000, None)
    };
    let (batch_tx, batch_rx) = std::sync::mpsc::sync_channel::<WriterMessage>(1024);
    let (wave_tx, wave_rx) = std::sync::mpsc::sync_channel::<DecodeWave>(1);
    let chunks = observations.len();
    let t_ms = observations.last().map_or(0, |item| item.t_ms);
    wave_tx
        .send(DecodeWave {
            offset: 0,
            t_ms,
            ordinal: chunks as u64,
            chunks: vec![observations],
        })
        .expect("wave lane open");
    drop(wave_tx);
    let stage = NormalizerStage {
        normalizer: Normalizer::new(&header),
        sink: ExportSink::new(duration_ms),
        players: PlayerCatalog::new(None),
        assets: RequiredAssets::default(),
        waves: wave_rx,
        batches: batch_tx,
        progress: None,
    };
    (stage, batch_rx)
}

fn checkpoint_times(messages: &[WriterMessage]) -> Vec<u64> {
    messages
        .iter()
        .filter_map(|message| match message {
            WriterMessage::Checkpoint(job) => Some(job.at),
            _ => None,
        })
        .collect()
}

#[test]
fn normalize_returns_the_stage_error() {
    let late = entity_observation(40_000, 1, player_parts(9_007_199_254_740_995, "Rec"));
    let (stage, _batches) = stage_with(31_000, vec![late]);
    let result = normalize_waves(stage);
    assert!(
        matches!(result, Err(NormalizeError::Stage(_))),
        "an invalid observation is a stage error"
    );
}

#[test]
fn checkpoints_follow_the_event_time() {
    let spawn = entity_observation(0, 1, player_parts(9_007_199_254_740_995, "Rec"));
    let tick = position_observation(
        95_000,
        1,
        PositionPayload {
            position: [finite_f32(1.0), F32::ZERO, F32::ZERO],
            rotation: [F32::ZERO; 3],
            parent_id: None,
        },
    );
    let (stage, batches) = stage_with(100_000, vec![spawn, tick]);
    normalize_waves(stage).expect("reduce");
    let messages: Vec<WriterMessage> = batches.try_iter().collect();
    assert_eq!(
        checkpoint_times(&messages),
        vec![
            CHECKPOINT_INTERVAL_MS,
            CHECKPOINT_INTERVAL_MS * 2,
            CHECKPOINT_INTERVAL_MS * 3
        ],
        "every crossed boundary is queued"
    );
}

#[test]
fn trailing_checkpoints_cover_the_recording() {
    let spawn = entity_observation(0, 1, player_parts(9_007_199_254_740_995, "Rec"));
    let (stage, batches) = stage_with(100_000, vec![spawn]);
    normalize_waves(stage).expect("reduce");
    let messages: Vec<WriterMessage> = batches.try_iter().collect();
    let times = checkpoint_times(&messages);
    assert_eq!(times.len(), 3, "the trailing flush covers the recording");
    for job in messages.iter().filter_map(|message| match message {
        WriterMessage::Checkpoint(job) => Some(job),
        _ => None,
    }) {
        assert_eq!(job.after_seq, 0, "the cursor stops at the last event");
        assert_eq!(job.entity_count, 1);
    }
}
