use gpui::{
    App, AppContext, Application, Bounds, Focusable, WindowBounds, WindowOptions, px, size,
};
use gpui_spike::shell::{self, SpikeWindow};

fn main() {
    Application::new().run(|cx: &mut App| {
        shell::install(cx);
        let bounds = Bounds::centered(None, size(px(1400.), px(800.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| SpikeWindow::new(window, cx)),
            )
            .expect("open window");
        window
            .update(cx, |view, window, cx| {
                window.focus(&view.focus_handle(cx));
                cx.activate(true);
            })
            .ok();
    });
}
