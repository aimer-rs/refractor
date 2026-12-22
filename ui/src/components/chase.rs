//! A value that follows a target it is told of now and then: how far a progress bar is filled and the number beside it.
//!
//! A server reports its progress in bursts, with stalls between them, and a bar that goes where it is told goes there in jumps. The
//! value here eases toward the target the way a quantity that is pulled toward it does: it moves in proportion to how far it is, so it
//! is quick when far and slow when near, and never stops with a jerk. A new target does not start the motion over: the value it has
//! reached is where it goes on from, so a steady stream of small reports is a steady glide.

use aimer::animation::{AnimationController, curves};
use aimer::time::Duration;

/// How long the value takes to cover most of the way, in seconds: after this long it is within 37% of where it started from the target,
/// as a quantity pulled toward it is after one time constant.
pub const TIME_CONSTANT: f32 = 0.4;
/// How many time constants one glide lasts. Past this the value is as good as there, and is put there.
const SPAN: f32 = 5.0;
/// How long a glide lasts.
pub const GLIDE: Duration = Duration::from_millis((TIME_CONSTANT * SPAN * 1000.0) as u64);
/// How far back a target may be before it is a new thing and not a step back of the old one: the value goes to it at once.
const RESTART_GAP: f32 = 0.15;
/// How near a target is that the value is put there and does not glide to it.
const CLOSE: f32 = 0.002;

/// Where a glide from `from` to `to` is at `progress`, `0.0` at its start and `1.0` at its end, which is `to` itself.
pub fn glide(from: f32, to: f32, progress: f32) -> f32 {
    let progress = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        1.0
    };
    // The share of the way that is covered: the exponential approach, made to arrive exactly at the end of the span.
    let covered = (1.0 - (-SPAN * progress).exp()) / (1.0 - (-SPAN).exp());
    from + (to - from) * covered
}

/// A value that glides to the targets it is given, kept in step with a controller that a widget animates by.
pub struct Chaser {
    from: f32,
    to: f32,
    controller: AnimationController,
}

impl Chaser {
    /// A value at `value`, going nowhere.
    pub fn new(value: f32) -> Self {
        let controller = AnimationController::new(GLIDE, curves::LINEAR);
        controller.set_value(1.0);
        Self {
            from: value,
            to: value,
            controller,
        }
    }

    /// The controller that is moving, which a widget draws by: its value is how far the glide is.
    pub fn controller(&self) -> AnimationController {
        self.controller.clone()
    }

    /// Where the glide goes from and to.
    pub fn span(&self) -> (f32, f32) {
        (self.from, self.to)
    }

    /// Where the value is now.
    pub fn value(&self) -> f32 {
        glide(self.from, self.to, self.controller.value())
    }

    /// Where it goes now. A target a little behind the value is not followed, since a server's report may step back by a rounding, and
    /// the bar does not move backward for it; one far behind is a new beginning, and the value is there at once.
    pub fn retarget(&mut self, target: f32) {
        if !target.is_finite() || target == self.to {
            return;
        }
        let now = self.value();
        if target < now {
            if now - target > RESTART_GAP {
                self.put(target);
            }
            return;
        }
        if target - now <= CLOSE {
            self.put(target);
            return;
        }
        // The glide goes on from where the value is, and not from where the last one began.
        self.from = now;
        self.to = target;
        self.controller.reset();
        self.controller.forward_from_first_tick();
    }

    /// Puts the value at `value`, going nowhere.
    fn put(&mut self, value: f32) {
        self.from = value;
        self.to = value;
        self.controller.set_value(1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-4;

    #[test]
    fn a_glide_starts_at_its_start_and_ends_exactly_at_its_target_and_never_leaves_between() {
        assert_eq!(glide(0.2, 0.8, 0.0), 0.2);
        assert!((glide(0.2, 0.8, 1.0) - 0.8).abs() < EPS);
        let mut last = 0.2;
        for step in 1..=100 {
            let at = glide(0.2, 0.8, step as f32 / 100.0);
            assert!(at >= last && at <= 0.8 + EPS, "{at}");
            last = at;
        }
        // It is the same going down.
        assert!(glide(0.8, 0.2, 0.5) < 0.8 && glide(0.8, 0.2, 0.5) > 0.2);
    }

    #[test]
    fn a_glide_is_quick_at_first_and_slows_as_it_arrives() {
        let early = glide(0.0, 1.0, 0.1) - glide(0.0, 1.0, 0.0);
        let late = glide(0.0, 1.0, 1.0) - glide(0.0, 1.0, 0.9);
        assert!(early > 5.0 * late, "{early} against {late}");
    }

    #[test]
    fn what_is_not_a_progress_is_the_end_and_a_progress_out_of_range_is_kept_in_it() {
        assert!((glide(0.0, 1.0, f32::NAN) - 1.0).abs() < EPS);
        assert_eq!(glide(0.0, 1.0, -3.0), 0.0);
        assert!((glide(0.0, 1.0, 9.0) - 1.0).abs() < EPS);
    }

    #[test]
    fn a_new_chaser_is_where_it_was_told_and_going_nowhere() {
        let chaser = Chaser::new(0.3);
        assert_eq!(chaser.value(), 0.3);
        assert_eq!(chaser.span(), (0.3, 0.3));
    }

    #[test]
    fn a_target_ahead_is_glided_to_from_where_the_value_is_and_not_from_where_the_last_glide_began()
    {
        let mut chaser = Chaser::new(0.0);
        chaser.retarget(0.5);
        assert_eq!(chaser.span(), (0.0, 0.5));
        // Halfway through the glide, the value is part of the way.
        chaser.controller().set_value(0.4);
        let here = chaser.value();
        assert!(here > 0.0 && here < 0.5);
        chaser.retarget(0.9);
        assert!(
            (chaser.span().0 - here).abs() < EPS,
            "it goes on from where it is: {:?}",
            chaser.span()
        );
        assert_eq!(chaser.span().1, 0.9);
    }

    #[test]
    fn a_target_a_little_behind_is_not_followed_and_one_far_behind_is_a_new_beginning() {
        let mut chaser = Chaser::new(0.0);
        chaser.retarget(0.6);
        chaser.controller().set_value(1.0);
        assert!((chaser.value() - 0.6).abs() < EPS);
        chaser.retarget(0.55);
        assert!(
            (chaser.value() - 0.6).abs() < EPS,
            "a step back of a rounding is passed over"
        );
        assert!(chaser.span().1 >= 0.6 - EPS, "{:?}", chaser.span());
        chaser.retarget(0.1);
        assert!(
            (chaser.value() - 0.1).abs() < EPS,
            "a new beginning is there at once"
        );
        assert_eq!(chaser.span(), (0.1, 0.1));
    }

    #[test]
    fn a_target_where_the_value_is_or_that_is_not_a_number_changes_nothing() {
        let mut chaser = Chaser::new(0.4);
        chaser.retarget(0.4);
        assert_eq!(chaser.span(), (0.4, 0.4));
        chaser.retarget(f32::NAN);
        chaser.retarget(f32::INFINITY);
        assert_eq!(chaser.span(), (0.4, 0.4));
        assert_eq!(chaser.value(), 0.4);
    }

    #[test]
    fn a_small_gap_is_closed_at_once_instead_of_gliding_for_a_whole_span() {
        let mut chaser = Chaser::new(0.5);
        chaser.retarget(0.5001);
        assert_eq!(chaser.span(), (0.5001, 0.5001));
    }
}
