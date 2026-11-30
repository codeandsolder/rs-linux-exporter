use crate::collection::CollectionReport;
use crate::runtime::debug_enabled;
use std::io;
use std::panic::{UnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Each collector has one refresh in flight. Limit concurrent external commands
// per refresh independently of the size of the configured target list/tailnet.
const MAX_CONCURRENT_PROBES_PER_REFRESH: usize = 8;

pub struct IntervalGate {
    last_attempt: Option<Instant>,
}

impl IntervalGate {
    pub const fn new() -> Self {
        Self { last_attempt: None }
    }

    pub fn due(&mut self, interval: Duration) -> bool {
        self.due_at(interval, Instant::now())
    }

    fn due_at(&mut self, interval: Duration, now: Instant) -> bool {
        if self
            .last_attempt
            .is_some_and(|last| now.saturating_duration_since(last) < interval)
        {
            return false;
        }
        self.last_attempt = Some(now);
        true
    }
}

struct CompletedRefresh<T> {
    result: Result<T, String>,
    unix_seconds: f64,
}

struct RefreshPoll<T> {
    completed: Option<CompletedRefresh<T>>,
    refreshing: bool,
    should_start: bool,
}

/// A single-producer, single-consumer handoff. The Prometheus registry owns
/// the published metrics; a completed snapshot need not be cloned or kept
/// after the next serialized scrape applies it.
pub struct RefreshState<T> {
    refreshing: bool,
    last_completion: Option<Instant>,
    pending: Option<CompletedRefresh<T>>,
}

impl<T> RefreshState<T> {
    pub const fn new() -> Self {
        Self {
            refreshing: false,
            last_completion: None,
            pending: None,
        }
    }

    fn begin_scrape_at(&mut self, interval: Duration, now: Instant) -> RefreshPoll<T> {
        let due = self
            .last_completion
            .is_none_or(|last| now.saturating_duration_since(last) >= interval);
        let should_start = due && !self.refreshing;
        if should_start {
            self.refreshing = true;
        }
        RefreshPoll {
            completed: self.pending.take(),
            refreshing: self.refreshing,
            should_start,
        }
    }

    fn finish_at(&mut self, result: Result<T, String>, unix_seconds: f64, now: Instant) {
        self.pending = Some(CompletedRefresh {
            result,
            unix_seconds,
        });
        self.mark_finished_at(now);
    }

    const fn mark_finished_at(&mut self, now: Instant) {
        self.last_completion = Some(now);
        self.refreshing = false;
    }
}

fn spawn_refresh<T, F>(
    state: &'static Mutex<RefreshState<T>>,
    name: &'static str,
    task: F,
) -> io::Result<JoinHandle<()>>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + UnwindSafe + 'static,
{
    thread::Builder::new().name(name.to_owned()).spawn(move || {
        // A failed worker must release the in-flight reservation, even when
        // a dependency panics instead of returning an error.
        let result = catch_unwind(task).unwrap_or_else(|_| Err(format!("{name} refresh panicked")));
        let unix_seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |duration| duration.as_secs_f64());
        state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finish_at(result, unix_seconds, Instant::now());
    })
}

/// Poll one background refresh from the serialized scrape path. Only prepare
/// owned worker inputs when a refresh is due, and apply each result once.
/// A failed refresh leaves the previous published metric series untouched.
pub fn poll_background<T, F>(
    state: &'static Mutex<RefreshState<T>>,
    interval: Duration,
    name: &'static str,
    prepare: impl FnOnce() -> F,
    apply: impl FnOnce(T, f64) -> CollectionReport,
) -> (CollectionReport, bool)
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + UnwindSafe + 'static,
{
    let RefreshPoll {
        completed,
        mut refreshing,
        should_start,
    } = state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .begin_scrape_at(interval, Instant::now());
    let mut report = CollectionReport::success();
    if should_start {
        match spawn_refresh(state, name, prepare()) {
            Ok(_worker) => {}
            Err(error) => {
                // Spawn failure is reported by this scrape, not queued for a
                // second report. Back off for the normal refresh interval.
                state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .mark_finished_at(Instant::now());
                refreshing = false;
                eprintln!("{name}: failed to start refresh worker: {error}");
                report.record_error();
            }
        }
    }
    if let Some(completed) = completed {
        match completed.result {
            Ok(snapshot) => report.merge(apply(snapshot, completed.unix_seconds)),
            Err(error) => {
                if debug_enabled() {
                    eprintln!("{name}: {error}");
                }
                report.record_error();
            }
        }
    }
    (report, refreshing)
}

/// Dynamically distribute work over a bounded number of scoped threads.
/// Borrow the collector's settings, move input items to their worker, and
/// restore input order without allocating a thread for every target.
pub fn bounded_probe_map<I, R>(
    items: I,
    map: impl Fn(I::Item) -> R + Sync,
) -> Result<Vec<R>, String>
where
    I: IntoIterator,
    I::IntoIter: ExactSizeIterator + Send,
    I::Item: Send,
    R: Send,
{
    let items = items.into_iter();
    let count = items.len();
    let queue = Mutex::new(items.enumerate());
    let workers = count.min(MAX_CONCURRENT_PROBES_PER_REFRESH);
    thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        let mut failure = None;
        for _ in 0..workers {
            match thread::Builder::new().spawn_scoped(scope, || {
                let mut results = Vec::new();
                loop {
                    // Drop the queue lock before running any external work.
                    let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                    let Some((index, item)) = next else { break };
                    results.push((index, map(item)));
                }
                results
            }) {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    failure = Some(format!("spawn probe worker: {error}"));
                    break;
                }
            }
        }
        let mut results = Vec::with_capacity(count);
        for handle in handles {
            match handle.join() {
                Ok(mut part) => results.append(&mut part),
                Err(_) => {
                    let _first_error =
                        failure.get_or_insert_with(|| "probe worker panicked".to_owned());
                }
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        results.sort_unstable_by_key(|(index, _)| *index);
        Ok(results.into_iter().map(|(_, result)| result).collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn interval_gate_is_due_at_exact_boundary() {
        let mut gate = IntervalGate::new();
        let start = Instant::now();
        let interval = Duration::from_secs(30);

        assert!(gate.due_at(interval, start));
        assert!(!gate.due_at(interval, start + Duration::from_secs(29)));
        assert!(gate.due_at(interval, start + interval));
    }

    #[test]
    fn refresh_moves_non_clone_snapshot_exactly_once_and_coalesces() {
        struct Snapshot(u32);
        let mut state = RefreshState::<Snapshot>::new();
        let start = Instant::now();
        let interval = Duration::from_secs(30);

        let first = state.begin_scrape_at(interval, start);
        assert!(first.should_start);
        assert!(first.refreshing);
        assert!(first.completed.is_none());

        let running = state.begin_scrape_at(interval, start + Duration::from_secs(1));
        assert!(!running.should_start);
        assert!(running.refreshing);

        state.finish_at(Ok(Snapshot(7)), 123.0, start + Duration::from_secs(2));

        let completed = state.begin_scrape_at(interval, start + Duration::from_secs(3));
        assert!(!completed.refreshing);
        assert!(!completed.should_start);
        let completion = completed.completed.expect("one completed refresh");
        assert_eq!(completion.result.expect("successful snapshot").0, 7);
        assert_eq!(completion.unix_seconds, 123.0);

        let repeated = state.begin_scrape_at(interval, start + Duration::from_secs(4));
        assert!(repeated.completed.is_none());

        let due = state.begin_scrape_at(interval, start + Duration::from_secs(32));
        assert!(due.should_start);
        assert!(due.refreshing);
        assert!(due.completed.is_none());
    }

    #[test]
    fn failed_launch_releases_reservation_and_backs_off() {
        let mut state = RefreshState::<u32>::new();
        let start = Instant::now();
        let interval = Duration::from_secs(30);
        assert!(state.begin_scrape_at(interval, start).should_start);
        state.mark_finished_at(start);
        let retry = state.begin_scrape_at(interval, start + Duration::from_secs(1));
        assert!(!retry.refreshing);
        assert!(!retry.should_start);
        assert!(
            state
                .begin_scrape_at(interval, start + interval)
                .should_start
        );
    }

    #[test]
    fn panicking_refresh_worker_releases_reservation_and_reports_failure() {
        static STATE: Mutex<RefreshState<u32>> = Mutex::new(RefreshState::new());
        let interval = Duration::from_secs(30);
        let first = STATE
            .lock()
            .expect("state")
            .begin_scrape_at(interval, Instant::now());
        assert!(first.should_start);
        let handle = spawn_refresh(&STATE, "test refresh", || panic!("test worker failure"))
            .expect("spawn worker");
        handle.join().expect("panic converted to failure");
        let completed = STATE
            .lock()
            .expect("state")
            .begin_scrape_at(interval, Instant::now());
        assert!(!completed.refreshing);
        assert!(!completed.should_start);
        let failure = completed.completed.expect("failure handed to scrape");
        assert!(
            failure
                .result
                .expect_err("panic is a failure")
                .contains("panicked")
        );
    }

    #[test]
    fn probe_map_preserves_order_and_bounds_concurrency() {
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let results = bounded_probe_map(0..64, |index| {
            let count = active.fetch_add(1, Ordering::Relaxed) + 1;
            let _previous = peak.fetch_max(count, Ordering::Relaxed);
            thread::sleep(Duration::from_millis(2));
            let _previous = active.fetch_sub(1, Ordering::Relaxed);
            index * 3
        })
        .expect("all tasks complete");
        assert_eq!(results, (0..64).map(|index| index * 3).collect::<Vec<_>>());
        assert!(peak.load(Ordering::Relaxed) <= MAX_CONCURRENT_PROBES_PER_REFRESH);
        assert_eq!(active.load(Ordering::Relaxed), 0);
        assert!(
            bounded_probe_map(0..0, |index| index)
                .expect("empty input")
                .is_empty()
        );
    }

    #[test]
    fn probe_worker_panic_is_not_silently_dropped() {
        let result = bounded_probe_map(0..16, |index| {
            assert_ne!(index, 5, "test worker failure");
            index
        });
        assert!(
            result
                .expect_err("whole refresh fails")
                .contains("panicked")
        );
    }
}
