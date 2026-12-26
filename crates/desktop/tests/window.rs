use serde_json::{Value, json};
use std::fs;
use yc_desktop::window::*;

fn point(x: f64, y: f64) -> Position {
    Position { x, y }
}
fn size(width: f64, height: f64) -> Bounds {
    Bounds { width, height }
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        origin: point(x, y),
        size: size(w, h),
    }
}
fn primary() -> Rect {
    rect(0., 0., 1440., 900.)
}
fn secondary() -> Rect {
    rect(1440., 0., 1920., 1080.)
}
fn state(value: Value) -> WindowState {
    normalize_window_state(&value, DEFAULT_BOUNDS)
}

#[test]
fn normalization() {
    let empty = WindowState {
        width: 1440.,
        height: 960.,
        is_maximized: false,
        x: None,
        y: None,
        zoom_level: None,
    };
    assert_eq!(WindowState::default(), empty);
    for v in [
        Value::Null,
        json!([]),
        json!({"width":"nope","height":f64::NAN,"x":120,"isMaximized":1}),
    ] {
        assert_eq!(state(v), empty);
    }
    let small = state(json!({"width":200,"height":100,"zoomLevel":99}));
    assert_eq!(
        (small.width, small.height, small.zoom_level),
        (1024., 700., Some(5.))
    );
    let full = state(
        json!({"width":1600,"height":1000,"x":120,"y":64,"isMaximized":true,"zoomLevel":1.5}),
    );
    assert_eq!(
        full,
        WindowState {
            width: 1600.,
            height: 1000.,
            x: Some(120.),
            y: Some(64.),
            is_maximized: true,
            zoom_level: Some(1.5)
        }
    );
    let odd = state(json!({"width":1024.5,"height":700.49,"x":-2.5,"y":-0.5,"zoomLevel":-99}));
    assert_eq!(
        (odd.width, odd.height, odd.x, odd.zoom_level),
        (1025., 700., Some(-2.), Some(-5.))
    );
    assert!(odd.y.unwrap().is_sign_negative());
}

#[test]
fn visible_area() {
    let base = state(json!({"width":1200,"height":800}));
    assert_eq!(clamp_to_visible_displays(base, &[primary()]), base);
    for (x, y, visible) in [
        (100, 80, true),
        (3000, 1500, false),
        (1440, 0, false),
        (-1200, 0, false),
        (-1199, 0, true),
        (0, -800, false),
        (0, 900, false),
    ] {
        let s = WindowState {
            x: Some(x.into()),
            y: Some(y.into()),
            ..base
        };
        assert_eq!(
            clamp_to_visible_displays(s, &[primary()]),
            if visible { s } else { base }
        );
    }
    let s = WindowState {
        x: Some(2000.),
        y: Some(200.),
        ..base
    };
    assert_eq!(clamp_to_visible_displays(s, &[primary(), secondary()]), s);
    assert_eq!(clamp_to_visible_displays(s, &[]), base);
}

#[test]
fn drag_limits() {
    let drag = |p, areas: &[Rect]| clamp_position_to_work_area(p, size(1000., 700.), areas, None);
    let far = point(99999., 99999.);
    let left = point(-5000., -5000.);
    assert_eq!(drag(point(120., 80.), &[primary()]), point(120., 80.));
    assert_eq!(drag(left, &[primary()]), point(-920., 0.));
    assert_eq!(drag(far, &[primary()]), point(1360., 820.));
    assert_eq!(
        drag(left, &[rect(100., 25., 1340., 875.)]),
        point(-820., 25.)
    );
    let both = [primary(), secondary()];
    assert_eq!(drag(point(2000., 300.), &both), point(2000., 300.));
    assert_eq!(drag(far, &both), point(3280., 1000.));
    assert_eq!(drag(far, &[]), far);
    assert_eq!(
        clamp_position_to_work_area(far, size(1., 1.), &[rect(-10., 20., 10., 5.)], Some(15.)),
        point(-15., 20.)
    );
}

#[test]
fn cursor_anchor() {
    let max = rect(0., 0., 2560., 1400.);
    let normal = size(1280., 800.);
    for (x, expected) in [
        (1920., 960.),
        (0., 0.),
        (1280., 640.),
        (2560., 1280.),
        (-500., -500.),
        (4000., 2720.),
    ] {
        assert_eq!(
            restore_position_under_cursor(max, normal, point(x, 12.)),
            point(expected, 0.)
        );
    }
    for (area, cursor, expected) in [
        (
            rect(40., 300., 2560., 1400.),
            point(1320., 318.),
            point(680., 300.),
        ),
        (max, point(1280., 1300.), point(640., 501.)),
        (rect(0., 0., 0., 0.), point(900., 0.), point(260., 0.)),
        (max, point(-2.5, -1.5), point(-2., -1.)),
    ] {
        assert_eq!(
            restore_position_under_cursor(area, normal, cursor),
            expected
        );
    }
    assert_eq!(
        restore_position_under_cursor(
            rect(0., 0., 1367., 768.),
            size(1025., 701.),
            point(411., 7.)
        ),
        point(103., 0.)
    );
}

#[test]
fn durable_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/state.json");
    let store = WindowStateStore {
        path: &path,
        warn: |event, _| assert_eq!(event, "window_state_load_failed"),
    };
    assert_eq!(store.load(DEFAULT_BOUNDS), state(Value::Null));
    for (w, h, x, y, max) in [(1500, 900, 10, 20, false), (1480, 920, 3, 4, true)] {
        let saved = state(json!({"width":w,"height":h,"x":x,"y":y,"isMaximized":max}));
        assert!(store.save(&saved));
        assert_eq!(store.load(DEFAULT_BOUNDS), saved);
    }
    fs::write(
        &path,
        r#"{"extra":{"n":12345678901234567890123},"x":1,"y":2,"zoomLevel":4}"#,
    )
    .unwrap();
    let old = dir.path().join("old");
    fs::hard_link(&path, &old).unwrap();
    let mut next = state(Value::Null);
    next.width = 100.;
    assert!(store.save(&next));
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("12345678901234567890123"));
    assert!(fs::read_to_string(old).unwrap().contains("zoomLevel"));
    assert_eq!(
        store.load(DEFAULT_BOUNDS),
        WindowState {
            width: 1024.,
            ..state(Value::Null)
        }
    );
}

#[test]
fn malformed_and_unwritable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state");
    let store = WindowStateStore {
        path: &path,
        warn: |event, _| assert_eq!(event, "window_state_load_failed"),
    };
    for raw in [
        "{not json",
        "null",
        "[]",
        r#"{"width":"bad","height":1e999}"#,
    ] {
        fs::write(&path, raw).unwrap();
        let fallback = size(600., 400.);
        assert_eq!(
            store.load(fallback),
            normalize_window_state(&Value::Null, fallback)
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        assert!(store.save(&state(Value::Null)));
    }
    assert!(store.save_partial(&json!({"width":1500,"zoomLevel":-9})));
    assert_eq!(
        store.load(DEFAULT_BOUNDS),
        state(json!({"width":1500,"height":960,"zoomLevel":-5}))
    );
    let unsupported = r#"{"\ud800":1}"#;
    fs::write(&path, unsupported).unwrap();
    let protected = WindowStateStore {
        path: &path,
        warn: |event, _| assert_eq!(event, "window_state_save_failed"),
    };
    assert!(!protected.save_partial(&json!({})));
    assert_eq!(fs::read_to_string(&path).unwrap(), unsupported);
    let child = path.join("child");
    let no_parent = WindowStateStore {
        path: &child,
        warn: |event, _| assert_eq!(event, "window_state_save_failed"),
    };
    assert!(!no_parent.save_partial(&json!({})));
    let blocked = WindowStateStore {
        path: dir.path(),
        warn: |event, _| assert_eq!(event, "window_state_save_failed"),
    };
    assert!(!blocked.save(&state(Value::Null)));
}

#[test]
fn snapshot_timing() {
    use WindowEvent::*;
    let mut manager = WindowManager::default();
    let snapshot = || {
        Some(Snapshot {
            bounds: rect(0., 0., 1100., 800.),
            normal_bounds: None,
            maximized: false,
            zoom: Some(0.),
        })
    };
    for (event, t) in [(Resize, 0), (Move, 100), (Timer, 400), (Timer, 499)] {
        assert!(manager.handle(event, t, || panic!()).is_none());
    }
    assert_eq!(manager.deadline(), Some(500));
    assert_eq!(
        manager.handle(Timer, 500, snapshot),
        Some(state(
            json!({"width":1100,"height":800,"x":0,"y":0,"zoomLevel":0})
        ))
    );
    assert!(manager.handle(Timer, 501, || panic!()).is_none());
    let mut manager = WindowManager::new(10);
    manager.handle(Move, 0, snapshot);
    assert_eq!(manager.deadline(), Some(10));
    let normal = |r, maximized, zoom| {
        Some(Snapshot {
            bounds: primary(),
            normal_bounds: Some(r),
            maximized,
            zoom,
        })
    };
    assert_eq!(
        manager.handle(Close, 2, || normal(
            rect(5., 6., 1300., 850.),
            true,
            Some(1.)
        )),
        Some(state(
            json!({"x":5,"y":6,"width":1300,"height":850,"isMaximized":true,"zoomLevel":1})
        ))
    );
    assert!(manager.handle(Timer, 10, || panic!()).is_none());
    assert!(manager.handle(Close, 20, || None).is_none());
    assert_eq!(
        manager.handle(Close, 30, || normal(rect(1., 2., 1200., 800.), false, None)),
        Some(state(json!({"x":1,"y":2,"width":1200,"height":800})))
    );
}

#[test]
fn reload_budget() {
    let mut guard = ReloadGuard::default();
    assert_eq!(
        [0, 0, 0, 29999, 30000].map(|t| guard.should_reload(|| t)),
        [true, true, true, false, true]
    );
    let mut guard = ReloadGuard::new(3, 10000);
    assert_eq!(
        [1000; 5].map(|t| guard.should_reload(|| t)),
        [true, true, true, false, false]
    );
    let mut guard = ReloadGuard::new(2, 5000);
    assert_eq!(
        [0, 0, 0, 6000].map(|t| guard.should_reload(|| t)),
        [true, true, false, true]
    );
    let mut guard = ReloadGuard::new(1, 10000);
    let mut clock = [0, 5, 10000].into_iter();
    assert!(guard.should_reload(|| clock.next().unwrap()));
    assert!(!guard.should_reload(|| clock.next().unwrap()));
    guard.reset();
    assert!(guard.should_reload(|| 0));
    assert!(!ReloadGuard::new(0, 0).should_reload(|| 0));
}

#[test]
fn blank_page_recovery() {
    for url in ["", "about:blank"] {
        assert!(should_retry_cold_start(url, false));
        assert!(!should_retry_cold_start(url, true));
    }
    assert!(!should_retry_cold_start("app://example", false));
    let mut wd = ColdStartWatchdog::default();
    assert_eq!(wd.start(0), Some(6000));
    assert_eq!(wd.start(100), None);
    wd.tick(5999, || panic!(), None, || panic!());
    let mut reads = 0;
    let mut retries = 0;
    wd.tick(
        6000,
        || {
            reads += 1;
            "about:blank".into()
        },
        Some(|event, url| {
            assert_eq!((event, url), ("cold_start_recovered", "about:blank"));
        }),
        || retries += 1,
    );
    assert_eq!((reads, retries), (2, 1));
    wd.tick(12000, || panic!(), None, || panic!());
    wd.cancel();
    wd.start(12000);
    wd.tick(18000, String::new, None, || panic!());
}

#[test]
fn cancel_and_restart() {
    let mut wd = ColdStartWatchdog::new(10);
    wd.cancel();
    wd.cancel();
    wd.tick(10, || panic!(), None, || panic!());
    wd.start(10);
    wd.cancel();
    wd.tick(20, || panic!(), None, || panic!());
    assert_eq!(wd.start(30), Some(40));
    wd.tick(40, || "app://example".into(), None, || panic!());
    assert_eq!(wd.start(50), None);
    wd.cancel();
    assert_eq!(wd.start(60), Some(70));
    let mut retried = false;
    wd.tick(70, String::new, None, || retried = true);
    assert!(retried);
}
