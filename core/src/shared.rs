//! Work shared among a few threads.

use std::panic::resume_unwind;
use std::thread::{self, ScopedJoinHandle};

/// How many threads work at most.
pub const HANDS: usize = 4;

/// All that the work puts out for the items, in their order. Each thread takes at least `least` items, so little work
/// stays on one.
pub fn shared<T: Sync, R: Send>(items: &[T], least: usize, work: impl Fn(&T, &mut Vec<R>) + Sync) -> Vec<R> {
    let hands = (items.len() / least).clamp(1, HANDS);
    let mut parts = items.chunks(items.len().div_ceil(hands).max(1));
    let all = |part: &[T]| {
        let mut out = Vec::with_capacity(part.len());
        part.iter().for_each(|item| work(item, &mut out));
        out
    };
    let (all, ours) = (&all, parts.next().unwrap_or_default());
    thread::scope(|scope| {
        let others: Vec<_> = parts.map(|part| scope.spawn(move || all(part))).collect();
        let mut out = all(ours);
        // What fails on another thread fails here too.
        let done = |other: ScopedJoinHandle<'_, Vec<R>>| other.join().unwrap_or_else(|failure| resume_unwind(failure));
        let others: Vec<Vec<R>> = others.into_iter().map(done).collect();
        out.reserve_exact(others.iter().map(Vec::len).sum());
        others.into_iter().for_each(|mut other| out.append(&mut other));
        out
    })
}
