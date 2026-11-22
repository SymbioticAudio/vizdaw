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
                let entity = cx.entity();
                window.on_window_should_close(cx, move |_, cx| {
                    entity.update(cx, |v, cx| v.close_editors(cx));
                    true
                });
                cx.activate(true);
            })
            .ok();
        let args: Vec<String> = std::env::args().collect();
        if let Some(i) = args.iter().position(|a| a == "--control")
            && let Some(path) = args.get(i + 1)
            && let Err(e) = gpui_spike::control::start(std::path::Path::new(path), window, cx)
        {
            eprintln!("{e}");
        }
    });
}
