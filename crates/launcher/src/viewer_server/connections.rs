//! Connections of the viewer server.
//!
//! Sockets are non-blocking, and a wait polls in short steps. A thread that
//! waits for a slow client therefore notices `stop` at once. Closing a socket
//! from another thread would not end a blocked call on Windows, and a socket
//! whose blocking send timed out may not be used again.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Networking::WinSock::{POLLRDNORM, POLLWRNORM, WSAPOLLFD, WSAPoll};

/// Largest number of connections that are served at the same time. Further
/// clients wait in the listen queue.
const MAX_CONNECTIONS: usize = 64;

/// Longest pause of a receiver within one response. A browser that is busy
/// building a scene can leave a download unread for seconds, so only a dead
/// client may reach this.
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

/// Longest single wait between two checks of the stop flag.
const POLL_STEP: Duration = Duration::from_millis(100);

/// Number of connections that are being served.
#[derive(Default)]
pub(super) struct Connections {
    count: Mutex<usize>,
    changed: Condvar,
    stopped: AtomicBool,
}

/// One served connection. Dropping it closes the socket and frees its slot.
pub(super) struct Connection {
    stream: TcpStream,
    owner: Arc<Connections>,
}

/// Direction that a poll waits for.
#[derive(Clone, Copy)]
enum Ready {
    Read,
    Write,
}

impl Connection {
    /// True once the server stops.
    pub(super) fn stopped(&self) -> bool {
        self.owner.stopped.load(Ordering::Acquire)
    }

    /// Read some bytes; zero at the end of the stream.
    ///
    /// Fails with `TimedOut` at `deadline` and when the server stops.
    pub(super) fn read(&self, buffer: &mut [u8], deadline: Instant) -> io::Result<usize> {
        loop {
            match (&self.stream).read(buffer) {
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    self.wait(Ready::Read, deadline)?;
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                result => return result,
            }
        }
    }

    /// True once the client has closed its side.
    ///
    /// Bytes that a client sends after its request are read and ignored.
    pub(super) fn closed(&self) -> bool {
        let mut ignored = [0; 256];
        self.stopped()
            || match (&self.stream).read(&mut ignored) {
                Ok(read) => read == 0,
                Err(error) => {
                    !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
                }
            }
    }

    /// Finish the response while the client may still be sending.
    ///
    /// Closing a socket with unread bytes resets it, and the client can then
    /// lose the response. So this reads the rest for up to `timeout`.
    pub(super) fn drain(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut ignored = vec![0; 64 * 1024];
        // A failure means that there is no one left to read the response.
        let _ = self.stream.shutdown(Shutdown::Write);
        while matches!(self.read(&mut ignored, deadline), Ok(read) if read > 0) {}
    }

    /// Write every byte. The client may pause for up to [`WRITE_TIMEOUT`].
    pub(super) fn write_all(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            if self.stopped() {
                return Err(ErrorKind::TimedOut.into());
            }
            match (&self.stream).write(bytes) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(written) => bytes = &bytes[written..],
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    self.wait(Ready::Write, Instant::now() + WRITE_TIMEOUT)?;
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Wait until the socket is ready or broken.
    fn wait(&self, ready: Ready, deadline: Instant) -> io::Result<()> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if self.stopped() || left.is_zero() {
                return Err(ErrorKind::TimedOut.into());
            }
            if poll(&self.stream, ready, left.min(POLL_STEP))? {
                return Ok(());
            }
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        *self.owner.count() -= 1;
        self.owner.changed.notify_all();
    }
}

/// Wait once. True when the next read or write returns at once.
fn poll(stream: &TcpStream, ready: Ready, timeout: Duration) -> io::Result<bool> {
    let mut entry = WSAPOLLFD {
        fd: usize::try_from(stream.as_raw_socket()).map_err(io::Error::other)?,
        events: match ready {
            Ready::Read => POLLRDNORM,
            Ready::Write => POLLWRNORM,
        },
        revents: 0,
    };
    let timeout = i32::try_from(timeout.as_millis())
        .unwrap_or(i32::MAX)
        .max(1);
    #[expect(unsafe_code, reason = "std has no way to wait for a socket")]
    // SAFETY: `entry` is one valid, exclusively borrowed WSAPOLLFD, the count
    // is 1, and `stream` keeps the socket open for the call.
    let count = unsafe { WSAPoll(&raw mut entry, 1, timeout) };
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(count > 0)
}

impl Connections {
    fn count(&self) -> MutexGuard<'_, usize> {
        self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait until another connection fits. False once the server stops.
    pub(super) fn wait_for_slot(&self) -> bool {
        let count = self
            .changed
            .wait_while(self.count(), |count| {
                !self.stopped.load(Ordering::Acquire) && *count >= MAX_CONNECTIONS
            })
            .unwrap_or_else(PoisonError::into_inner);
        drop(count);
        !self.stopped.load(Ordering::Acquire)
    }

    /// Take one accepted socket. `None` once the server stops.
    pub(super) fn register(self: &Arc<Self>, stream: TcpStream) -> io::Result<Option<Connection>> {
        stream.set_nonblocking(true)?;
        // Latency only; the response is correct without it.
        let _ = stream.set_nodelay(true);
        let mut count = self.count();
        if self.stopped.load(Ordering::Acquire) {
            return Ok(None);
        }
        *count += 1;
        Ok(Some(Connection {
            stream,
            owner: Arc::clone(self),
        }))
    }

    /// Refuse new connections and end every wait of the open ones.
    pub(super) fn stop(&self) {
        let count = self.count();
        self.stopped.store(true, Ordering::Release);
        drop(count);
        self.changed.notify_all();
    }

    /// Wait until every request thread is done, at most for `timeout`.
    pub(super) fn wait_until_empty(&self, timeout: Duration) {
        // The threads end by themselves after a timeout, so it needs no action.
        let _ = self
            .changed
            .wait_timeout_while(self.count(), timeout, |count| *count > 0);
    }
}
