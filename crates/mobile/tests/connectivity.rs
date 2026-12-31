use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use yc_mobile::connectivity::*;

#[derive(Clone, Default)]
struct Trace(Rc<RefCell<Vec<(&'static str, Command)>>>);

impl Trace {
    fn sender(&self, name: &'static str) -> impl Fn(Command) + 'static {
        let log = self.clone();
        move |command| log.0.borrow_mut().push((name, command))
    }

    fn drain(&self) -> Vec<(&'static str, Command)> {
        self.0.take()
    }

    fn retry(&self) -> Refresh {
        let mut events = self.drain();
        assert_eq!(events.len(), 1);
        match events.remove(0).1 {
            Command::Refresh(request) => request,
            _ => panic!("expected a refresh"),
        }
    }
}

#[test]
fn provider_is_required_and_only_false_is_offline() {
    assert_eq!(
        use_network_status(None).err(),
        Some("useNetworkStatus must be used within NetworkProvider")
    );
    for initial in [None, Some(true), Some(false)] {
        let mut net = NetworkProvider::new(initial);
        let status = use_network_status(Some(&net)).unwrap();
        assert_eq!(status.is_online(), initial != Some(false));
        assert!(status.sheet_ref().is_none());
        for connected in [Some(false), None, Some(true)] {
            net.connected(connected);
            assert_eq!(net.is_online(), connected != Some(false));
        }
    }
}

#[test]
fn effective_connectivity_changes_drive_the_bound_sheet_once() {
    let log = Trace::default();
    let mut net = NetworkProvider::new(None);
    let nav = net.mount_navigator(true, true, log.sender("nav"));
    assert!(!nav.sheet().visible());
    net.connected(Some(true));
    net.connected(None);
    net.connected(Some(false));
    net.connected(Some(false));
    assert!(nav.sheet().visible());
    net.connected(None);
    assert!(!nav.sheet().visible());
    assert!(matches!(
        log.drain().as_slice(),
        [
            ("nav", Command::Close),
            ("nav", Command::SnapToIndex(0)),
            ("nav", Command::Close)
        ]
    ));
}

#[test]
fn ref_identity_and_handle_presence_are_distinct() {
    let log = Trace::default();
    let mut net = NetworkProvider::new(Some(false));
    let a = SheetRef::default();
    let b = SheetRef::default();
    net.set_network_sheet_ref(&a);
    let mut sheet = Sheet::new(None, true, log.sender("a"));
    sheet.attach(Some(&a));
    let alias = a.clone();
    net.set_network_sheet_ref(&alias);
    assert!(net.sheet_ref().unwrap().same(&a));
    assert!(!net.sheet_ref().unwrap().same(&b));
    assert!(log.drain().is_empty());
    sheet.attach(Some(&b));
    assert!(a.current().is_none());
    net.set_network_sheet_ref(&b);
    assert!(matches!(
        log.drain().as_slice(),
        [("a", Command::SnapToIndex(0))]
    ));
    sheet.attach(None);
    net.connected(Some(true));
    assert!(sheet.visible());
    assert!(log.drain().is_empty());
}

#[test]
fn replacing_a_handle_does_not_transfer_an_old_detach() {
    let log = Trace::default();
    let reference = SheetRef::default();
    let mut first = Sheet::new(None, true, log.sender("old"));
    let mut next = Sheet::new(None, true, log.sender("new"));
    first.attach(Some(&reference));
    next.attach(Some(&reference));
    first.attach(None);
    reference.current().unwrap().open();
    assert!(matches!(
        log.drain().as_slice(),
        [("new", Command::SnapToIndex(0))]
    ));
    assert!(next.visible());
    assert!(!first.visible());
    drop(next);
    assert!(reference.current().is_none());
}

#[test]
fn navigator_waits_for_a_handle_and_a_changed_setter() {
    let log = Trace::default();
    let mut net = NetworkProvider::new(Some(false));
    let mut nav = net.mount_navigator(false, true, log.sender("nav"));
    assert!(net.sheet_ref().is_none());
    nav.set_handle_attached(true);
    net.connected(Some(false));
    assert!(net.sheet_ref().is_none());
    net.connected(Some(true));
    let bound = net.sheet_ref().unwrap().clone();
    assert!(bound.current().is_some());
    assert!(matches!(log.drain().as_slice(), [("nav", Command::Close)]));
    nav.set_handle_attached(false);
    net.connected(Some(false));
    nav.set_handle_attached(true);
    assert!(net.sheet_ref().unwrap().same(&bound));
    assert!(!nav.sheet().visible());
    assert!(log.drain().is_empty());
}

#[test]
fn navigator_rebind_orders_the_two_ref_effects() {
    let log = Trace::default();
    let mut net = NetworkProvider::new(Some(false));
    let nav = net.mount_navigator(true, true, log.sender("nav"));
    let original = net.sheet_ref().unwrap().clone();
    let other = SheetRef::default();
    let mut sheet = Sheet::new(None, true, log.sender("other"));
    sheet.attach(Some(&other));
    net.set_network_sheet_ref(&other);
    assert!(net.sheet_ref().unwrap().same(&original));
    assert!(matches!(
        log.drain().as_slice(),
        [
            ("nav", Command::SnapToIndex(0)),
            ("other", Command::SnapToIndex(0)),
            ("nav", Command::SnapToIndex(0))
        ]
    ));
    drop(nav);
    assert!(net.sheet_ref().unwrap().same(&original));
    assert!(original.current().is_none());
    net.connected(Some(true));
    net.set_network_sheet_ref(&other);
    assert!(matches!(
        log.drain().as_slice(),
        [("other", Command::Close)]
    ));
}

#[test]
fn missing_inner_ref_still_updates_visibility_without_replay() {
    let log = Trace::default();
    let sheet = Sheet::new(None, false, log.sender("sheet"));
    let handle = sheet.callbacks();
    handle.open();
    assert!(sheet.visible());
    sheet.set_inner_attached(true);
    assert!(log.drain().is_empty());
    handle.open();
    handle.open();
    handle.close();
    handle.close();
    assert!(matches!(
        log.drain().as_slice(),
        [
            (_, Command::SnapToIndex(0)),
            (_, Command::SnapToIndex(0)),
            (_, Command::Close),
            (_, Command::Close)
        ]
    ));
    sheet.set_inner_attached(false);
    handle.open();
    handle.close();
    assert!(!sheet.visible());
    assert!(log.drain().is_empty());
}

#[test]
fn backdrop_tracks_every_index_except_minus_one() {
    let log = Trace::default();
    let sheet = Sheet::new(None, true, log.sender("sheet"));
    assert!(!sheet.presentation().behavior.backdrop);
    for (index, visible) in [(0, true), (2, true), (-1, false), (-2, true), (-1, false)] {
        sheet.callbacks().index_changed(index);
        assert_eq!(sheet.presentation().behavior.backdrop, visible);
        assert_eq!(sheet.visible(), visible);
    }
    assert!(log.drain().is_empty());
}

#[test]
fn sheet_is_not_gesture_dismissible_and_passes_through_insets() {
    let mut sheet = Sheet::new(None, true, |_| {});
    let view = json!(sheet.presentation());
    assert_eq!(view["snapPoints"], json!(["50%"]));
    assert_eq!(view["initialIndex"], -1);
    assert_eq!(view["zIndex"], 250);
    assert_eq!(
        view["behavior"],
        json!({"panDownToClose":false,"backdrop":false,"handlePanningGesture":false,"contentPanningGesture":false})
    );
    assert_eq!(view["backdropOpacity"], 0.5);
    assert_eq!(view["backdropAppearsOnIndex"], 0);
    assert_eq!(view["backdropDisappearsOnIndex"], -1);
    assert_eq!(view["backdropPressBehavior"], "none");
    assert_eq!(view["contentType"], "view");
    assert!(view.get("bottomInset").is_none());
    sheet.callbacks().open();
    for inset in [Some(0.0), Some(24.5), Some(-2.0), None] {
        sheet.set_bottom_inset(inset);
        assert_eq!(sheet.presentation().bottom_inset, inset);
        assert!(sheet.presentation().behavior.backdrop);
    }
}

#[test]
fn offline_copy_and_accessible_actions_are_distinct() {
    let sheet = Sheet::new(Some(24.0), true, |_| {});
    let view = sheet.presentation();
    assert_eq!(view.bottom_inset, Some(24.0));
    assert_eq!(view.banner.text, "No connection · showing saved records");
    assert_eq!(view.state.title, "You're offline");
    assert_eq!(
        view.state.body,
        "Your saved records still work. Booking, chat and sync will pick up where you left off once you're back."
    );
    assert_eq!(view.banner.icon.name, "cloud-offline-outline");
    assert_eq!(view.state.icon.name, view.banner.icon.name);
    assert_eq!(view.state.retry_icon.name, "refresh-outline");
    assert_eq!(
        (
            view.banner.icon.size,
            view.state.icon.size,
            view.state.retry_icon.size
        ),
        (13, 42, 18)
    );
    for (button, action, id, text, label) in [
        (
            view.banner.retry,
            Action::BannerRetry,
            "network-offline-banner-retry",
            "Retry",
            "Retry connection",
        ),
        (
            view.state.retry,
            Action::Retry,
            "network-offline-retry",
            "Try again",
            "Try again",
        ),
        (
            view.state.open_saved,
            Action::OpenSaved,
            "network-offline-open-saved",
            "Open saved records",
            "Open saved records",
        ),
    ] {
        assert_eq!(button.action, action);
        assert_eq!(button.test_id, id);
        assert_eq!(button.text, text);
        assert_eq!(button.accessibility_role, "button");
        assert_eq!(button.accessibility_label, label);
    }
}

#[test]
fn saved_records_closes_only_and_a_repeated_offline_value_stays_dismissed() {
    let log = Trace::default();
    let mut net = NetworkProvider::new(Some(false));
    let nav = net.mount_navigator(true, true, log.sender("nav"));
    let sheet = nav.sheet();
    sheet
        .callbacks()
        .press(sheet.presentation().state.open_saved.action);
    net.connected(Some(false));
    assert!(!sheet.visible());
    assert!(!net.is_online());
    assert!(matches!(
        log.drain().as_slice(),
        [(_, Command::SnapToIndex(0)), (_, Command::Close)]
    ));
    net.connected(Some(true));
    net.connected(Some(false));
    assert!(sheet.visible());
}

#[test]
fn both_retry_buttons_refresh_once_without_claiming_recovery() {
    let log = Trace::default();
    let mut net = NetworkProvider::new(Some(false));
    let nav = net.mount_navigator(true, false, log.sender("nav"));
    let sheet = nav.sheet();
    let view = sheet.presentation();
    for button in [view.banner.retry, view.state.retry] {
        sheet.callbacks().press(button.action);
        assert!(log.retry().finish::<()>(Ok(Some(true))).is_none());
        assert!(!net.is_online());
        assert!(sheet.visible());
    }
    net.connected(None);
    assert!(!sheet.visible());
    assert!(log.drain().is_empty());
}

#[test]
fn refreshes_finish_independently_after_reconnect_and_unmount() {
    let log = Trace::default();
    let mut net = NetworkProvider::new(Some(false));
    let nav = net.mount_navigator(true, false, log.sender("nav"));
    let handle = nav.sheet().callbacks();
    let retry = || {
        handle.press(Action::Retry);
        log.retry()
    };
    let one = retry();
    let two = retry();
    let three = retry();
    net.connected(Some(true));
    let warning = two.finish(Err(2)).unwrap();
    assert_eq!(
        warning.message,
        "[Network] Could not refresh the connection status"
    );
    assert_eq!(warning.error, 2);
    assert!(!nav.sheet().visible());
    drop(nav);
    assert!(three.finish::<()>(Ok(Some(false))).is_none());
    assert_eq!(one.finish(Err(1)).unwrap().error, 1);
    assert!(net.is_online());
    assert!(log.drain().is_empty());
}

#[test]
fn disposed_handles_cannot_reopen_or_refresh_a_replacement() {
    let log = Trace::default();
    let mut net = NetworkProvider::new(Some(true));
    let old = net.mount_navigator(true, true, log.sender("old"));
    let handle = net.sheet_ref().unwrap().current().unwrap();
    drop(old);
    let next = net.mount_navigator(true, true, log.sender("new"));
    handle.open();
    handle.close();
    handle.index_changed(0);
    handle.press(Action::BannerRetry);
    handle.press(Action::OpenSaved);
    assert!(!next.sheet().visible());
    assert!(matches!(
        log.drain().as_slice(),
        [("old", Command::Close), ("new", Command::Close)]
    ));
}

#[test]
fn reachability_does_not_replace_missing_or_null_connectivity() {
    for (event, connected) in [
        (json!({}), None),
        (json!({"isInternetReachable":false}), None),
        (json!({"isConnected":null}), None),
        (
            json!({"isConnected":true,"isInternetReachable":false}),
            Some(true),
        ),
        (
            json!({"isConnected":false,"isInternetReachable":true}),
            Some(false),
        ),
    ] {
        let status = is_connected(&event);
        assert_eq!(status, connected);
        assert_eq!(
            NetworkProvider::new(status).is_online(),
            connected != Some(false)
        );
    }
}
