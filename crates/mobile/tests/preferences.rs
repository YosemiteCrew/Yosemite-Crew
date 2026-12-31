use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use yc_mobile::preferences::*;

#[derive(Default)]
struct Memory {
    scheme: Option<&'static str>,
    trace: Rc<RefCell<Vec<Value>>>,
    no_remove: bool,
    listener: Option<Visit>,
}

impl Memory {
    fn take(&self) -> Value {
        json!(self.trace.take())
    }
}

impl Host for Memory {
    fn scheme(&mut self) -> Scheme {
        self.trace.borrow_mut().push(json!("read"));
        Scheme::resolve(self.scheme)
    }

    fn listen(&mut self, visit: Visit) -> Option<Box<dyn FnOnce()>> {
        self.listener = Some(visit);
        self.trace.borrow_mut().push(json!("listen"));
        if self.no_remove {
            return None;
        }
        let trace = Rc::clone(&self.trace);
        Some(Box::new(move || trace.borrow_mut().push(json!("remove"))))
    }

    fn dispatched(&mut self, action: Action) {
        self.trace.borrow_mut().push(json!(action));
    }
}

struct Mounted {
    host: Memory,
    state: Preferences,
    visit: Visit,
}

impl Mounted {
    fn from(saved: Value) -> Self {
        let mut host = Memory::default();
        let mut state = Preferences::new(&mut host, Some(&saved)).unwrap();
        let visit = state.mount(&mut host);
        Self { host, state, visit }
    }

    fn send(&mut self, event: Event) -> Value {
        json!(self.state.event(&mut self.host, &self.visit, event))
    }

    fn apply(&mut self, action: Action) {
        assert_eq!(self.send(Event::Dispatch(action)), Value::Null);
    }

    fn view(&self, language: Value) -> Result<Value, Invalid> {
        let snapshot = self.state.snapshot();
        let selected = snapshot.select(None, &Value::Null)?;
        Ok(json!(selected.screen(
            &snapshot.theme(),
            &language,
            |k| format!("t/{k}")
        )?))
    }
}

#[test]
fn country_names_are_exact_and_weight_defaults_to_kg() {
    let m = Mounted::from(json!({}));
    for name in [
        None,
        Some(""),
        Some("US"),
        Some("united states"),
        Some("Liberia "),
        Some("France"),
        Some("United States"),
        Some("Myanmar"),
        Some("Liberia"),
    ] {
        let imperial = matches!(name, Some("United States" | "Liberia" | "Myanmar"));
        let selected = m.state.snapshot().select(name, &Value::Null).unwrap();
        assert_eq!(
            json!(selected),
            if imperial {
                json!({"measurementSystem":"imperial","weightUnit":"kg","distanceUnit":"mi","currency":"USD"})
            } else {
                json!({"measurementSystem":"metric","weightUnit":"kg","distanceUnit":"km","currency":"EUR"})
            }
        );
    }
}

#[test]
fn explicit_currency_precedes_profile_and_account_changes() {
    let mut m = Mounted::from(json!({}));
    let currency = |m: &Mounted, country, profile: Value| {
        m.state
            .snapshot()
            .select(country, &profile)
            .unwrap()
            .currency
    };
    for (input, expected) in [
        ("uSd", "USD"),
        ("uſd", "USD"),
        (" USD", "EUR"),
        ("GBP", "EUR"),
    ] {
        assert_eq!(currency(&m, None, json!(input)), expected);
    }
    assert_eq!(currency(&m, Some("Myanmar"), json!("eur")), "EUR");
    m.apply(Action::Currency(Some(Currency::Eur)));
    assert_eq!(currency(&m, Some("Liberia"), json!("USD")), "EUR");
    assert_eq!(currency(&m, None, json!({})), "EUR");
    m.apply(Action::Currency(Some(Currency::Usd)));
    assert_eq!(currency(&m, None, json!("EUR")), "USD");
    m.apply(Action::Currency(None));
    assert_eq!(currency(&m, None, json!("EUR")), "EUR");
    assert!(matches!(
        m.state.snapshot().select(None, &json!(false)),
        Err(Invalid::ProfileCurrency)
    ));
}

#[test]
fn unit_actions_and_clears_are_independent() {
    let mut m = Mounted::from(json!({}));
    m.host.take();
    m.apply(Action::Weight(Some(Weight::Lbs)));
    m.apply(Action::Distance(Some(Distance::Mi)));
    m.apply(Action::Currency(Some(Currency::Usd)));
    assert_eq!(
        m.host.take(),
        json!([
            {"type":"preferences/setWeightOverride","payload":"lbs"},
            {"type":"preferences/setDistanceOverride","payload":"mi"},
            {"type":"preferences/setCurrencyOverride","payload":"USD"}
        ])
    );
    let select = |m: &Mounted| {
        json!(
            m.state
                .snapshot()
                .select(Some("Liberia"), &json!("EUR"))
                .unwrap()
        )
    };
    assert_eq!(
        select(&m),
        json!({"weightUnit":"lbs","distanceUnit":"mi","currency":"USD","measurementSystem":"imperial"})
    );
    m.apply(Action::Distance(Some(Distance::Km)));
    assert_eq!(select(&m)["distanceUnit"], "km");
    m.apply(Action::Weight(None));
    assert_eq!(select(&m)["weightUnit"], "kg");
    assert_eq!(select(&m)["distanceUnit"], "km");
    m.apply(Action::Distance(None));
    m.apply(Action::Weight(Some(Weight::Kg)));
    assert_eq!(select(&m)["distanceUnit"], "mi");
    assert_eq!(
        json!(m.state.snapshot())["preferences"],
        json!({"weightOverride":"kg","distanceOverride":null,"currencyOverride":"USD"})
    );
}

#[test]
fn persisted_slices_round_trip_without_account_data() {
    let mut m = Mounted::from(
        json!({"extra":true,"preferences":{"weightOverride":"lbs","unused":5},"theme":{"isDark":true,"theme":"dark"}}),
    );
    assert_eq!(m.view(json!("en")).unwrap()["weight"]["value"], "lbs");
    m.apply(Action::Distance(Some(Distance::Km)));
    let saved = json!(m.state.snapshot());
    assert_eq!(
        saved,
        json!({"preferences":{"weightOverride":"lbs","distanceOverride":"km","currencyOverride":null},"theme":{"isDark":true,"theme":"dark"}})
    );
    m.state.unmount();
    let next = Mounted::from(saved.clone());
    assert_eq!(json!(next.state.snapshot()), saved);
    assert_eq!(
        next.state
            .snapshot()
            .select(Some("Myanmar"), &Value::Null)
            .unwrap()
            .currency,
        "USD"
    );
}

#[test]
fn invalid_snapshot_containers_are_rejected_before_subscription() {
    for bad in [
        Value::Null,
        json!(""),
        json!([]),
        json!({"preferences":null}),
        json!({"preferences":[]}),
        json!({"theme":false}),
    ] {
        let mut host = Memory::default();
        assert!(matches!(
            Preferences::new(&mut host, Some(&bad)),
            Err(Invalid::Snapshot)
        ));
        assert_eq!(host.take(), json!(["read"]));
    }
}

#[test]
fn stored_units_use_nullish_defaults_and_currency_uses_truthiness() {
    for bad in [json!(""), json!(0), json!(false)] {
        let m = Mounted::from(
            json!({"preferences":{"weightOverride":bad,"distanceOverride":bad,"currencyOverride":bad}}),
        );
        let v = m.state.snapshot().select(None, &json!("USD")).unwrap();
        assert_eq!(v.weight_unit, bad);
        assert_eq!(v.distance_unit, bad);
        assert_eq!(v.currency, "EUR");
    }
    for bad in [json!({}), json!([]), json!(4), json!(true)] {
        let m = Mounted::from(json!({"preferences":{"currencyOverride":bad}}));
        assert_eq!(
            m.state.snapshot().select(None, &json!(1)).unwrap().currency,
            bad
        );
        assert_eq!(m.view(Value::Null), Err(Invalid::CurrencyLabel));
    }
}

#[test]
fn segmented_controls_preserve_options_selection_and_captions() {
    let mut m = Mounted::from(json!({}));
    m.apply(Action::Weight(Some(Weight::Lbs)));
    m.apply(Action::Theme(Mode::Dark));
    let screen = m.view(Value::Null).unwrap();
    assert_eq!(screen["title"], "t/preferences.title");
    assert_eq!(screen["showBackButton"], true);
    assert_eq!(screen["glass"], false);
    assert_eq!(screen["footnote"], "t/preferences.footnote");
    for (key, id, value, options) in [
        ("distance", "distance-unit-control", "km", vec!["km", "mi"]),
        ("weight", "weight-unit-control", "lbs", vec!["kg", "lbs"]),
        (
            "appearance",
            "appearance-control",
            "dark",
            vec!["system", "light", "dark"],
        ),
    ] {
        let control = &screen[key];
        assert_eq!(control["label"], format!("t/preferences.{key}"));
        assert_eq!(control["testID"], id);
        assert_eq!(control["value"], value);
        let labels: Vec<_> = options
            .iter()
            .map(|opt| json!({"label":format!("t/preferences.{key}_{opt}"),"value":opt}))
            .collect();
        assert_eq!(control["options"], json!(labels));
    }
    assert_eq!(
        screen["appearance"]["caption"],
        "t/preferences.appearance_caption"
    );
}

#[test]
fn currency_label_uses_record_without_replacing_raw_selection() {
    for (code, label) in [("EUR", "EUR €"), ("usd", "USD $"), ("GBP", "GBP")] {
        let m = Mounted::from(json!({"preferences":{"currencyOverride":code}}));
        assert_eq!(
            m.view(Value::Null).unwrap()["currency"],
            json!({
                "label":"t/preferences.currency","value":label,"caption":"t/preferences.currency_caption",
                "selectedCurrency":code,"choices":["EUR","USD"]
            })
        );
    }
}

#[test]
fn language_sheet_uses_autonyms_and_first_subtag() {
    let m = Mounted::from(json!({}));
    for language in [json!("es"), json!("es-ES"), json!("es-419-x")] {
        assert_eq!(
            m.view(language).unwrap()["language"],
            json!({
                "title":"t/preferences.language","items":[{"id":"en","label":"English"},{"id":"es","label":"Español"}],
                "selectedItem":{"id":"es","label":"Español"},"mode":"select","hasSearch":false,
                "snapPoints":["40%","45%"],"emptyMessage":"t/preferences.no_languages_available"
            })
        );
    }
    for language in [
        Value::Null,
        json!(false),
        json!(""),
        json!("fr"),
        json!("ES"),
        json!("es_ES"),
    ] {
        assert_eq!(
            m.view(language).unwrap()["language"]["selectedItem"]["label"],
            "English"
        );
    }
    assert_eq!(m.view(json!(["es"])), Err(Invalid::Language));
}

#[test]
fn hook_reads_before_listening_and_refreshes_the_initial_scheme() {
    let mut host = Memory {
        scheme: Some("dark"),
        ..Memory::default()
    };
    let mut state = Preferences::new(&mut host, None).unwrap();
    assert_eq!(
        json!(state.snapshot().theme()),
        json!({"theme":"dark","isDark":true,"themeMode":"system","darkModeLocked":false})
    );
    host.scheme = None;
    state.mount(&mut host);
    state.mount(&mut host);
    assert_eq!(
        host.take(),
        json!(["read","read",{"type":"theme/updateSystemTheme","payload":"light"},"listen"])
    );
    assert_eq!(state.snapshot().theme().is_dark, false);
    let listener = host.listener.clone().unwrap();
    for (name, expected) in [
        (Some("dark"), true),
        (Some("Dark"), false),
        (Some("light"), false),
        (None, false),
    ] {
        state.event(
            &mut host,
            &listener,
            Event::Dispatch(Action::System(Scheme::resolve(name))),
        );
        assert_eq!(state.snapshot().theme().is_dark, expected);
    }
}

#[test]
fn manual_mode_ignores_updates_until_system_is_reselected() {
    let mut m = Mounted::from(json!({}));
    m.host.take();
    m.apply(Action::Theme(Mode::Dark));
    m.apply(Action::System(Scheme::Light));
    assert_eq!(m.state.snapshot().theme().is_dark, true);
    m.apply(Action::Theme(Mode::Light));
    m.apply(Action::System(Scheme::Dark));
    assert_eq!(m.state.snapshot().theme().is_dark, false);
    m.host.scheme = Some("dark");
    m.apply(Action::Theme(Mode::System));
    assert_eq!(m.state.snapshot().theme().is_dark, true);
    assert_eq!(
        m.host.take(),
        json!([
            {"type":"theme/setTheme","payload":"dark"},{"type":"theme/updateSystemTheme","payload":"light"},
            {"type":"theme/setTheme","payload":"light"},{"type":"theme/updateSystemTheme","payload":"dark"},
            {"type":"theme/setTheme","payload":"system"},"read"
        ])
    );
    m.host.scheme = Some("light");
    m.apply(Action::Theme(Mode::System));
    assert_eq!(m.state.snapshot().theme().is_dark, false);
}

#[test]
fn toggle_leaves_system_and_flips_the_effective_palette() {
    let mut m = Mounted::from(json!({}));
    m.apply(Action::System(Scheme::Dark));
    for (mode, dark) in [("light", false), ("dark", true), ("light", false)] {
        m.apply(Action::Toggle);
        assert_eq!(
            json!(m.state.snapshot().theme()),
            json!({"theme":mode,"themeMode":mode,"isDark":dark,"darkModeLocked":false})
        );
        m.apply(Action::System(Scheme::Dark));
        assert_eq!(m.state.snapshot().theme().is_dark, dark);
    }
    let mut odd = Mounted::from(json!({"theme":{"theme":"other","isDark":"false"}}));
    assert_eq!(odd.state.snapshot().theme().theme_mode, "other");
    assert_eq!(json!(odd.state.snapshot().theme().theme), "dark");
    odd.apply(Action::Toggle);
    assert_eq!(odd.state.snapshot().theme().theme_mode, "light");
}

#[test]
fn subscription_is_removed_once_on_leave_or_drop() {
    let mut m = Mounted::from(json!({}));
    m.host.take();
    m.state.unmount();
    m.state.unmount();
    assert_eq!(m.host.take(), json!(["remove"]));
    m.state.mount(&mut m.host);
    m.host.take();
    drop(m.state);
    assert_eq!(m.host.take(), json!(["remove"]));
}

#[test]
fn late_events_without_a_remover_cannot_affect_a_new_visit() {
    let mut m = Mounted::from(json!({}));
    m.state.unmount();
    m.host.no_remove = true;
    m.visit = m.state.mount(&mut m.host);
    m.host.take();
    m.state.unmount();
    assert_eq!(m.send(Event::Back { can_go_back: true }), Value::Null);
    assert_eq!(m.host.take(), json!([]));
    let current = m.state.mount(&mut m.host);
    m.host.take();
    m.apply(Action::Weight(Some(Weight::Lbs)));
    m.apply(Action::System(Scheme::Dark));
    assert_eq!(
        m.send(Event::LanguageFinished { success: false }),
        Value::Null
    );
    assert_eq!(m.host.take(), json!([]));
    assert_eq!(m.state.snapshot().theme().is_dark, false);
    assert_eq!(m.view(Value::Null).unwrap()["weight"]["value"], "kg");
    m.visit = current;
    m.apply(Action::System(Scheme::Dark));
    assert_eq!(m.state.snapshot().theme().is_dark, true);
}

#[test]
fn navigation_and_open_requests_require_available_targets() {
    let mut m = Mounted::from(json!({}));
    for attached in [true, false] {
        for (event, name) in [
            (
                Event::Back {
                    can_go_back: attached,
                },
                "goBack",
            ),
            (Event::CurrencyPressed { attached }, "openCurrency"),
            (Event::LanguagePressed { attached }, "openLanguage"),
        ] {
            assert_eq!(
                m.send(event),
                if attached { json!(name) } else { Value::Null }
            );
        }
    }
}

#[test]
fn language_choice_requests_change_without_mutating_the_snapshot() {
    let mut m = Mounted::from(json!({}));
    let before = json!(m.state.snapshot());
    assert_eq!(m.send(Event::SaveLanguage(None)), Value::Null);
    assert_eq!(
        m.send(Event::SaveLanguage(Some(Language::Es))),
        json!({"changeLanguage":"es"})
    );
    assert_eq!(
        m.send(Event::LanguageFinished { success: false }),
        "languageWarning"
    );
    assert_eq!(
        m.send(Event::SaveLanguage(Some(Language::En))),
        json!({"changeLanguage":"en"})
    );
    assert_eq!(
        m.send(Event::LanguageFinished { success: true }),
        Value::Null
    );
    assert_eq!(json!(m.state.snapshot()), before);
}
