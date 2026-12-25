//! Real child processes with line-oriented standard output and error readers.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use demo_parser_core::fsutil::remove_temporary_files;

use super::event::parse_stderr_event;
use super::{JobEvent, JobHandle};

#[cfg(windows)]
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// How many reader threads one process starts.
const READER_COUNT: usize = 2;

/// One child process with events from both output streams.
pub(crate) struct ProcessJob {
    child: Child,
    events: Receiver<JobEvent>,
    readers_done: Arc<AtomicUsize>,
    exit_code: Option<i32>,
    outputs: Vec<OutputFolder>,
}

/// Folder that a child writes to.
///
/// A killed child cannot delete its temporary files, so `kill` deletes them.
#[derive(Debug, Clone)]
pub(crate) struct OutputFolder {
    pub(crate) path: PathBuf,
    /// True when the child also writes to the folders below `path`.
    pub(crate) nested: bool,
}

impl ProcessJob {
    /// Spawn a child process in `cwd` that writes to `outputs`.
    pub(crate) fn spawn(
        args: &[OsString],
        cwd: &Path,
        outputs: Vec<OutputFolder>,
    ) -> std::io::Result<Self> {
        let Some(program) = args.first() else {
            return Err(std::io::Error::other("empty command line"));
        };
        let mut command = Command::new(program);
        command.args(&args[1..]);
        command.current_dir(cwd);
        command.stdin(Stdio::null());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        #[cfg(windows)]
        job_object::assign(&child);
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            // The spawn asked for both pipes, so this cannot happen. Stop the
            // child anyway so no process escapes without a reader.
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("child output pipe is missing"));
        };
        let (sender, events) = mpsc::channel();
        let readers_done = Arc::new(AtomicUsize::new(0));
        spawn_reader(
            stdout,
            StreamKind::Stdout,
            sender.clone(),
            Arc::clone(&readers_done),
        );
        spawn_reader(
            stderr,
            StreamKind::Stderr,
            sender,
            Arc::clone(&readers_done),
        );
        Ok(Self {
            child,
            events,
            readers_done,
            exit_code: None,
            outputs,
        })
    }

    /// Read the exit code without blocking.
    fn refresh_exit(&mut self) {
        if self.exit_code.is_some() {
            return;
        }
        match self.child.try_wait() {
            Ok(Some(status)) => self.exit_code = Some(status.code().unwrap_or(-1)),
            Ok(None) => {}
            Err(_) => self.exit_code = Some(-1),
        }
    }
}

impl JobHandle for ProcessJob {
    fn drain_events(&mut self) -> Vec<JobEvent> {
        self.events.try_iter().collect()
    }

    fn is_done(&mut self) -> bool {
        self.refresh_exit();
        self.exit_code.is_some() && self.readers_done.load(Ordering::Acquire) >= READER_COUNT
    }

    fn exit_code(&mut self) -> Option<i32> {
        self.refresh_exit();
        self.exit_code
    }

    fn kill(&mut self) {
        if self.exit_code.is_none() {
            // A kill failure means the child already exited.
            let _ = self.child.kill();
            // A wait failure only means that the child is already reaped.
            let _ = self.child.wait();
            self.exit_code = Some(-1);
            for folder in &self.outputs {
                remove_temporary_files(&folder.path, self.child.id(), folder.nested);
            }
        }
    }
}

impl Drop for ProcessJob {
    /// Stop the child even when the run is dropped without `kill`.
    fn drop(&mut self) {
        self.kill();
    }
}

/// Finished reader count holder is shared by both reader threads.
struct ReaderDone {
    count: Arc<AtomicUsize>,
}

impl Drop for ReaderDone {
    fn drop(&mut self) {
        self.count.fetch_add(1, Ordering::Release);
    }
}

/// Which stream one reader thread handles.
#[derive(Clone, Copy)]
enum StreamKind {
    /// Standard output lines become `JobEvent::Output`.
    Stdout,
    /// Standard error lines are parsed as progress events.
    Stderr,
}

/// Start one reader thread.
fn spawn_reader<R: Read + Send + 'static>(
    stream: R,
    kind: StreamKind,
    sender: Sender<JobEvent>,
    readers_done: Arc<AtomicUsize>,
) {
    std::thread::spawn(move || {
        let done = ReaderDone {
            count: readers_done,
        };
        read_lines(BufReader::new(stream), kind, &sender);
        drop(done);
    });
}

/// Send one event per line until the stream ends.
fn read_lines<R: BufRead>(mut stream: R, kind: StreamKind, sender: &Sender<JobEvent>) {
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match stream.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&bytes);
                let line = text.trim_end_matches(['\r', '\n']);
                let event = match kind {
                    StreamKind::Stdout => JobEvent::Output {
                        line: line.to_owned(),
                    },
                    StreamKind::Stderr => parse_stderr_event(line),
                };
                if sender.send(event).is_err() {
                    break;
                }
            }
        }
    }
}

/// Failure that stands in for a process that could not start.
struct SpawnFailure {
    message: Option<String>,
}

impl JobHandle for SpawnFailure {
    fn drain_events(&mut self) -> Vec<JobEvent> {
        self.message.take().map_or_else(Vec::new, |message| {
            vec![JobEvent::Error {
                message,
                index: None,
            }]
        })
    }

    fn is_done(&mut self) -> bool {
        true
    }

    fn exit_code(&mut self) -> Option<i32> {
        Some(-1)
    }

    fn kill(&mut self) {}
}

/// Spawn a real process, or a failed job when the process cannot start.
pub(crate) fn spawn_job(
    args: &[OsString],
    cwd: &Path,
    outputs: Vec<OutputFolder>,
) -> Box<dyn JobHandle> {
    match ProcessJob::spawn(args, cwd, outputs) {
        Ok(job) => Box::new(job),
        Err(error) => {
            let program = args
                .first()
                .map_or_else(String::new, |arg| arg.to_string_lossy().into_owned());
            Box::new(SpawnFailure {
                message: Some(format!("Cannot start {program}: {error}.")),
            })
        }
    }
}

/// Windows job object that kills every parser child when the launcher exits.
///
/// A panic, a forced exit, or a kill of the launcher closes the job handle,
/// and `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` then stops the children. `Drop`
/// on the job types covers the normal paths.
#[cfg(windows)]
mod job_object {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    /// Handle of the shared job. Stored as an integer because a raw handle is
    /// not `Send`. Zero marks a failed creation.
    static JOB: OnceLock<isize> = OnceLock::new();

    /// Job handle, created on first use.
    fn handle() -> Option<HANDLE> {
        let stored = *JOB.get_or_init(create);
        (stored != 0).then_some(stored as HANDLE)
    }

    #[expect(
        unsafe_code,
        reason = "job objects are Win32 calls that windows-sys exposes only as unsafe"
    )]
    fn create() -> isize {
        // SAFETY: an unnamed job with default security attributes needs no pointers.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return 0;
        }
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
            .unwrap_or(u32::MAX);
        // SAFETY: `limits` is a valid structure and `size` is its exact size.
        let ok = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size,
            )
        };
        if ok == 0 {
            // SAFETY: the handle came from CreateJobObjectW and is not used again.
            unsafe { CloseHandle(job) };
            return 0;
        }
        job as isize
    }

    /// Put one started child in the job.
    ///
    /// A failure leaves the child outside the job; `Drop` still stops it.
    #[expect(
        unsafe_code,
        reason = "AssignProcessToJobObject is a Win32 call that windows-sys exposes only as unsafe"
    )]
    pub(super) fn assign(child: &Child) {
        let Some(job) = handle() else {
            return;
        };
        let process = child.as_raw_handle();
        // SAFETY: both handles stay open for the duration of the call.
        unsafe { AssignProcessToJobObject(job, process) };
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::time::{Duration, Instant};

    use super::{JobEvent, JobHandle, OutputFolder, ProcessJob};

    #[test]
    fn process_job_reads_stdout_and_reports_success() {
        let args: Vec<OsString> = ["cmd", "/c", "echo hello"]
            .into_iter()
            .map(OsString::from)
            .collect();
        let mut job =
            ProcessJob::spawn(&args, &std::env::temp_dir(), Vec::new()).expect("spawn cmd /c echo");
        let mut lines = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        while !job.is_done() {
            collect_output(job.drain_events(), &mut lines);
            assert!(Instant::now() < deadline, "cmd did not exit");
            std::thread::sleep(Duration::from_millis(10));
        }
        collect_output(job.drain_events(), &mut lines);
        assert_eq!(job.exit_code(), Some(0));
        assert!(lines.iter().any(|line| line == "hello"), "{lines:?}");
    }

    #[test]
    fn kill_removes_the_temporary_files_of_the_child() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("models");
        std::fs::create_dir(&nested).expect("nested folder");
        let args: Vec<OsString> = ["cmd", "/c", "ping -n 60 127.0.0.1 >nul"]
            .into_iter()
            .map(OsString::from)
            .collect();
        let outputs = vec![OutputFolder {
            path: dir.path().to_path_buf(),
            nested: true,
        }];
        let mut job = ProcessJob::spawn(&args, &std::env::temp_dir(), outputs).expect("spawn cmd");
        let pid = job.child.id();
        let leftovers = [
            dir.path().join(format!(".rdp-{pid}-a.tmp")),
            nested.join(format!(".rdp-{pid}-b.tmp")),
        ];
        let finished = dir.path().join("a.rustreplay");
        for path in leftovers.iter().chain([&finished]) {
            std::fs::write(path, b"x").expect("write");
        }
        job.kill();
        assert!(leftovers.iter().all(|path| !path.exists()));
        assert!(finished.exists());
    }

    fn collect_output(events: Vec<JobEvent>, lines: &mut Vec<String>) {
        for event in events {
            if let JobEvent::Output { line } = event {
                lines.push(line);
            }
        }
    }
}
