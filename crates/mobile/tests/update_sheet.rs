use serde_json::{Value, json};
use yc_mobile::{
    update_policy::{AppIdentity, Kind, Platform, Prompt, evaluate_app_update_prompt},
    update_sheet::*,
};

type Flow = UpdateSheet<u8>;
const LAST: &str = "1970-01-01T00:00:00.000Z";
const LATER: Event = Event::Press(Action::Later);
const UPDATE: Event = Event::Press(Action::UpdateNow);
const CLOSED: Event = Event::IndexChanged(-1);

fn clock() -> String {
    LAST.to_owned()
}

fn prompt(platform: Platform, fields: Value) -> Prompt {
    let identity = AppIdentity {
        platform,
        version: Some("1.0"),
        build_number: Some("1"),
        bundle_id: Some("test.synthetic"),
    };
    evaluate_app_update_prompt(&json!({"appUpdate":fields}), &identity).unwrap()
}

fn suggestion() -> Prompt {
    prompt(
        Platform::Android,
        json!({"enabled":true,"latestVersion":"2"}),
    )
}

fn required() -> Prompt {
    prompt(
        Platform::Ios,
        json!({"force":true,"appStoreId":"synthetic"}),
    )
}

fn request(flow: &mut Flow, p: Prompt, preview: bool) -> PreferenceRead<u8> {
    let load = flow.begin().unwrap();
    flow.evaluated(load, Ok((1, Some(p))), preview).unwrap()
}

fn show(p: Prompt) -> Flow {
    let mut flow = Flow::default();
    let load = flow.begin().unwrap();
    if let Some(read) = flow.evaluated(load, Ok((2, Some(p))), false) {
        flow.preference_read(read, Ok(None), 0);
    }
    flow
}

fn view(flow: &Flow) -> Presentation {
    flow.presentation(str::to_owned).unwrap()
}

fn open_store(flow: &mut Flow, visit: &Visit) -> StoreIntent {
    let mut effects = flow.event(visit, UPDATE, None).into_iter();
    let (Some(Effect::OpenStore(intent)), None) = (effects.next(), effects.next()) else {
        panic!()
    };
    intent
}

fn later(flow: &mut Flow, visit: &Visit) -> Deferral {
    let mut effects = flow.event(visit, LATER, Some(&clock)).into_iter();
    let (Some(Effect::Deferred(write)), Some(Effect::Close), None) =
        (effects.next(), effects.next(), effects.next())
    else {
        panic!()
    };
    write
}

#[test]
fn optional_controls_use_translated_accessible_names() {
    let flow = show(suggestion());
    let v = flow.presentation(|key| format!("•{key}")).unwrap();
    assert_eq!(v.kind, Kind::Optional);
    assert_eq!(v.title, "•appUpdate.optionalTitle");
    assert_eq!(v.changelog[0].text, "•appUpdate.optionalMessage");
    assert_eq!(v.version_line, "1.0 → 2");
    assert_eq!(Button::ROLE, "button");
    assert_eq!(v.update.name, "•appUpdate.updateNowButton");
    assert_eq!(v.update.action, Action::UpdateNow);
    let button = v.later.unwrap();
    assert_eq!(button.action, Action::Later);
    assert_eq!(button.name, "•appUpdate.laterButton");
    assert!(!button.disabled && !v.update.disabled);
    assert!(v.pan_down_to_close && v.handle_panning);
    assert_eq!(v.backdrop_press, BackdropPress::Close);
    assert_eq!(v.initial_index, -1);
}

#[test]
fn changelog_trims_skips_and_cycles_in_display_order() {
    let mut p = suggestion();
    p.title = Some("  Release  ".into());
    p.message = Some("\n\u{feff} one \r\n \t \n two \n三 \n\u{85}four\n".into());
    let v = view(&show(p));
    assert_eq!(v.title, "  Release  ");
    assert_eq!(
        v.changelog
            .iter()
            .map(|row| (row.key.as_str(), row.text.as_str(), row.icon))
            .collect::<Vec<_>>(),
        [
            ("changelog-0", "one", "sparkles-outline"),
            ("changelog-1", "two", "flash-outline"),
            ("changelog-2", "三", "bug-outline"),
            ("changelog-3", "\u{85}four", "sparkles-outline")
        ]
    );
}

#[test]
fn empty_translates_but_whitespace_does_not() {
    let mut p = required();
    p.title = Some(String::new());
    p.message = Some(String::new());
    let v = view(&show(p));
    assert_eq!(v.title, "appUpdate.requiredTitle");
    assert_eq!(v.changelog[0].text, "appUpdate.requiredMessage");
    assert_eq!(v.version_line, "1.0");
    let mut p = suggestion();
    p.title = Some(" ".into());
    p.message = Some(" \n\t".into());
    let v = view(&show(p));
    assert_eq!(v.title, " ");
    assert!(v.changelog.is_empty());
}

#[test]
fn mandatory_prompt_skips_preferences_and_rejects_dismissal() {
    let mut f = Flow::default();
    let load = f.begin().unwrap();
    assert!(f.evaluated(load, Ok((3, Some(required()))), true).is_none());
    let v = view(&f);
    assert_eq!(v.kind, Kind::Required);
    assert_eq!(v.initial_index, -1);
    assert_eq!(v.backdrop_press, BackdropPress::None);
    assert!(!v.pan_down_to_close && !v.handle_panning && !v.update.disabled);
    assert!(v.later.is_none());
    for event in [Event::IndexChanged(0), Event::Close, LATER, CLOSED] {
        assert!(f.event(&v.visit, event, Some(&clock)).is_empty());
    }
    assert_eq!(view(&f).kind, Kind::Required);
}

#[test]
fn missing_target_disables_only_the_mandatory_action() {
    for kind in [Kind::Optional, Kind::Required] {
        let mut p = prompt(Platform::Other, json!({"enabled":true,"latestVersion":"2"}));
        p.kind = kind;
        let mut f = show(p);
        let v = view(&f);
        let effects = f.event(&v.visit, UPDATE, None);
        if kind == Kind::Required {
            assert!(v.update.disabled && v.later.is_none() && effects.is_empty());
        } else {
            assert!(!v.update.disabled);
            assert!(matches!(
                effects.as_slice(),
                [Effect::Alert(Alert::MissingStore)]
            ));
            assert_eq!(
                Alert::MissingStore.labels(str::to_owned),
                ("common.error".into(), "appUpdate.missingStoreUrl".into())
            );
        }
    }
}

#[test]
fn empty_android_override_does_not_open_the_generic_store() {
    let update = prompt(
        Platform::Android,
        json!({
            "force": true,
            "storeUrl": "market://details?id=test.synthetic",
            "android": { "storeUrl": "" }
        }),
    );
    assert_eq!(update.kind, Kind::Optional);
    let mut flow = show(update);
    let sheet = view(&flow);
    assert!(sheet.later.is_some());
    assert!(matches!(
        flow.event(&sheet.visit, UPDATE, None).as_slice(),
        [Effect::Alert(Alert::MissingStore)]
    ));
}

#[test]
fn refused_destination_never_becomes_an_intent() {
    let mut f = show(prompt(
        Platform::Ios,
        json!({"force":true,"storeUrl":"https://untrusted.invalid/"}),
    ));
    let v = view(&f);
    assert_eq!(v.kind, Kind::Required);
    assert!(!v.update.disabled);
    assert!(matches!(
        f.event(&v.visit, UPDATE, None).as_slice(),
        [Effect::Alert(Alert::OpenFailed)]
    ));
    assert_eq!(
        Alert::OpenFailed.labels(str::to_owned),
        ("common.error".into(), "appUpdate.openStoreFailed".into())
    );
    assert!(view(&f).later.is_none());
}

#[test]
fn store_result_is_scoped_to_the_active_sheet() {
    for p in [required(), suggestion()] {
        let expected = p.update_target().unwrap().to_owned();
        let mut f = show(p);
        let visit = view(&f).visit;
        let intent = open_store(&mut f, &visit);
        assert!(intent.target() == expected);
        assert_eq!(f.store_finished(intent, Ok(())), None);
        let failed = open_store(&mut f, &visit);
        assert_eq!(
            f.store_finished(failed, Err(Failed)),
            Some(Alert::OpenFailed)
        );
        let stale = open_store(&mut f, &visit);
        f.unmount();
        assert_eq!(f.store_finished(stale, Err(Failed)), None);
    }
}

#[test]
fn imperative_actions_wait_for_an_opened_index_before_deferring() {
    let mut f = show(suggestion());
    let visit = view(&f).visit;
    assert!(matches!(
        f.event(&visit, Event::Open, None).as_slice(),
        [Effect::SnapTo(0)]
    ));
    assert!(matches!(
        f.event(&visit, Event::Close, None).as_slice(),
        [Effect::Close]
    ));
    assert!(f.event(&visit, CLOSED, Some(&clock)).is_empty());
    for index in [0, 1] {
        assert!(
            f.event(&visit, Event::IndexChanged(index), Some(&clock))
                .is_empty()
        );
        assert!(
            f.event(&visit, Event::IndexChanged(-2), Some(&clock))
                .is_empty()
        );
        let effects = f.event(&visit, CLOSED, Some(&clock));
        assert!(
            matches!(effects.as_slice(),[Effect::Deferred(write)] if write.prompted_at_iso==LAST)
        );
        assert!(f.event(&visit, CLOSED, Some(&clock)).is_empty());
    }
}

#[test]
fn explicit_later_starts_write_before_close_and_handles_failed_storage() {
    for result in [Ok(()), Err(Failed)] {
        let mut f = show(suggestion());
        let visit = view(&f).visit;
        f.event(&visit, Event::IndexChanged(0), None);
        let write = later(&mut f, &visit);
        assert_eq!(write.prompted_at_iso, LAST);
        for _ in 0..2 {
            assert!(f.event(&visit, CLOSED, Some(&clock)).is_empty());
        }
        assert_eq!(view(&f).kind, Kind::Optional);
        f.deferred(write, result);
        assert!(f.presentation(str::to_owned).is_none());
        assert_eq!(f.config(), Some(&2));
    }
}

#[test]
fn later_without_callback_only_closes() {
    let mut f = show(suggestion());
    let visit = view(&f).visit;
    assert!(matches!(
        f.event(&visit, LATER, None).as_slice(),
        [Effect::Close]
    ));
    f.event(&visit, CLOSED, None);
    f.event(&visit, Event::IndexChanged(1), None);
    assert!(f.event(&visit, CLOSED, None).is_empty());
}

#[test]
fn optional_visibility_respects_the_exact_deadline() {
    for (time, visible) in [(86_399_999, false), (86_400_000, true)] {
        let mut f = Flow::default();
        let read = request(&mut f, suggestion(), false);
        assert!(f.loading() && f.config().is_none());
        f.preference_read(read, Ok(Some(LAST)), time);
        assert_eq!(f.presentation(str::to_owned).is_some(), visible);
        assert!(!f.loading());
        assert_eq!(f.config(), Some(&1));
    }
}

#[test]
fn preview_reads_preferences_but_opens_immediately() {
    let mut f = Flow::default();
    let read = request(&mut f, suggestion(), true);
    f.preference_read(read, Ok(Some(LAST)), 0);
    assert_eq!(view(&f).initial_index, 0);
}

#[test]
fn failed_read_or_fetch_preserves_committed_config() {
    let mut f = Flow::default();
    let read = request(&mut f, suggestion(), true);
    f.preference_read(read, Err(Failed), 0);
    assert!(!f.loading() && f.config().is_none() && f.presentation(str::to_owned).is_none());
    let mut f = show(required());
    let read = request(&mut f, suggestion(), false);
    f.preference_read(read, Err(Failed), 0);
    assert_eq!(f.config(), Some(&2));
    let load = f.begin().unwrap();
    assert!(f.evaluated(load, Err(Failed), false).is_none());
    assert_eq!(view(&f).kind, Kind::Required);
    let load = f.begin().unwrap();
    assert!(f.evaluated(load, Ok((3, None)), false).is_none());
    assert_eq!(f.config(), Some(&3));
    assert!(f.presentation(str::to_owned).is_none());
}

#[test]
fn unmounted_or_superseded_reads_cannot_install_a_prompt() {
    let mut f = Flow::default();
    let read = request(&mut f, suggestion(), false);
    let stale = f.begin().unwrap();
    let current = f.begin().unwrap();
    assert!(
        f.evaluated(stale, Ok((2, Some(required()))), false)
            .is_none()
    );
    f.preference_read(read, Ok(None), 0);
    assert!(f.loading() && f.config().is_none());
    f.evaluated(current, Ok((3, Some(required()))), false);
    let pending = request(&mut f, suggestion(), false);
    f.unmount();
    f.preference_read(pending, Ok(None), 0);
    assert!(f.begin().is_none() && f.config().is_none() && f.presentation(str::to_owned).is_none());
}

#[test]
fn stale_events_and_writes_cannot_dismiss_replacements() {
    for next in [suggestion(), required()] {
        let mut f = show(suggestion());
        let visit = view(&f).visit;
        let write = later(&mut f, &visit);
        let kind = next.kind;
        let load = f.begin().unwrap();
        if let Some(read) = f.evaluated(load, Ok((4, Some(next))), false) {
            f.preference_read(read, Ok(None), 0);
        }
        assert!(f.event(&visit, UPDATE, None).is_empty());
        f.deferred(write, Err(Failed));
        assert_eq!(view(&f).kind, kind);
        assert_eq!(f.config(), Some(&4));
    }
}
