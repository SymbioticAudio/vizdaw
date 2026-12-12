//! CLAP timers through the app's pump, on every system: the one run-loop
//! path Windows has (no unix descriptors there).

use core_model::mixer::ParamId;
use std::time::{Duration, Instant};
use test_plugins::{
    PARAM_LAST_RESULT, PARAM_TIMER_FIRES, PARAM_TIMER_REGISTER, PARAM_TIMER_UNREGISTER,
};

mod common;

fn cmd(p: &mut dyn core_host::PluginInstance, id: u32, value: f64) -> f64 {
    p.set_params(&[(ParamId(u64::from(id)), value)]).unwrap();
    p.param_value(ParamId(u64::from(PARAM_LAST_RESULT)))
        .unwrap()
}

/// Pumps the run loop every 5 ms for `span`.
fn pump_for(span: Duration) {
    let t0 = Instant::now();
    while t0.elapsed() < span {
        core_host::run_loop_pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    core_host::run_loop_pump();
}

#[test]
fn a_clap_timer_fires_from_run_loop_pump() {
    let mut p = common::load("vizdaw.test.timer");
    let p = p.as_mut();
    let t = cmd(p, PARAM_TIMER_REGISTER, 10.0);
    assert!(t >= 0.0, "a timer id");
    let fires = |p: &mut dyn core_host::PluginInstance| {
        p.param_value(ParamId(u64::from(PARAM_TIMER_FIRES) + t as u64))
            .unwrap()
    };
    pump_for(Duration::from_millis(50));
    let ticked = fires(p);
    assert!(ticked >= 3.0, "a 10 ms timer over 50 ms: {ticked} ticks");
    assert_eq!(cmd(p, PARAM_TIMER_UNREGISTER, t), 1.0, "unregistered");
    let before = fires(p);
    pump_for(Duration::from_millis(30));
    assert_eq!(fires(p), before, "no ticks after unregister");
}
