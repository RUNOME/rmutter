//! Workspaces that appear when they are needed and go away when they are empty.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Previous,
    Next,
    First,
    Last,
}

/// There is always one to go to from the first.
const MIN_COUNT: usize = 2;

/// Counts the workspaces and remembers which one is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspaces {
    count: usize,
    active: usize,
}

impl Default for Workspaces {
    fn default() -> Self {
        Self {
            count: MIN_COUNT,
            active: 0,
        }
    }
}

impl Workspaces {
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn active(&self) -> usize {
        self.active
    }

    /// Shows a workspace and returns whether that changed anything.
    pub fn activate(&mut self, index: usize) -> bool {
        let index = index.min(self.count - 1);
        let has_changed = index != self.active;
        self.active = index;
        has_changed
    }

    pub fn neighbor(&self, step: Step) -> Option<usize> {
        match step {
            Step::Previous => self.active.checked_sub(1),
            Step::Next => Some(self.active + 1).filter(|index| *index < self.count),
            Step::First => Some(0).filter(|index| *index != self.active),
            Step::Last => Some(self.count - 1).filter(|index| *index != self.active),
        }
    }

    /// Drops empty workspaces and keeps one empty workspace at the end.
    ///
    /// Takes the workspace of every window and returns the new number of each old workspace.
    pub fn tidy(&mut self, occupied: &[usize]) -> Vec<usize> {
        let last_used = occupied.iter().copied().max();
        let old_count = self.count.max(last_used.map_or(0, |index| index + 1));
        let mut new_numbers = Vec::with_capacity(old_count);
        let mut kept = 0;
        for index in 0..old_count {
            new_numbers.push(kept);
            let is_occupied = occupied.contains(&index);
            let is_shown_between_others = index == self.active && last_used.is_some_and(|last| last > index);
            if is_occupied || is_shown_between_others {
                kept += 1;
            }
        }
        self.active = if kept == 0 {
            self.active.min(MIN_COUNT - 1)
        } else {
            new_numbers.get(self.active).copied().unwrap_or(kept)
        };
        self.count = MIN_COUNT.max(kept + 1);
        new_numbers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(count: usize, active: usize) -> Workspaces {
        Workspaces { count, active }
    }

    #[test]
    fn the_ends_are_one_step_away_unless_one_is_there() {
        let middle = with(4, 1);
        assert_eq!(middle.neighbor(Step::First), Some(0));
        assert_eq!(middle.neighbor(Step::Last), Some(3));
        assert_eq!(with(4, 3).neighbor(Step::Last), None);
        assert_eq!(with(1, 0).neighbor(Step::First), None);
    }

    #[test]
    fn an_empty_workspace_follows_the_last_window() {
        let mut workspaces = Workspaces::default();
        workspaces.tidy(&[0]);
        assert_eq!(workspaces, with(2, 0));
    }

    #[test]
    fn closing_the_last_window_leaves_two_workspaces() {
        let mut workspaces = with(3, 0);
        workspaces.tidy(&[]);
        assert_eq!(workspaces, with(MIN_COUNT, 0));
    }

    #[test]
    fn the_second_workspace_can_be_shown_while_both_are_empty() {
        let mut workspaces = Workspaces::default();
        assert!(workspaces.activate(1));
        workspaces.tidy(&[]);
        assert_eq!(workspaces, with(MIN_COUNT, 1));
    }

    #[test]
    fn an_empty_workspace_in_the_middle_goes_away() {
        let mut workspaces = with(4, 2);
        let new_numbers = workspaces.tidy(&[0, 2]);
        assert_eq!(new_numbers, [0, 1, 1, 2]);
        assert_eq!(workspaces, with(3, 1));
    }

    #[test]
    fn the_shown_workspace_stays_even_when_empty() {
        let mut workspaces = with(3, 0);
        let new_numbers = workspaces.tidy(&[1]);
        assert_eq!(new_numbers, [0, 1, 2]);
        assert_eq!(workspaces, with(3, 0));
    }

    #[test]
    fn neighbors_stop_at_the_ends() {
        assert_eq!(with(2, 0).neighbor(Step::Previous), None);
        assert_eq!(with(2, 0).neighbor(Step::Next), Some(1));
        assert_eq!(with(2, 1).neighbor(Step::Next), None);
    }
}
