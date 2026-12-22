//! An icon that is swapped for another by sliding: the one that leaves slides off to the left and fades, the one that comes
//! slides in from the right and appears, and the swap goes back the same way. For a field that has modes, whose mark
//! says which one it is in.

use std::time::Duration;

use aimer::animation::{AnimationController, FadeTransition, SlideTransition, curves};
use aimer::svg::StaticSvg;
use aimer::{BuildContext, Color, SizedBox, Stack, State, StateView, StatefulWidget, Widget};

use crate::components::icon::icon;

/// Shows `rest`, and `swapped` instead while `is_swapped` is true.
#[derive(Clone, StatefulWidget)]
pub struct ModeIcon {
    rest: &'static StaticSvg,
    swapped: &'static StaticSvg,
    size: u32,
    color: Color,
    is_swapped: bool,
}

impl ModeIcon {
    /// How long the swap takes: as long as the popup takes to come in, so the two never seem apart.
    pub const DURATION: Duration = Duration::from_millis(160);
    /// How far, in logical pixels, an icon is from where it rests while it is not shown.
    pub const TRAVEL: f32 = 10.0;

    pub fn new(
        rest: &'static StaticSvg,
        swapped: &'static StaticSvg,
        size: u32,
        color: Color,
        is_swapped: bool,
    ) -> Self {
        Self {
            rest,
            swapped,
            size,
            color,
            is_swapped,
        }
    }
}

struct ModeIconState {
    rest: &'static StaticSvg,
    swapped: &'static StaticSvg,
    size: u32,
    color: Color,
    is_swapped: bool,
    /// How shown the swapped icon is, from 0 (off to the right) to 1 (in its place).
    coming: AnimationController,
    /// How shown the icon at rest is, from 1 (in its place) to 0 (off to the left): always what `coming` is not.
    going: AnimationController,
}

impl ModeIconState {
    /// Slides to the swapped icon, or back, from wherever the icons are now.
    fn swap_to(&mut self, is_swapped: bool) {
        self.is_swapped = is_swapped;
        if is_swapped {
            self.coming.forward();
            self.going.reverse();
        } else {
            self.coming.reverse();
            self.going.forward();
        }
        aimer::events::window::request_animation_frame();
    }
}

impl State<ModeIcon> for ModeIconState {
    fn create(widget: ModeIcon) -> Self {
        let controller = || AnimationController::new(ModeIcon::DURATION, curves::EASE_OUT);
        let (coming, going) = (controller(), controller());
        // It starts in the mode it is made in: the slide is for a change of mode, not for the first sight of it.
        coming.set_value(if widget.is_swapped { 1.0 } else { 0.0 });
        going.set_value(if widget.is_swapped { 0.0 } else { 1.0 });
        Self {
            rest: widget.rest,
            swapped: widget.swapped,
            size: widget.size,
            color: widget.color,
            is_swapped: widget.is_swapped,
            coming,
            going,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.rest = new.rest;
        self.swapped = new.swapped;
        self.size = new.size;
        self.color = new.color;
        if new.is_swapped != self.is_swapped {
            self.swap_to(new.is_swapped);
        }
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let travel = ModeIcon::TRAVEL;
        let leaving = SlideTransition::new(
            this.going.clone(),
            (-travel, 0.0),
            FadeTransition::new(this.going.clone(), icon(this.rest, this.size, this.color)),
        );
        let arriving = SlideTransition::new(
            this.coming.clone(),
            (travel, 0.0),
            FadeTransition::new(
                this.coming.clone(),
                icon(this.swapped, this.size, this.color),
            ),
        );
        SizedBox::new()
            .width(this.size)
            .height(this.size)
            .box_child(
                // Both are as big as the box, so they lie one over the other.
                Stack::new().children([leaving.boxed(), arriving.boxed()]),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::Icons;

    fn state(is_swapped: bool) -> ModeIconState {
        ModeIconState::create(ModeIcon::new(
            Icons::TERMINAL,
            Icons::FAST_FORWARD,
            13,
            Color::Transparent,
            is_swapped,
        ))
    }

    #[test]
    fn it_starts_in_the_mode_it_is_made_in_without_sliding() {
        let rest = state(false);
        assert_eq!((rest.coming.value(), rest.going.value()), (0.0, 1.0));
        assert!(!rest.coming.is_animating() && !rest.going.is_animating());
        let swapped = state(true);
        assert_eq!((swapped.coming.value(), swapped.going.value()), (1.0, 0.0));
        assert!(!swapped.coming.is_animating() && !swapped.going.is_animating());
    }

    #[test]
    fn a_change_of_mode_slides_one_in_while_the_other_slides_out_and_back_again() {
        let mut shown = state(false);
        shown.adopt_config_from(state(true));
        assert!(shown.is_swapped);
        assert!(shown.coming.is_animating() && shown.going.is_animating());
        assert_eq!(
            shown.coming.status(),
            aimer::animation::AnimationStatus::Forward
        );
        assert_eq!(
            shown.going.status(),
            aimer::animation::AnimationStatus::Reverse
        );

        shown.adopt_config_from(state(false));
        assert!(!shown.is_swapped);
        assert_eq!(
            shown.coming.status(),
            aimer::animation::AnimationStatus::Reverse
        );
        assert_eq!(
            shown.going.status(),
            aimer::animation::AnimationStatus::Forward
        );
    }

    #[test]
    fn the_same_mode_again_does_not_start_a_slide() {
        let mut shown = state(false);
        shown.adopt_config_from(state(false));
        assert!(!shown.coming.is_animating() && !shown.going.is_animating());
    }
}
