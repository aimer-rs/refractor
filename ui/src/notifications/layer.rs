//! Puts the toasts, and the notification center when it is open, over what the window shows.

use aimer::{
    AnyWidget, BuildContext, ChildBuilder, ProviderContext, Stack, State, StateView,
    StatefulWidget, Widget, ZeroSizedBox,
};
use refractor_workspace::workspace::Workspace;

use super::center::NotificationCenter;
use super::toast_layer::ToastLayer;

/// Wraps its child: the notifications are over it, wherever the window is (the editor, or the list of workspaces).
#[derive(Clone, StatefulWidget)]
pub struct NotificationLayer {
    child: ChildBuilder,
}

impl NotificationLayer {
    pub fn new(child: impl Widget + 'static) -> Self {
        Self {
            child: ChildBuilder::from_widget(child),
        }
    }
}

struct NotificationLayerState {
    child: ChildBuilder,
}

impl State<NotificationLayer> for NotificationLayerState {
    fn create(widget: NotificationLayer) -> Self {
        Self {
            child: widget.child,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let open = ctx.select::<Workspace, bool>(|space| space.notifications_open);
        let center: AnyWidget = if open {
            NotificationCenter.boxed()
        } else {
            ZeroSizedBox.boxed()
        };
        Stack::new()
            .add_child(AnyWidget::from(this.child.clone().boxed()))
            .add_child(ToastLayer)
            .add_child(center)
    }
}
