//! The cancellation signal of a call. The caller may cancel any operation; every wait of a
//! port reacts to it through [`Cancellation::until_cancelled`], which ends with the error
//! `cancelled` as soon as the signal comes. The host may cancel from another thread, e.g. from
//! a Ctrl-C handler, so the signal is shared across threads.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use futures::future::{Either, select};

use crate::Failure;

/// A cancellation signal; clones share it.
#[derive(Clone, Default)]
pub struct Cancellation {
    state: Arc<CancellationState>,
}

#[derive(Default)]
struct CancellationState {
    cancelled: AtomicBool,
    /// The waits for the signal, each with the waker of its latest poll, woken once when the
    /// signal comes. A wait takes its place when first polled and leaves it when dropped, so
    /// the list holds one waker per wait however often it is polled.
    waiting: Mutex<BTreeMap<u64, Waker>>,
    /// The number of the next wait's place.
    next_place: AtomicU64,
}

impl Cancellation {
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives the signal and wakes every task waiting for it. Giving it twice changes nothing.
    pub fn cancel(&self) {
        let was_cancelled = self.state.cancelled.swap(true, Ordering::SeqCst);
        if was_cancelled {
            return;
        }

        let waiting = std::mem::take(&mut *self.lock_waiting());
        for waker in waiting.into_values() {
            waker.wake();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    /// Waits for `waiting` unless the signal comes first; then ends with the error `cancelled`
    /// and drops `waiting`.
    pub async fn until_cancelled<T>(
        &self,
        waiting: impl Future<Output = Result<T, Failure>>,
    ) -> Result<T, Failure> {
        if self.is_cancelled() {
            return Err(Failure::cancelled());
        }

        let waiting = pin!(waiting);
        let cancelled = pin!(self.cancelled());

        match select(waiting, cancelled).await {
            Either::Left((finished, _)) => finished,
            Either::Right(((), _)) => Err(Failure::cancelled()),
        }
    }

    /// A future that ends when the signal comes.
    pub fn cancelled(&self) -> WaitForCancellation {
        WaitForCancellation {
            cancellation: self.clone(),
            place: None,
        }
    }

    fn lock_waiting(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, Waker>> {
        self.state
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// The future of [`Cancellation::cancelled`].
pub struct WaitForCancellation {
    cancellation: Cancellation,
    /// The wait's place in the list of waiting wakers, once it was polled.
    place: Option<u64>,
}

impl Future for WaitForCancellation {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<()> {
        if self.cancellation.is_cancelled() {
            return Poll::Ready(());
        }

        let state = self.cancellation.state.clone();
        let place = *self
            .place
            .get_or_insert_with(|| state.next_place.fetch_add(1, Ordering::SeqCst));
        {
            let mut waiting = self.cancellation.lock_waiting();
            let is_current = waiting
                .get(&place)
                .is_some_and(|waker| waker.will_wake(task.waker()));
            if !is_current {
                waiting.insert(place, task.waker().clone());
            }
        }

        // The signal may have come between the check and the registration.
        if self.cancellation.is_cancelled() {
            return Poll::Ready(());
        }

        Poll::Pending
    }
}

impl Drop for WaitForCancellation {
    fn drop(&mut self) {
        if let Some(place) = self.place {
            self.cancellation.lock_waiting().remove(&place);
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;
    use futures::future::pending;

    use super::*;
    use crate::ErrorKind;

    #[test]
    fn a_wait_ends_with_cancelled_when_the_signal_came() {
        let cancellation = Cancellation::new();
        cancellation.cancel();

        let ended = block_on(cancellation.until_cancelled(pending::<Result<(), Failure>>()));

        assert_eq!(ended.unwrap_err().kind, ErrorKind::Cancelled);
    }

    #[test]
    fn a_wait_polled_often_holds_one_waker_and_leaves_none_when_dropped() {
        let cancellation = Cancellation::new();
        let mut wait = Box::pin(cancellation.cancelled());
        let waker = futures::task::noop_waker();
        let mut task = Context::from_waker(&waker);

        for _ in 0..100 {
            assert!(wait.as_mut().poll(&mut task).is_pending());
        }
        assert_eq!(cancellation.lock_waiting().len(), 1);

        drop(wait);
        assert!(cancellation.lock_waiting().is_empty());
    }

    #[test]
    fn a_wait_that_finishes_gives_its_result() {
        let cancellation = Cancellation::new();

        let ended = block_on(cancellation.until_cancelled(async { Ok::<_, Failure>(7) }));

        assert_eq!(ended.unwrap(), 7);
    }
}
