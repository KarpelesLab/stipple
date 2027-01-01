//! UIKit can deactivate an app while its window stays key, or make
//! another window key while the app stays active. Both conditions
//! matter for keyboard focus. UIKit sends the changes in either order.

#[derive(Clone, Copy)]
pub(super) struct Focus {
    active: bool,
    key: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Active(bool),
    Key(bool),
}

impl Focus {
    pub(super) const fn new(active: bool, key: bool) -> Self {
        Self { active, key }
    }

    pub(super) fn focused(self) -> bool {
        self.active && self.key
    }

    pub(super) fn update(&mut self, change: Change) -> Option<bool> {
        let was = self.focused();
        match change {
            Change::Active(active) => self.active = active,
            Change::Key(key) => self.key = key,
        }
        let now = self.focused();
        (was != now).then_some(now)
    }
}

#[cfg(test)]
mod tests {
    use super::{Change::*, Focus};

    #[test]
    fn notifications_in_either_order_produce_one_change() {
        for changes in [
            [Key(true), Active(true), Key(false), Active(false)],
            [Active(true), Key(true), Active(false), Key(false)],
        ] {
            let mut focus = Focus::new(false, false);
            assert_eq!(
                changes.map(|c| focus.update(c)),
                [None, Some(true), Some(false), None]
            );
        }
    }

    #[test]
    fn an_interruption_and_a_temporary_key_window_are_independent() {
        let mut focus = Focus::new(true, true);
        assert_eq!(focus.update(Active(false)), Some(false));
        assert_eq!(focus.update(Active(false)), None);
        assert_eq!(focus.update(Active(true)), Some(true));
        assert_eq!(focus.update(Key(false)), Some(false));
        assert_eq!(focus.update(Active(false)), None);
        assert_eq!(focus.update(Active(true)), None);
        assert_eq!(focus.update(Key(true)), Some(true));
    }
}
