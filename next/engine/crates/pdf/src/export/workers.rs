//! Runs independent export jobs and returns their results in input order.

use crate::memory;

/// `parallel`, with each job holding `cost(i)` of a shared `budget` while it runs (large
/// images decode one at a time instead of all at once).
pub(super) fn parallel_budget<T: Send>(n: usize, threads: usize, budget: u64, cost: impl Fn(usize) -> u64 + Sync, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let budget = memory::Budget::new(budget);
    parallel(n, threads, |i| budget.run(cost(i), || f(i)))
}

/// Runs `f` over `0..n` on up to `threads` workers; results in index order.
pub(super) fn parallel<T: Send>(n: usize, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    parallel_with_state(n, threads, || (), |_, i| f(i))
}

pub(super) fn parallel_with_state<T: Send, S>(n: usize, threads: usize, init: impl Fn() -> S + Sync, f: impl Fn(&mut S, usize) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = threads.clamp(1, n.max(1));
    let mut slots: Vec<Option<T>> = (0..n).map(|_| None).collect();
    let results = std::sync::Mutex::new(Vec::with_capacity(n));
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                let mut state = init();
                let mut local = Vec::new();
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    local.push((i, f(&mut state, i)));
                }
                results.lock().expect("PDF worker/cache lock is not poisoned").extend(local);
            });
        }
    });
    for (i, v) in results.into_inner().expect("PDF worker result lock is not poisoned") {
        slots[i] = Some(v);
    }
    slots.into_iter().map(|s| s.expect("worker result")).collect()
}
