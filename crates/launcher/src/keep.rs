//! Copies of used maps in the background.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use demo_parser_assets::map::{MapSettings, ResolvedMap, keep_copy, needs_copy};
use demo_parser_core::demo::Header;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
};

/// Time between the terrain of a demo and the copy of its map. The viewer
/// loads its models and draws its first pictures then.
const DELAY: Duration = Duration::from_secs(5);
/// Time between two looks at the stop flag.
const TICK: Duration = Duration::from_millis(50);

/// Copies the maps of live demos into the map cache.
#[derive(Default)]
pub(crate) struct MapKeeper {
    stopped: AtomicBool,
    jobs: Mutex<Vec<JoinHandle<()>>>,
    /// Result of the last copy.
    note: Mutex<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Let every other thread of the computer run first.
fn lower_priority() {
    #[expect(unsafe_code, reason = "std has no interface to the thread priority")]
    // SAFETY: the handle of the current thread is always valid. A failure keeps
    // the normal priority.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

impl MapKeeper {
    /// Copy a map later when it needs a copy.
    pub(crate) fn keep(self: &Arc<Self>, header: &Header, map: &ResolvedMap, maps: &MapSettings) {
        self.keep_after(DELAY, header, map, maps);
    }

    fn keep_after(
        self: &Arc<Self>,
        delay: Duration,
        header: &Header,
        map: &ResolvedMap,
        maps: &MapSettings,
    ) {
        if !needs_copy(map, maps) {
            return;
        }
        let keeper = Arc::clone(self);
        let (header, map, maps) = (header.clone(), map.clone(), maps.clone());
        let job = std::thread::Builder::new()
            .name("map copy".to_owned())
            .spawn(move || {
                lower_priority();
                let mut waited = Duration::ZERO;
                while waited < delay && !keeper.stopped.load(Ordering::Relaxed) {
                    std::thread::sleep(TICK);
                    waited += TICK;
                }
                match keep_copy(&header, &map, &maps, &keeper.stopped) {
                    Ok(_) => lock(&keeper.note).clear(),
                    Err(error) => {
                        *lock(&keeper.note) = format!("The last map was not copied: {error}");
                    }
                }
            });
        // Without the thread, the next start of the demo tries again.
        if let Ok(job) = job {
            let mut jobs = lock(&self.jobs);
            jobs.retain(|job| !job.is_finished());
            jobs.push(job);
        }
    }

    /// Result of the last copy when it failed, else empty text.
    pub(crate) fn note(&self) -> String {
        lock(&self.note).clone()
    }

    /// End all copies, now and later. An unfinished one leaves no file.
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        for job in std::mem::take(&mut *lock(&self.jobs)) {
            let _ = job.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    use demo_parser_assets::map::{MapProof, MapSource};

    use super::*;

    fn missing_map(cache: &Path) -> (Header, ResolvedMap, MapSettings) {
        let header = Header {
            version: 3,
            duration_ms: 10,
            level: None,
            level_seed: None,
            level_size: Some(1000),
            checksum: Some("0".repeat(32)),
            local_client_id: None,
            level_url: None,
            recorded_time: None,
        };
        let map = ResolvedMap {
            path: cache.with_file_name("gone").join("a.map"),
            source: MapSource::GameInstall,
            proof: MapProof::Checksum,
        };
        let maps = MapSettings {
            cache_dir: Some(cache.to_path_buf()),
            keep_copies: true,
            ..MapSettings::default()
        };
        (header, map, maps)
    }

    #[test]
    fn a_failed_copy_is_only_a_note() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (header, map, maps) = missing_map(&dir.path().join("cache"));
        let keeper = Arc::new(MapKeeper::default());
        keeper.keep_after(Duration::ZERO, &header, &map, &maps);
        for job in std::mem::take(&mut *lock(&keeper.jobs)) {
            job.join().expect("no panic");
        }
        assert!(keeper.note().starts_with("The last map was not copied: "));
    }

    #[test]
    fn a_waiting_copy_ends_with_the_launcher() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (header, map, maps) = missing_map(&dir.path().join("cache"));
        let keeper = Arc::new(MapKeeper::default());
        let started = Instant::now();
        keeper.keep_after(Duration::from_mins(5), &header, &map, &maps);
        keeper.stop();
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}
