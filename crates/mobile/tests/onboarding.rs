use Action::*;
use Slide::*;
use std::cell::RefCell;
use std::rc::Rc;
use yc_mobile::onboarding::{
    Accessibility, Action, Button, Leading, Listener, PAGER, Page, Reply, Screen, Scroll, Slide,
    Snapshot, Storage, Store, Trailing,
};

const KEY: &str = "@onboarding_completed";
const LOADING: Snapshot = Snapshot {
    loading: true,
    show_onboarding: false,
};
const OPEN: Snapshot = Snapshot {
    loading: false,
    show_onboarding: true,
};
const DONE: Snapshot = Snapshot {
    loading: false,
    show_onboarding: false,
};

#[derive(Debug, PartialEq)]
enum Event {
    Read(&'static str),
    Write(&'static str, &'static str),
    Notify(u8, Snapshot),
    Error(&'static str),
    Query,
    Watch,
    Remove,
}
use Event::*;

type Pending<T> = RefCell<Option<Reply<T, &'static str>>>;
type Change = Box<dyn Fn(bool)>;

#[derive(Default)]
struct Calls {
    events: RefCell<Vec<Event>>,
    read: Pending<Option<String>>,
    write: Pending<()>,
    query: Pending<bool>,
    change: RefCell<Option<Change>>,
    no_remove: std::cell::Cell<bool>,
}

#[derive(Clone, Default)]
struct Host(Rc<Calls>);

impl Host {
    fn record(&self, event: Event) {
        self.0.events.borrow_mut().push(event);
    }

    fn take(&self) -> Vec<Event> {
        self.0.events.take()
    }

    fn listener(&self, id: u8) -> Listener {
        let host = self.clone();
        Rc::new(move |state| host.record(Notify(id, state)))
    }

    fn change(&self, reduced: bool) {
        self.0.change.borrow().as_ref().unwrap()(reduced);
    }
}

impl Storage for Host {
    type Error = &'static str;

    fn get_item(&self, key: &'static str, reply: Reply<Option<String>, Self::Error>) {
        self.record(Read(key));
        self.0.read.replace(Some(reply));
    }

    fn set_item(&self, key: &'static str, value: &'static str, reply: Reply<(), Self::Error>) {
        self.record(Write(key, value));
        self.0.write.replace(Some(reply));
    }

    fn report_write_error(&self, error: Self::Error) {
        self.record(Error(error));
    }
}

impl Accessibility for Host {
    type Error = &'static str;

    fn is_reduce_motion_enabled(&self, reply: Reply<bool, Self::Error>) {
        self.record(Query);
        self.0.query.replace(Some(reply));
    }

    fn on_reduce_motion_changed(&self, listener: Change) -> Option<Box<dyn FnOnce()>> {
        self.record(Watch);
        self.0.change.replace(Some(listener));
        if self.0.no_remove.get() {
            return None;
        }
        let host = self.clone();
        Some(Box::new(move || {
            host.record(Remove);
            host.0.change.take();
        }))
    }
}

fn showing() -> (Host, Rc<Store<Host>>, Screen<Host>) {
    let host = Host::default();
    let store = Store::new(host.clone());
    store.subscribe(host.listener(1));
    host.0.read.take().unwrap()(Ok(None));
    let screen = store.mount(&host).unwrap();
    (host, store, screen)
}

#[test]
fn selectors_share_the_first_read_and_cache_without_replaying() {
    let host = Host::default();
    let store = Store::new(host.clone());
    assert_eq!(store.snapshot(), LOADING);
    assert!(store.mount(&host).is_none());
    let first = host.listener(1);
    store.subscribe(first.clone());
    store.subscribe(first.clone());
    store.subscribe(host.listener(2));
    assert_eq!(store.snapshot(), LOADING);
    assert_eq!(host.take(), [Read(KEY)]);
    host.0.read.take().unwrap()(Ok(None));
    assert_eq!(store.snapshot(), OPEN);
    assert_eq!(host.take(), [Notify(1, OPEN), Notify(2, OPEN)]);
    store.unsubscribe(&first);
    store.unsubscribe(&first);
    store.subscribe(host.listener(3));
    assert!(host.take().is_empty());
}

#[test]
fn any_stored_string_including_empty_skips_onboarding() {
    for value in ["", "false", "true"] {
        let host = Host::default();
        let store = Store::new(host.clone());
        store.subscribe(host.listener(1));
        host.0.read.take().unwrap()(Ok(Some(value.into())));
        assert_eq!(store.snapshot(), DONE);
        assert!(store.mount(&host).is_none());
        assert_eq!(host.take(), [Read(KEY), Notify(1, DONE)]);
    }
}

#[test]
fn cold_error_opens_even_when_every_listener_left_during_the_read() {
    let host = Host::default();
    let store = Store::new(host.clone());
    let listener = host.listener(1);
    store.subscribe(listener.clone());
    store.unsubscribe(&listener);
    host.0.read.take().unwrap()(Err("read"));
    store.subscribe(host.listener(2));
    assert_eq!(store.snapshot(), OPEN);
    assert_eq!(host.take(), [Read(KEY)]);
}

#[test]
fn pending_storage_callbacks_do_not_keep_an_abandoned_store_alive() {
    let host = Host::default();
    let store = Store::new(host.clone());
    store.subscribe(host.listener(1));
    drop(store);
    host.0.read.take().unwrap()(Ok(None));
    assert_eq!(host.take(), [Read(KEY)]);

    let (host, store, screen) = showing();
    host.take();
    assert_eq!(screen.press(First, Skip), None);
    drop(screen);
    drop(store);
    host.0.write.take().unwrap()(Ok(()));
    assert_eq!(host.take(), [Write(KEY, "true"), Remove]);
}

#[test]
fn notification_walks_live_membership_in_insertion_order() {
    let host = Host::default();
    let store = Store::new(host.clone());
    let weak = Rc::downgrade(&store);
    let later = host.listener(2);
    let remove = later.clone();
    let log = host.clone();
    store.subscribe(Rc::new(move |state| {
        log.record(Notify(1, state));
        let store = weak.upgrade().unwrap();
        store.unsubscribe(&remove);
        store.subscribe(log.listener(4));
    }));
    store.subscribe(later);
    store.subscribe(host.listener(3));
    host.0.read.take().unwrap()(Ok(None));
    assert_eq!(
        host.take(),
        [Read(KEY), Notify(1, OPEN), Notify(3, OPEN), Notify(4, OPEN)]
    );
}

#[test]
fn finish_waits_for_persistence_and_notifies_current_listeners_once() {
    let (host, store, screen) = showing();
    let removed = host.listener(2);
    store.subscribe(removed.clone());
    host.take();
    assert_eq!(screen.press(Third, Finish), None);
    assert_eq!(host.take(), [Write(KEY, "true")]);
    let finish = host.0.write.take().unwrap();
    assert_eq!(screen.press(First, SignIn), None);
    assert_eq!(store.snapshot(), OPEN);
    assert_eq!(host.take(), [Write(KEY, "true")]);
    store.unsubscribe(&removed);
    store.subscribe(host.listener(3));
    host.0.write.take().unwrap()(Ok(()));
    assert_eq!(store.snapshot(), DONE);
    assert_eq!(host.take(), [Notify(1, DONE), Notify(3, DONE)]);
    assert_eq!(screen.press(Third, Finish), None);
    assert_eq!(screen.press(Second, Back), None);
    store.subscribe(host.listener(4));
    assert!(host.take().is_empty());

    // Sign in settled first. Finish still runs its own catch and finally
    // with the listeners registered at the time that write settles.
    finish(Err("finish"));
    assert_eq!(store.snapshot(), DONE);
    assert_eq!(
        host.take(),
        [
            Error("finish"),
            Notify(1, DONE),
            Notify(3, DONE),
            Notify(4, DONE)
        ]
    );
}

#[test]
fn every_completion_settles_in_callback_order_for_each_failure_mask() {
    let presses = [(Third, Finish), (First, SignIn), (First, Skip)];
    let errors = ["finish", "sign in", "skip"];
    let orders: &[&[usize]] = &[
        &[0],
        &[0, 1],
        &[1, 0],
        &[0, 1, 2],
        &[0, 2, 1],
        &[1, 0, 2],
        &[1, 2, 0],
        &[2, 0, 1],
        &[2, 1, 0],
    ];
    for &order in orders {
        for mask in 0..(1 << order.len()) {
            let host = Host::default();
            let store = Store::new(host.clone());
            let second = host.listener(2);
            store.subscribe(host.listener(1));
            store.subscribe(second.clone());
            host.0.read.take().unwrap()(Ok(None));
            assert_eq!(host.take(), [Read(KEY), Notify(1, OPEN), Notify(2, OPEN)]);
            let screen = store.mount(&host).unwrap();
            assert_eq!(host.take(), [Query, Watch]);

            let mut replies = Vec::new();
            for &(item, action) in &presses[..order.len()] {
                assert_eq!(screen.press(item, action), None);
                assert_eq!(host.take(), [Write(KEY, "true")]);
                assert_eq!(store.snapshot(), OPEN);
                replies.push(host.0.write.take());
            }
            store.unsubscribe(&second);
            store.subscribe(host.listener(3));
            for &i in order {
                let reply = replies[i].take().unwrap();
                let mut expected = Vec::new();
                if mask & (1 << i) == 0 {
                    reply(Ok(()));
                } else {
                    reply(Err(errors[i]));
                    expected.push(Error(errors[i]));
                }
                expected.extend([Notify(1, DONE), Notify(3, DONE)]);
                assert_eq!(
                    host.take(),
                    expected,
                    "order {order:?}, mask {mask}, write {i}"
                );
                assert_eq!(store.snapshot(), DONE);
                for (item, action) in presses {
                    assert_eq!(screen.press(item, action), None);
                }
                assert!(store.mount(&host).is_none());
                assert!(host.take().is_empty());
            }
        }
    }
}

#[test]
fn late_failure_after_store_disposal_is_inert() {
    let (host, store, screen) = showing();
    host.take();
    assert_eq!(screen.press(First, Skip), None);
    let first = host.0.write.take().unwrap();
    assert_eq!(screen.press(First, Skip), None);
    assert_eq!(host.take(), [Write(KEY, "true"), Write(KEY, "true")]);
    let late = host.0.write.take().unwrap();
    first(Ok(()));
    assert_eq!(host.take(), [Notify(1, DONE)]);
    drop(screen);
    drop(store);
    assert_eq!(host.take(), [Remove]);
    late(Err("late"));
    assert!(host.take().is_empty());
}

#[test]
fn skip_reports_write_error_before_final_notification_even_after_unmount() {
    for slide in [First, Second] {
        let (host, store, screen) = showing();
        host.take();
        assert_eq!(screen.press(slide, Skip), None);
        drop(screen);
        assert_eq!(host.take(), [Write(KEY, "true"), Remove]);
        assert_eq!(store.snapshot(), OPEN);
        host.0.write.take().unwrap()(Err("save"));
        assert_eq!(host.take(), [Error("save"), Notify(1, DONE)]);
        assert_eq!(store.snapshot(), DONE);
    }
}

#[test]
fn sign_in_on_every_page_uses_only_the_completion_write() {
    for item in Slide::ALL {
        let (host, store, screen) = showing();
        host.take();
        assert_eq!(screen.press(item, SignIn), None);
        assert_eq!(host.take(), [Write(KEY, "true")]);
        host.0.write.take().unwrap()(Ok(()));
        assert_eq!(store.snapshot(), DONE);
        assert_eq!(host.take(), [Notify(1, DONE)]);
    }
}

#[test]
fn back_and_continue_scroll_from_item_without_selecting_it() {
    let (host, store, screen) = showing();
    host.take();
    for (item, action, index) in [
        (First, Continue, 1),
        (Second, Continue, 2),
        (Third, Back, 1),
        (Second, Back, 0),
    ] {
        assert_eq!(
            screen.press(item, action),
            Some(Scroll {
                index,
                animated: true
            })
        );
        assert_eq!(screen.visible(), First);
    }
    for (item, action) in [
        (First, Back),
        (Second, Finish),
        (Third, Skip),
        (Third, Continue),
    ] {
        assert_eq!(screen.press(item, action), None);
    }
    assert_eq!(store.snapshot(), OPEN);
    assert!(host.take().is_empty());
}

#[test]
fn only_the_first_viewable_token_selects_a_slide() {
    let (host, _, mut screen) = showing();
    host.take();
    screen.viewable_items_changed(&[Some(Second), Some(Third)]);
    assert_eq!(screen.visible(), Second);
    screen.viewable_items_changed(&[None, Some(First)]);
    assert_eq!(screen.visible(), Second);
    screen.viewable_items_changed(&[]);
    assert_eq!(screen.visible(), Second);
    screen.viewable_items_changed(&[Some(First)]);
    assert_eq!(screen.visible(), First);
    assert!(host.take().is_empty());
}

#[test]
fn active_video_dots_and_annotation_follow_the_visible_page() {
    let (_, _, mut screen) = showing();
    for visible in Slide::ALL {
        screen.viewable_items_changed(&[Some(visible)]);
        for item in Slide::ALL {
            let page = screen.present(item, 390.0, 844.0);
            let video = page.video;
            assert_eq!(
                video.source,
                format!("onboarding.slide{}.video", item.index() + 1)
            );
            assert_eq!(video.paused, item != visible);
            assert!(video.repeat && video.muted && video.disable_focus);
            assert!(!video.play_in_background);
            assert_eq!(
                (video.resize_mode, video.ignore_silent_switch),
                ("cover", "obey")
            );
            assert_eq!(page.top.accent_active, item == visible);
            assert_eq!(
                page.bottom.dots,
                [visible == First, visible == Second, visible == Third]
            );
        }
    }
}

#[test]
fn reduced_motion_pauses_all_videos_without_moving_focus_or_dots() {
    let (host, _, mut screen) = showing();
    assert_eq!(host.take(), [Read(KEY), Notify(1, OPEN), Query, Watch]);
    assert!(!screen.present(First, 300.0, 600.0).video.paused);
    host.0.query.take().unwrap()(Ok(true));
    screen.viewable_items_changed(&[Some(Third)]);
    for item in Slide::ALL {
        let page = screen.present(item, 300.0, 600.0);
        assert!(page.video.paused);
        assert!(page.video.disable_focus);
        assert_eq!(page.top.accent_active, item == Third);
        assert_eq!(page.bottom.dots, [false, false, true]);
    }
    host.change(false);
    assert!(!screen.present(Third, 300.0, 600.0).video.paused);
    host.change(true);
    assert!(screen.present(Third, 300.0, 600.0).video.paused);
}

#[test]
fn preference_resolution_respects_callback_order_and_mount_lifetime() {
    let (host, store, screen) = showing();
    host.change(true);
    host.0.query.take().unwrap()(Err("query"));
    assert!(screen.present(First, 300.0, 600.0).video.paused);
    host.take();
    drop(screen);
    assert!(host.0.change.borrow().is_none());
    let old = store.mount(&host).unwrap();
    let late = host.0.query.take().unwrap();
    drop(old);
    let current = store.mount(&host).unwrap();
    late(Ok(true));
    assert!(!current.present(First, 300.0, 600.0).video.paused);
    host.change(true);
    host.0.query.take().unwrap()(Ok(false));
    assert!(!current.present(First, 300.0, 600.0).video.paused);
    assert_eq!(host.take(), [Remove, Query, Watch, Remove, Query, Watch]);
}

#[test]
fn missing_native_remove_handle_leaves_late_changes_harmless() {
    let (host, store, screen) = showing();
    drop(screen);
    host.take();
    host.0.no_remove.set(true);
    let screen = store.mount(&host).unwrap();
    host.change(true);
    assert!(screen.present(First, 320.0, 568.0).video.paused);
    drop(screen);
    host.change(false);
    assert_eq!(host.take(), [Query, Watch]);
}

fn button(button: &Button, action: Action, text: Option<&str>, label: &str, slop: u8) {
    assert_eq!(button.action, action);
    assert_eq!(button.role, "button");
    assert_eq!(button.text, text);
    assert_eq!(button.accessibility_label, label);
    assert_eq!(button.hit_slop, slop);
}

#[test]
fn top_bar_switches_from_logo_to_back_and_from_skip_to_empty_spacer() {
    let (_, _, screen) = showing();
    assert_eq!(Page::TOP_BAR_EDGE, "top");
    assert_eq!(Page::LOGO_SIZE, 44);
    assert_eq!(Page::BACK_AND_SPACER_SIZE, 40);
    assert_eq!(Page::SPACER_ID, "onboarding-topbar-spacer");
    for item in Slide::ALL {
        let page = screen.present(item, 320.0, 640.0);
        match page.leading {
            Leading::Logo => assert_eq!(item, First),
            Leading::Back(back) => {
                assert_ne!(item, First);
                button(&back, Back, None, "onboarding.back", 0);
            }
        }
        match page.trailing {
            Trailing::Skip(skip) => {
                assert_ne!(item, Third);
                button(
                    &skip,
                    Skip,
                    Some("onboarding.skip"),
                    "onboarding.skipOnboarding",
                    0,
                );
            }
            Trailing::Spacer => assert_eq!(item, Third),
        }
    }
}

#[test]
fn copy_and_bottom_controls_use_the_original_translation_keys() {
    let (_, _, screen) = showing();
    for (item, id, delay) in [(First, "1", 1000), (Second, "2", 600), (Third, "3", 600)] {
        let page = screen.present(item, 320.0, 640.0);
        assert_eq!(page.id, id);
        let top = page.top;
        let avatars: &[&str] = if item == First {
            &["cat", "dog", "equine"]
        } else {
            &[]
        };
        assert_eq!(top.avatars, avatars);
        assert_eq!(top.lead, format!("onboarding.slide{id}_lead"));
        assert_eq!(top.accent, format!("onboarding.slide{id}_accent"));
        assert_eq!(top.accent_delay_ms, delay);
        assert_eq!(top.subtitle, format!("onboarding.slide{id}_subtitle"));
        let bottom = page.bottom;
        let (action, text) = if item == Third {
            (Finish, "onboarding.getStarted")
        } else {
            (Continue, "onboarding.continue")
        };
        button(&bottom.primary, action, Some(text), text, 0);
        assert_eq!(bottom.account_prompt, "onboarding.alreadyHaveAccount");
        button(
            &bottom.sign_in,
            SignIn,
            Some("onboarding.signIn"),
            "onboarding.signIn",
            10,
        );
    }
}

#[test]
fn horizontal_paging_adapts_to_the_window_and_preserves_scrollable_content() {
    let (_, _, screen) = showing();
    let pager = PAGER;
    assert!(pager.horizontal && pager.paging_enabled);
    assert!(!pager.horizontal_indicator && !pager.bounces);
    assert_eq!(
        (
            pager.visible_percent_threshold,
            pager.scroll_event_throttle_ms
        ),
        (60, 16)
    );
    assert_eq!(Page::CONTENT_SCROLL_ID, "onboarding-content-scroll");
    assert_eq!(Page::DOTS_ID, "onboarding-dots");
    assert_eq!(Page::CONTENT_FLEX_GROW, 1);
    assert_eq!(Page::CONTENT_JUSTIFY, "space-between");
    assert_eq!(
        (Page::CONTENT_BOUNCES, Page::VERTICAL_INDICATOR),
        (false, false)
    );
    assert_eq!(Page::COPY_MAX_WIDTH, 288);
    for (width, height) in [(320.0, 568.0), (844.0, 390.0)] {
        for (index, item) in Slide::ALL.into_iter().enumerate() {
            let layout = screen.present(item, width, height).layout;
            assert_eq!((layout.width, layout.height), (width, height));
            assert_eq!(layout.offset, width * index as f64);
            assert_eq!(layout.content_top_percent, 52);
            assert_eq!(layout.media_height, height * 0.6);
        }
    }
}
