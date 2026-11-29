//! The spinner shown while something is going on (the language server works, a toast is loading), rendered by Aimer's native
//! Lottie player.

use std::sync::Arc;

use aimer::lottie::{Composition, Lottie, LottieScene};
use aimer::{State, StateView, StatefulWidget, Widget};

thread_local! {
    /// The animation, which is parsed once.
    static SCENE: Arc<LottieScene> = {
        let composition = Composition::parse(include_str!("../../../assets/animations/loading.json")).expect("the animation of the spinner is a Lottie document");
        Arc::new(LottieScene::new(composition))
    };
}

/// A spinner `size` logical pixels across.
#[derive(Clone, StatefulWidget)]
pub struct Spinner {
    size: f32,
}

impl Spinner {
    pub fn new(size: u32) -> Self {
        Self { size: size as f32 }
    }
}

struct SpinnerState {
    size: f32,
}

impl State<Spinner> for SpinnerState {
    fn create(widget: Spinner) -> Self {
        Self { size: widget.size }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.size = new.size;
    }

    fn build(this: StateView<Self>, _ctx: &aimer::BuildContext) -> impl Widget {
        let scene = SCENE.with(Arc::clone);
        Lottie::new()
            .width(this.size)
            .height(this.size)
            .playing(true)
            .animation(scene)
    }
}
