use gpui::TestAppContext;
use gpui_spike::meters::MeterFeed;
use gpui_spike::mixer::{Mixer, STRIPS};

#[gpui::test]
fn each_frame_reads_every_strip(cx: &mut TestAppContext) {
    let feed = MeterFeed::with_cells(STRIPS);
    for c in feed.cells.iter() {
        c.hold(0.5, 0.5);
    }
    let f = feed.clone();
    let (view, cx) = cx.add_window_view(move |_, _| Mixer::new(f));
    cx.run_until_parked();
    for i in 0..STRIPS {
        assert_eq!(feed.read(i), (0.0, 0.0), "strip {i} not read by the frame");
    }
    let shown = view.read_with(cx, |m, _| m.level(STRIPS - 1));
    assert_eq!(shown, (0.5, 0.5));
}
