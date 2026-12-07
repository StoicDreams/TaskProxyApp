//! A pipe in memory, for played programs (`played.rs`): written and read by a thread that waits or asynchronously,
//! ending for its reader once every writer is gone or it's closed, as an ended program's pipe does. Like a system's
//! pipe it holds only so much (`CAPACITY`): a writer waits while it's full, so a program and Task Proxy that each wait
//! for the other to read first stop for good, as they would on the computer.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// What a pipe holds before its writer waits: a Linux pipe's.
pub const CAPACITY: usize = 64 * 1024;

#[derive(Default)]
struct State {
    data: VecDeque<u8>,
    writers: usize,
    /// Closed, as when its program was ended: reads end and writes fail.
    closed: bool,
    reader_gone: bool,
    wakers: Vec<Waker>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn notify(&self, mut state: MutexGuard<'_, State>) {
        let wakers = std::mem::take(&mut state.wakers);
        drop(state);
        self.changed.notify_all();
        for waker in wakers {
            waker.wake();
        }
    }
}

/// A new pipe: what's written to the writer is read from the reader.
pub fn pipe() -> (PipeWriter, PipeReader) {
    let shared = Arc::new(Shared::default());
    shared.lock().writers = 1;
    (PipeWriter(shared.clone()), PipeReader(shared))
}

/// Closes a pipe from outside, as ending its program does.
#[derive(Clone)]
pub struct Closer(Arc<Shared>);

impl Closer {
    pub fn close(&self) {
        let mut state = self.0.lock();
        state.closed = true;
        self.0.notify(state);
    }
}

/// The end a pipe is written at. Cloned, it ends for its reader once every clone is dropped.
pub struct PipeWriter(Arc<Shared>);

impl PipeWriter {
    pub fn closer(&self) -> Closer {
        Closer(self.0.clone())
    }

    /// Writes what fits of `bytes`: how much, None when it's full, or an error when nothing reads it any more.
    fn push(&self, state: &mut State, bytes: &[u8]) -> Option<io::Result<usize>> {
        if state.closed || state.reader_gone {
            return Some(Err(io::Error::from(io::ErrorKind::BrokenPipe)));
        }
        if bytes.is_empty() {
            return Some(Ok(0));
        }
        let room = CAPACITY.saturating_sub(state.data.len());
        if room == 0 {
            return None;
        }
        let count = room.min(bytes.len());
        state.data.extend(&bytes[..count]);
        Some(Ok(count))
    }
}

impl Clone for PipeWriter {
    fn clone(&self) -> Self {
        self.0.lock().writers += 1;
        PipeWriter(self.0.clone())
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.writers = state.writers.saturating_sub(1);
        self.0.notify(state);
    }
}

impl Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self.0.lock();
        loop {
            if let Some(written) = self.push(&mut state, buf) {
                self.0.notify(state);
                return written;
            }
            state = self
                .0
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl AsyncWrite for PipeWriter {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let mut state = self.0.lock();
        match self.push(&mut state, buf) {
            Some(written) => {
                self.0.notify(state);
                Poll::Ready(written)
            }
            None => {
                state.wakers.push(cx.waker().clone());
                Poll::Pending
            }
        }
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// The end a pipe is read at.
pub struct PipeReader(Arc<Shared>);

impl PipeReader {
    pub fn closer(&self) -> Closer {
        Closer(self.0.clone())
    }

    /// Moves what's there into `buf`: Some(count), 0 at the end, or None when nothing is there yet.
    fn take(state: &mut State, buf: &mut [u8]) -> Option<usize> {
        if !state.data.is_empty() {
            let count = buf.len().min(state.data.len());
            for (slot, byte) in buf.iter_mut().zip(state.data.drain(..count)) {
                *slot = byte;
            }
            return Some(count);
        }
        (state.writers == 0 || state.closed || buf.is_empty()).then_some(0)
    }
}

impl Drop for PipeReader {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.reader_gone = true;
        self.0.notify(state);
    }
}

impl Read for PipeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut state = self.0.lock();
        loop {
            if let Some(count) = Self::take(&mut state, buf) {
                // A writer waiting for room may go on
                self.0.notify(state);
                return Ok(count);
            }
            state = self
                .0
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

impl AsyncRead for PipeReader {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let mut state = self.0.lock();
        let mut chunk = vec![0u8; buf.remaining()];
        match Self::take(&mut state, &mut chunk) {
            Some(count) => {
                buf.put_slice(&chunk[..count]);
                self.0.notify(state);
                Poll::Ready(Ok(()))
            }
            None => {
                state.wakers.push(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_and_the_pipe_ends_when_every_writer_is_gone() {
        let (mut writer, mut reader) = pipe();
        let other = writer.clone();
        writer.write_all(b"one ").unwrap();
        drop(writer);
        let thread = std::thread::spawn(move || {
            let mut other = other;
            other.write_all(b"two").unwrap();
        });
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        thread.join().unwrap();
        assert_eq!(text, "one two");
    }

    #[tokio::test]
    async fn it_is_read_and_written_asynchronously_too() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut writer, mut reader) = pipe();
        let reading = tokio::spawn(async move {
            let mut text = String::new();
            AsyncReadExt::read_to_string(&mut reader, &mut text).await.unwrap();
            text
        });
        AsyncWriteExt::write_all(&mut writer, b"async").await.unwrap();
        drop(writer);
        assert_eq!(reading.await.unwrap(), "async");
    }

    #[test]
    fn closing_ends_reads_and_fails_writes() {
        let (mut writer, mut reader) = pipe();
        writer.write_all(b"kept").unwrap();
        reader.closer().close();
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(text, "kept", "what was written before is still read");
        assert!(writer.write_all(b"more").is_err());
        drop(reader);
        let (mut writer, reader) = pipe();
        drop(reader);
        assert_eq!(writer.write(b"x").unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn a_full_pipe_holds_its_writer_until_it_is_read() {
        let (mut writer, mut reader) = pipe();
        let big = vec![b'x'; CAPACITY * 3];
        let writing = std::thread::spawn(move || {
            writer.write_all(&big).unwrap();
        });
        let mut read = Vec::new();
        reader.read_to_end(&mut read).unwrap();
        writing.join().unwrap();
        assert_eq!(read.len(), CAPACITY * 3);
        // A writer that would go past it takes only what fits
        let (mut writer, _reader) = pipe();
        assert_eq!(writer.write(&vec![0; CAPACITY + 10]).unwrap(), CAPACITY);
    }
}
