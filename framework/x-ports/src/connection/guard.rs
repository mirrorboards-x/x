//! What every connection shares, whoever implements the port: the two halves of an open
//! connection end together, with the call, and the sender takes no chunk past the bound. An
//! implementation gives its raw halves to [`ending_with_the_call`](super::ending_with_the_call),
//! and what it gets back is the connection of the port's module.

use std::cell::RefCell;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use futures::{Sink, Stream};
use x_core::cancellation::WaitForCancellation;
use x_core::{Cancellation, Failure};

use super::failures::{
    CONNECTION_BROKEN, CONNECTION_CHUNK_EMPTY, CONNECTION_CHUNK_TOO_LARGE, CONNECTION_CLOSED,
};
use super::{ConnectionChunks, ConnectionSender, MAX_CHUNK_BYTES, OpenConnection};

/// How a connection ended, or that it has not.
enum End {
    Open,
    /// The caller closed it, or dropped its sender.
    ClosedByUs,
    /// The server closed it, and every byte it sent was given.
    PeerClosed,
    /// It broke, idled or was ended by the call; the reader is told once.
    Failed {
        failure: Failure,
        told_reader: bool,
    },
}

/// The connection both halves hold: the raw halves while it is open, and how it ended.
struct Shared {
    cancellation: Cancellation,
    check: Box<dyn Fn() -> Result<(), Failure>>,
    sender: RefCell<Option<ConnectionSender>>,
    chunks: RefCell<Option<ConnectionChunks>>,
    end: RefCell<End>,
    /// How the sending half ended while the connection did not: the server closed it or reset
    /// it, which refuses sends and leaves the reader to drain what the server sent first.
    send_end: RefCell<Option<Failure>>,
}

impl Shared {
    /// What the call ends the connection with now, if it does.
    fn ended_by_the_call(&self) -> Option<Failure> {
        if let Err(failure) = (self.check)() {
            return Some(failure);
        }
        if self.cancellation.is_cancelled() {
            return Some(Failure::cancelled());
        }

        None
    }

    /// Ends the connection with `end`, and drops both raw halves, which closes it.
    fn end_with(&self, end: End) {
        *self.end.borrow_mut() = end;
        drop(self.sender.borrow_mut().take());
        drop(self.chunks.borrow_mut().take());
    }

    fn fail(&self, failure: Failure, told_reader: bool) {
        self.end_with(End::Failed {
            failure,
            told_reader,
        });
    }

    /// The failure a send gets once the connection is not open, if it is not.
    fn refusal_of_a_send(&self) -> Option<Failure> {
        match &*self.end.borrow() {
            End::Open => self.send_end.borrow().clone(),
            End::ClosedByUs => Some(CONNECTION_CLOSED.failure("the connection was closed")),
            End::PeerClosed => Some(CONNECTION_CLOSED.failure("the server closed the connection")),
            End::Failed { failure, .. } => Some(failure.clone()),
        }
    }

    /// The raw sender failed. A close or a break by the server ends the sending half only: the
    /// reader gives what the server sent before, then ends as the server ended. Any other failure
    /// (idle) ends the connection.
    fn sender_failed(&self, failure: &Failure) {
        if failure.code == CONNECTION_CLOSED.code || failure.code == CONNECTION_BROKEN.code {
            drop(self.sender.borrow_mut().take());
            *self.send_end.borrow_mut() = Some(failure.clone());

            return;
        }

        self.fail(failure.clone(), false);
    }

    /// The failure of the call or the cancellation, with the connection ended by it.
    fn end_by_the_call(
        &self,
        cancelled: &mut WaitForCancellation,
        task: &mut Context<'_>,
    ) -> Option<Failure> {
        let failure = self.ended_by_the_call().or_else(|| {
            Pin::new(cancelled)
                .poll(task)
                .is_ready()
                .then(Failure::cancelled)
        })?;
        self.fail(failure.clone(), false);

        Some(failure)
    }
}

/// The connection of `open` ending as the module of the connection port says.
pub(super) fn guarded(
    open: OpenConnection,
    cancellation: Cancellation,
    check: impl Fn() -> Result<(), Failure> + 'static,
) -> OpenConnection {
    let shared = Rc::new(Shared {
        cancellation: cancellation.clone(),
        check: Box::new(check),
        sender: RefCell::new(Some(open.sender)),
        chunks: RefCell::new(Some(open.chunks)),
        end: RefCell::new(End::Open),
        send_end: RefCell::new(None),
    });

    OpenConnection {
        answer_headers: open.answer_headers,
        sender: Box::pin(GuardedSender {
            shared: shared.clone(),
            cancelled: cancellation.cancelled(),
        }),
        chunks: Box::pin(GuardedChunks {
            shared,
            cancelled: cancellation.cancelled(),
        }),
    }
}

struct GuardedChunks {
    shared: Rc<Shared>,
    cancelled: WaitForCancellation,
}

impl Stream for GuardedChunks {
    type Item = Result<Vec<u8>, Failure>;

    fn poll_next(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        let shared = &this.shared;

        match &mut *shared.end.borrow_mut() {
            End::Open => {}
            End::ClosedByUs | End::PeerClosed => return Poll::Ready(None),
            End::Failed {
                failure,
                told_reader,
            } => {
                if std::mem::replace(told_reader, true) {
                    return Poll::Ready(None);
                }

                return Poll::Ready(Some(Err(failure.clone())));
            }
        }
        if let Some(failure) = shared.end_by_the_call(&mut this.cancelled, task) {
            if let End::Failed { told_reader, .. } = &mut *shared.end.borrow_mut() {
                *told_reader = true;
            }

            return Poll::Ready(Some(Err(failure)));
        }

        let polled = match shared.chunks.borrow_mut().as_mut() {
            Some(chunks) => chunks.as_mut().poll_next(task),
            None => return Poll::Ready(None),
        };
        match polled {
            Poll::Ready(Some(Ok(chunk))) => Poll::Ready(Some(Ok(chunk))),
            Poll::Ready(Some(Err(failure))) => {
                shared.fail(failure.clone(), true);

                Poll::Ready(Some(Err(failure)))
            }
            Poll::Ready(None) => {
                shared.end_with(End::PeerClosed);

                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

struct GuardedSender {
    shared: Rc<Shared>,
    cancelled: WaitForCancellation,
}

impl GuardedSender {
    /// The failure that ends this operation before it reaches the raw sender, if one does.
    fn refusal(&mut self, task: &mut Context<'_>) -> Option<Failure> {
        if let Some(failure) = self.shared.refusal_of_a_send() {
            return Some(failure);
        }

        self.shared.end_by_the_call(&mut self.cancelled, task)
    }

    fn with_raw<T>(
        &self,
        operation: impl FnOnce(Pin<&mut dyn Sink<Vec<u8>, Error = Failure>>) -> Poll<Result<T, Failure>>,
    ) -> Poll<Result<T, Failure>> {
        let outcome = match self.shared.sender.borrow_mut().as_mut() {
            Some(sender) => operation(sender.as_mut()),
            None => {
                return Poll::Ready(Err(CONNECTION_CLOSED.failure("the connection was closed")));
            }
        };
        if let Poll::Ready(Err(failure)) = &outcome {
            self.shared.sender_failed(failure);
        }

        outcome
    }
}

impl Sink<Vec<u8>> for GuardedSender {
    type Error = Failure;

    fn poll_ready(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        let this = self.get_mut();
        if let Some(failure) = this.refusal(task) {
            return Poll::Ready(Err(failure));
        }

        this.with_raw(|sender| sender.poll_ready(task))
    }

    fn start_send(self: Pin<&mut Self>, chunk: Vec<u8>) -> Result<(), Failure> {
        let this = self.get_mut();
        if let Some(failure) = this.shared.refusal_of_a_send() {
            return Err(failure);
        }
        if chunk.len() > MAX_CHUNK_BYTES {
            return Err(CONNECTION_CHUNK_TOO_LARGE.failure(format!(
                "a chunk of {} bytes is over the bound of {MAX_CHUNK_BYTES}; nothing was sent",
                chunk.len()
            )));
        }
        if chunk.is_empty() {
            return Err(CONNECTION_CHUNK_EMPTY
                .failure("a chunk of no bytes is no chunk; nothing was sent".to_owned()));
        }

        let mut sent = Ok(());
        let _ = this.with_raw(|sender| {
            sent = sender.start_send(chunk);

            Poll::Ready(Ok(()))
        });
        if let Err(failure) = &sent {
            this.shared.sender_failed(failure);
        }

        sent
    }

    fn poll_flush(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        let this = self.get_mut();
        if let Some(failure) = this.refusal(task) {
            return Poll::Ready(Err(failure));
        }

        this.with_raw(|sender| sender.poll_flush(task))
    }

    fn poll_close(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        let this = self.get_mut();
        if !matches!(&*this.shared.end.borrow(), End::Open) {
            return Poll::Ready(Ok(()));
        }
        if let Some(failure) = this.shared.end_by_the_call(&mut this.cancelled, task) {
            return Poll::Ready(Err(failure));
        }
        // The server ended the sending half: closing is all that is left, and it ends the whole
        // connection, the reader's remaining bytes with it.
        if this.shared.send_end.borrow().is_some() {
            this.shared.end_with(End::ClosedByUs);

            return Poll::Ready(Ok(()));
        }

        match this.with_raw(|sender| sender.poll_close(task)) {
            Poll::Ready(Ok(())) => {
                this.shared.end_with(End::ClosedByUs);

                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

impl Drop for GuardedSender {
    /// Dropping the sender closes the connection, unless the server already ended the sending
    /// half: then the raw sender is gone and the reader is left to drain what the server sent.
    fn drop(&mut self) {
        let sending_ended = self.shared.send_end.borrow().is_some();
        if matches!(&*self.shared.end.borrow(), End::Open) && !sending_ended {
            self.shared.end_with(End::ClosedByUs);
        }
    }
}
