//! # The gate's step grid
//!
//! A row of squares across the top of the play window, one per step of key
//! 7's gate pattern, the way drum machines and gate plugins show a rhythm.
//! Clicking a square cycles it through rest → pulse → hold → rest, and the
//! change is heard on the gate's next pass.
//!
//! The grid keeps the pattern valid as you click, so it can always be
//! played: a hold only exists right after a pulse or another hold, so
//! clicking a square that has a rest (or nothing) before it skips the
//! hold, and turning a square into a rest makes a hold that followed it
//! into a pulse of its own.

use crate::fx::gate::Pattern;
use crate::tempo::Division;

pub struct StepGrid {
    /// One of `x` (pulse), `-` (hold) or `.` (rest) per step.
    cells: Vec<char>,
    step: Division,
}

impl StepGrid {
    /// A grid showing a pattern, which must already be valid.
    pub fn new(pattern: &str, step: Division) -> Self {
        Self { cells: pattern.chars().filter(|c| !c.is_whitespace()).collect(), step }
    }

    pub fn cells(&self) -> &[char] {
        &self.cells
    }

    /// The pattern as text, e.g. `"xxx-xxx-xxx-xxx-"`.
    pub fn text(&self) -> String {
        self.cells.iter().collect()
    }

    pub fn pattern(&self) -> Pattern {
        Pattern::parse(&self.text(), self.step).expect("the grid only ever holds valid patterns")
    }

    /// Advance square `i` to its next state; see the module docs.
    pub fn click(&mut self, i: usize) {
        let Some(&cell) = self.cells.get(i) else { return };
        let can_hold = i > 0 && self.cells[i - 1] != '.';
        self.cells[i] = match cell {
            '.' => 'x',
            'x' if can_hold => '-',
            _ => '.',
        };
        if self.cells[i] == '.'
            && let Some(next) = self.cells.get_mut(i + 1)
            && *next == '-'
        {
            *next = 'x';
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempo::div;

    fn grid(p: &str) -> StepGrid {
        StepGrid::new(p, div(1, 16))
    }

    #[test]
    fn clicking_cycles_rest_pulse_hold() {
        let mut g = grid("x...");
        g.click(1);
        assert_eq!(g.text(), "xx..");
        g.click(1);
        assert_eq!(g.text(), "x-..");
        g.click(1);
        assert_eq!(g.text(), "x...");
    }

    #[test]
    fn a_hold_needs_something_to_hold() {
        let mut g = grid("x...");
        g.click(0); // the first step can't hold: pulse goes straight to rest
        assert_eq!(g.text(), "....");
        let mut g = grid("x.x.");
        g.click(2); // after a rest: same
        assert_eq!(g.text(), "x...");
    }

    #[test]
    fn resting_a_pulse_frees_the_hold_after_it() {
        let mut g = grid("x--.");
        g.click(0);
        assert_eq!(g.text(), ".x-.", "the hold after it becomes a pulse, still holding into the next");
        assert!(g.pattern() == Pattern::parse(".x-.", div(1, 16)).unwrap());
    }

    #[test]
    fn every_click_leaves_a_playable_pattern() {
        let mut g = grid("x-x.xx-.");
        for i in [3, 1, 0, 6, 6, 2, 5, 5, 5, 0, 1, 7, 4] {
            g.click(i);
            let _ = g.pattern(); // panics if invalid
        }
    }
}
