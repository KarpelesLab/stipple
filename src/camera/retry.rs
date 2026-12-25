//! Asking again, for a while, when the system turns the camera away for a
//! reason that clears by itself (Android's camera service, just as the app
//! comes to the front: see `android.rs`).

use std::time::Duration;

/// The first pause between tries; each pause after is twice the last, up to
/// [`MAX_PAUSE`].
const FIRST_PAUSE: Duration = Duration::from_millis(50);
const MAX_PAUSE: Duration = Duration::from_millis(400);

/// Run `attempt` until it succeeds, fails with an error `clears` says won't
/// clear by itself, or `budget` has passed by `elapsed` (counted from the
/// first try), pausing with `pause` between tries. The last error is the
/// answer when it doesn't succeed. `again` hears each error about to be
/// tried again, with the number of the try that failed (from 1).
pub(crate) fn retry<T, E>(
    budget: Duration,
    mut attempt: impl FnMut() -> Result<T, E>,
    clears: impl Fn(&E) -> bool,
    mut elapsed: impl FnMut() -> Duration,
    mut pause: impl FnMut(Duration),
    mut again: impl FnMut(&E, u32),
) -> Result<T, E> {
    let mut wait = FIRST_PAUSE;
    let mut tries = 0u32;
    loop {
        tries += 1;
        let err = match attempt() {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        let spent = elapsed();
        if !clears(&err) || spent >= budget {
            return Err(err);
        }
        again(&err, tries);
        pause(wait.min(budget - spent));
        wait = (wait * 2).min(MAX_PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// `retry` on a clock that only moves when it pauses (and by `cost` per
    /// try), with `answers` as the tries' results in turn (the last one
    /// repeated); the result, the tries made and the pauses taken.
    fn run(
        budget_ms: u64,
        cost_ms: u64,
        answers: &[Result<(), i32>],
    ) -> (Result<(), i32>, usize, Vec<u64>) {
        let now = Cell::new(Duration::ZERO);
        let tries = Cell::new(0usize);
        let mut pauses = Vec::new();
        let result = retry(
            Duration::from_millis(budget_ms),
            || {
                let i = tries.get();
                tries.set(i + 1);
                now.set(now.get() + Duration::from_millis(cost_ms));
                answers[i.min(answers.len() - 1)]
            },
            |&e| e == -1,
            || now.get(),
            |d| {
                pauses.push(d.as_millis() as u64);
                now.set(now.get() + d);
            },
            |_, _| {},
        );
        (result, tries.get(), pauses)
    }

    #[test]
    fn a_refusal_that_clears_is_asked_again_until_it_opens() {
        let (result, tries, pauses) = run(2000, 0, &[Err(-1), Err(-1), Err(-1), Ok(())]);
        assert_eq!(result, Ok(()));
        assert_eq!(tries, 4);
        assert_eq!(pauses, [50, 100, 200]);
    }

    #[test]
    fn a_refusal_that_wont_clear_fails_at_once() {
        let (result, tries, pauses) = run(2000, 0, &[Err(-2), Ok(())]);
        assert_eq!(result, Err(-2));
        assert_eq!(tries, 1);
        assert!(pauses.is_empty());
        // Nor after one that would have.
        let (result, tries, _) = run(2000, 0, &[Err(-1), Err(-2), Ok(())]);
        assert_eq!(result, Err(-2));
        assert_eq!(tries, 2);
    }

    #[test]
    fn it_gives_up_after_the_budget_with_the_last_refusal() {
        // Pauses double up to 400 ms, and the last one stops at the budget.
        let (result, tries, pauses) = run(2000, 0, &[Err(-1)]);
        assert_eq!(result, Err(-1));
        assert_eq!(pauses, [50, 100, 200, 400, 400, 400, 400, 50]);
        assert_eq!(tries, pauses.len() + 1);
        // Tries that take time themselves (the camera service waits up to
        // 300 ms for the app to count as active) count against it too.
        let (result, tries, pauses) = run(2000, 300, &[Err(-1)]);
        assert_eq!(result, Err(-1));
        assert_eq!(pauses, [50, 100, 200, 400]);
        assert_eq!(tries, 5);
    }
}
