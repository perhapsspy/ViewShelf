//! Concurrency primitives shared by the library and the command
//! layer: cancellable per-key locks, single-flight result sharing,
//! and priority admission control for heavy work.
//!
//! Everything here is std-only and poll-based on purpose: the
//! callers are blocking-pool threads whose cancellation signal is
//! a generation closure, so a short condvar timeout (80ms, the
//! same cadence as the cover/seven semaphores) is how a waiter
//! notices its generation moved on. No waiter ever blocks
//! uncancellably behind work the user has already abandoned.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

const POLL: Duration = Duration::from_millis(80);

/* ---------------- per-key lock, cancellable ---------------- */

/// One mutex per key (archive extraction, cover, nested chapter).
/// Unlike a plain `Mutex<()>`, waiting is cancellable: a queued
/// prefetch whose generation was bumped gives up instead of
/// sitting in the lock queue and then doing stale work (or, worse,
/// delaying the urgent request queued behind it).
pub(crate) struct KeyLock {
    state: Mutex<bool>, // true = held
    cond: Condvar,
}

pub(crate) struct KeyLockGuard<'a> {
    lock: &'a KeyLock,
}

impl Drop for KeyLockGuard<'_> {
    fn drop(&mut self) {
        let mut held = self.lock.state.lock().unwrap_or_else(|e| e.into_inner());
        *held = false;
        // Wake one waiter; a woken waiter that turns out cancelled
        // passes the baton on (see lock_cancellable).
        self.lock.cond.notify_one();
    }
}

impl KeyLock {
    fn new() -> Self {
        KeyLock { state: Mutex::new(false), cond: Condvar::new() }
    }

    /// Acquire, or return None when `cancelled` turns true while
    /// waiting. Never queues behind a holder uncancellably.
    pub(crate) fn lock_cancellable(
        &self,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<KeyLockGuard<'_>> {
        let mut held = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if cancelled() {
                if !*held {
                    // We may have been woken as the designated next
                    // holder; hand the wakeup to another waiter so
                    // the free lock is never stranded.
                    self.cond.notify_one();
                }
                return None;
            }
            if !*held {
                *held = true;
                return Some(KeyLockGuard { lock: self });
            }
            let (guard, _) = self
                .cond
                .wait_timeout(held, POLL)
                .unwrap_or_else(|e| e.into_inner());
            held = guard;
        }
    }
}

/// Per-key lock registry. The map is pruned opportunistically:
/// entries whose only reference is the map itself (no holder or
/// waiter) are dropped, so a long session browsing thousands of
/// books does not accumulate locks.
pub(crate) fn key_lock(key: &str) -> Arc<KeyLock> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<KeyLock>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() > 256 {
        guard.retain(|_, lock| Arc::strong_count(lock) > 1);
    }
    guard
        .entry(key.to_string())
        .or_insert_with(|| Arc::new(KeyLock::new()))
        .clone()
}

/* ---------------- single-flight ---------------- */

enum FlightOutcome<T, E> {
    Completed(Result<T, E>),
    /// The leader's own cancellation aborted the work; followers
    /// that are still interested retry (one becomes the new
    /// leader) instead of inheriting someone else's cancellation.
    LeaderCancelled,
}

struct Flight<T, E> {
    state: Mutex<Option<FlightOutcome<T, E>>>,
    cond: Condvar,
}

/// Concurrent calls with the same key share one execution: the
/// first caller (leader) runs `compute`, followers wait
/// cancellably and receive a clone of the result. The map is
/// capped; past the cap calls compute directly rather than grow
/// the registry without bound.
pub(crate) struct SingleFlight<T, E> {
    map: Mutex<HashMap<String, Arc<Flight<T, E>>>>,
    cap: usize,
}

impl<T: Clone, E: Clone> SingleFlight<T, E> {
    pub(crate) fn new(cap: usize) -> Self {
        SingleFlight { map: Mutex::new(HashMap::new()), cap }
    }

    /// Run `compute` shared per `key`. `cancelled` is this
    /// caller's token; `make_cancelled` builds the error a
    /// follower returns when its own token fires while waiting.
    /// A leader panic completes the flight with the cancelled
    /// error for followers, then resumes unwinding in the leader.
    pub(crate) fn run(
        &self,
        key: &str,
        cancelled: &dyn Fn() -> bool,
        make_cancelled: &dyn Fn() -> E,
        compute: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        // Bounded leader-cancellation retries: after a few leaders
        // in a row were cancelled out from under us, compute
        // directly instead of joining another doomed flight.
        let mut compute = Some(compute);
        for _ in 0..4 {
            let (flight, leader) = {
                let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
                match map.get(key) {
                    Some(existing) => (existing.clone(), false),
                    None if map.len() >= self.cap => {
                        drop(map);
                        return compute.take().unwrap()();
                    }
                    None => {
                        let flight = Arc::new(Flight {
                            state: Mutex::new(None),
                            cond: Condvar::new(),
                        });
                        map.insert(key.to_string(), flight.clone());
                        (flight, true)
                    }
                }
            };
            if leader {
                let compute = compute.take().unwrap();
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(compute));
                let outcome = match &result {
                    Ok(Ok(_)) => FlightOutcome::Completed(result.as_ref().unwrap().clone()),
                    Ok(Err(_)) if cancelled() => FlightOutcome::LeaderCancelled,
                    Ok(Err(_)) => FlightOutcome::Completed(result.as_ref().unwrap().clone()),
                    Err(_) => FlightOutcome::Completed(Err(make_cancelled())),
                };
                // Unregister before publishing: the leader has
                // already cached any success, so a fresh caller
                // either hits that cache or starts a new flight
                // instead of joining a finished one.
                {
                    let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
                    if map.get(key).is_some_and(|f| Arc::ptr_eq(f, &flight)) {
                        map.remove(key);
                    }
                }
                {
                    let mut state = flight.state.lock().unwrap_or_else(|e| e.into_inner());
                    *state = Some(outcome);
                }
                flight.cond.notify_all();
                return match result {
                    Ok(r) => r,
                    Err(payload) => std::panic::resume_unwind(payload),
                };
            }
            // Follower: wait cancellably for the leader's result.
            let mut state = flight.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(outcome) = &*state {
                    match outcome {
                        FlightOutcome::Completed(result) => return result.clone(),
                        FlightOutcome::LeaderCancelled => break, // retry as/for a leader
                    }
                }
                if cancelled() {
                    return Err(make_cancelled());
                }
                let (guard, _) = flight
                    .cond
                    .wait_timeout(state, POLL)
                    .unwrap_or_else(|e| e.into_inner());
                state = guard;
            }
            if cancelled() {
                return Err(make_cancelled());
            }
            // Leader was cancelled; loop to retry. `compute` is
            // still ours (only a leader consumes it).
        }
        compute.take().unwrap()()
    }
}

/* ---------------- admission control ---------------- */

/// Who is asking for a heavy-work slot. User actions (open book,
/// page extraction, archive listing, folder scan) always win
/// over background work (covers, page thumbnails): background
/// work is admitted only into slots beyond the user reserve and
/// never takes a freed slot while a user action is queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Priority {
    User,
    Background,
}

struct AdmissionState {
    active_user: usize,
    active_background: usize,
    waiting_user: usize,
    waiting_background: usize,
}

/// Bounded concurrency for heavy commands, with a bounded queue.
///
/// Policy (explicit, in one place):
/// - At most `total_limit` heavy operations run at once.
/// - Background work additionally caps at `background_limit` and
///   may only use slots above `user_reserve`, so a burst of
///   covers can never occupy every slot ahead of the book the
///   user just clicked.
/// - Excess callers queue cancellably (their generation token);
///   when the queue itself is full the call is rejected
///   immediately (None) instead of piling unbounded stale work
///   onto the blocking pool. Background rejection is silent
///   (no cover); user rejection surfaces as a plain error.
pub(crate) struct AdmissionGate {
    state: Mutex<AdmissionState>,
    cond: Condvar,
    total_limit: usize,
    background_limit: usize,
    user_reserve: usize,
    queue_limit: usize,
}

pub(crate) struct AdmissionGuard<'a> {
    gate: &'a AdmissionGate,
    priority: Priority,
}

impl Drop for AdmissionGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.gate.state.lock().unwrap_or_else(|e| e.into_inner());
        match self.priority {
            Priority::User => state.active_user = state.active_user.saturating_sub(1),
            Priority::Background => {
                state.active_background = state.active_background.saturating_sub(1)
            }
        }
        // notify_all, not one: the next admissible waiter depends
        // on priority mix, and a woken background waiter must not
        // consume the only wakeup meant for a queued user action.
        self.gate.cond.notify_all();
    }
}

impl AdmissionGate {
    pub(crate) const fn new(
        total_limit: usize,
        background_limit: usize,
        user_reserve: usize,
        queue_limit: usize,
    ) -> Self {
        AdmissionGate {
            state: Mutex::new(AdmissionState {
                active_user: 0,
                active_background: 0,
                waiting_user: 0,
                waiting_background: 0,
            }),
            cond: Condvar::new(),
            total_limit,
            background_limit,
            user_reserve,
            queue_limit,
        }
    }

    fn admissible(&self, state: &AdmissionState, priority: Priority) -> bool {
        let total = state.active_user + state.active_background;
        match priority {
            Priority::User => total < self.total_limit,
            Priority::Background => {
                state.waiting_user == 0
                    && state.active_background < self.background_limit
                    && total + self.user_reserve < self.total_limit
            }
        }
    }

    /// Acquire a slot, queueing cancellably. None means either
    /// the caller's token fired while queued or the queue was
    /// already full (rejected, never queued).
    pub(crate) fn acquire(
        &self,
        priority: Priority,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<AdmissionGuard<'_>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if cancelled() {
            return None;
        }
        if self.admissible(&state, priority) {
            self.take(&mut state, priority);
            return Some(AdmissionGuard { gate: self, priority });
        }
        if state.waiting_user + state.waiting_background >= self.queue_limit {
            return None; // queue full: reject, do not pile up
        }
        match priority {
            Priority::User => state.waiting_user += 1,
            Priority::Background => state.waiting_background += 1,
        }
        let result = loop {
            if cancelled() {
                break None;
            }
            if self.admissible(&state, priority) {
                self.take(&mut state, priority);
                break Some(AdmissionGuard { gate: self, priority });
            }
            let (guard, _) = self
                .cond
                .wait_timeout(state, POLL)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
        };
        match priority {
            Priority::User => state.waiting_user = state.waiting_user.saturating_sub(1),
            Priority::Background => {
                state.waiting_background = state.waiting_background.saturating_sub(1)
            }
        }
        if result.is_none() {
            // Leaving the queue may unblock a background waiter
            // (a queued user action was holding it back).
            self.cond.notify_all();
        }
        result
    }

    fn take(&self, state: &mut AdmissionState, priority: Priority) {
        match priority {
            Priority::User => state.active_user += 1,
            Priority::Background => state.active_background += 1,
        }
    }
}

/// The process-wide heavy-command gate. 8 concurrent heavy
/// operations is already past the 7z child cap (4) plus ZIP
/// parsing/image work; background (covers/thumbs) gets at most
/// 4 of them and always leaves 2 slots for the user's action.
/// The queue holds 128 waiters; beyond that, work is rejected
/// rather than executed stale minutes later.
pub(crate) fn heavy_gate() -> &'static AdmissionGate {
    static GATE: AdmissionGate = AdmissionGate::new(8, 4, 2, 128);
    &GATE
}

/// One folder scan at a time. A new scan bumps the generation,
/// which cancels the previous scan's classification workers; the
/// new scan queues here cancellably until the old one unwinds,
/// so two scans' worker pools never contend on the NAS at once.
pub(crate) fn scan_gate() -> &'static AdmissionGate {
    static GATE: AdmissionGate = AdmissionGate::new(1, 0, 0, 16);
    &GATE
}
