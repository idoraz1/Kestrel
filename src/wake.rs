//! Lets background work repaint the window it was started from. (egui's own
//! `request_repaint` from another thread always wakes the main window, which
//! would leave a chat opened in its own window waiting.)

#[derive(Clone)]
pub struct Wake {
    ctx: egui::Context,
    id: egui::ViewportId,
}

impl Wake {
    /// The window being drawn right now.
    pub fn of(ctx: &egui::Context) -> Wake {
        Wake::window(ctx, ctx.viewport_id())
    }

    pub fn window(ctx: &egui::Context, id: egui::ViewportId) -> Wake {
        Wake { ctx: ctx.clone(), id }
    }

    pub fn request_repaint(&self) {
        self.ctx.request_repaint_of(self.id);
    }
}
