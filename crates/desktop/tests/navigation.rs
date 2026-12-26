use reqwest::Url;
use serde_json::{Value, json};
use yc_desktop::navigation::{
    LoadFailure, Navigation, Reason, Tabs, Workspace, launch_argument, telehealth::Intent,
};

fn config() -> Navigation {
    Navigation::from_settings(|_| None)
}

fn practice() -> Navigation {
    Navigation::from_settings(|key| {
        Some(
            match key {
                "YC_DESKTOP_START_URL" => "https://clinic.example:8443/desk/start",
                "YC_DESKTOP_ALLOWED_ORIGINS" => {
                    " , invalid, https://files.example:443/docs, https://café.example  ,"
                }
                "YC_DESKTOP_IN_APP_POPUP_ORIGINS" => {
                    "http://print.example,https://viewer.example/print"
                }
                "YC_DESKTOP_BLOCKED_PATH_PREFIXES" => " library, /app/dev, ",
                "YC_DESKTOP_PARTITION" => "persist:desk",
                _ => return None,
            }
            .into(),
        )
    })
}

#[test]
fn managed_origins_and_paths_apply_after_launch_settings_are_loaded() {
    let p = practice();
    assert_eq!(p.partition(), "persist:desk");
    assert_eq!(
        p.decide("visit").url.unwrap().as_str(),
        "https://clinic.example:8443/desk/visit"
    );
    for allowed in [
        "/library-card",
        "/app/dev-tools",
        "/developers",
        "https://files.example/page",
        "https://xn--caf-dma.example/",
        "https://yosemitecrew.com",
        "https://www.yosemitecrew.com",
    ] {
        assert_eq!(p.decide(allowed).reason, Reason::Allowed);
    }
    for blocked in ["/library", "/app/dev", "/app/dev/x", "/library?tab=pages"] {
        assert_eq!(p.decide(blocked).reason, Reason::BlockedPath);
    }
    for outside in [
        "https://clinic.example/",
        "http://files.example/",
        "https://files.example.test/",
        "https://viewer.example",
    ] {
        assert_eq!(p.decide(outside).reason, Reason::ExternalOrigin);
    }
}

#[test]
fn starts_and_popups_follow_the_shell_decisions() {
    for raw in ["invalid address", "file:///tmp/start", ""] {
        let p =
            Navigation::from_settings(|k| (k == "YC_DESKTOP_START_URL").then(|| raw.to_owned()));
        assert_eq!(p.start().as_str(), "https://www.yosemitecrew.com/signin");
        assert_eq!(p.partition(), "persist:yosemitecrew-pims");
        assert!(!p.allow_popup("/dev-docs"));
        assert_eq!(p.decide("/developers/edit").reason, Reason::BlockedPath);
        assert!(p.allow_popup("https://cdn.yc.dev/document.pdf"));
        assert!(p.allow_popup("/patients"));
    }
    let p = practice();
    assert!(p.allow_popup("https://viewer.example/page"));
    assert!(!p.allow_popup("http://print.example/page"));
    assert!(!p.allow_popup("http://["));
}

#[test]
fn ordinary_navigation_only_forwards_supported_destinations() {
    let p = config();
    for (raw, reason, open) in [
        ("tel:+15550100", Reason::ExternalProtocol, false),
        ("mailto:desk@example.test", Reason::ExternalProtocol, true),
        ("http://external.example/page", Reason::ExternalOrigin, true),
        ("/dev-docs/help", Reason::BlockedPath, true),
        ("data:text/plain,page", Reason::UnsupportedProtocol, false),
        (
            "file:///app/settings.html",
            Reason::UnsupportedProtocol,
            false,
        ),
        ("http://[", Reason::InvalidUrl, false),
        ("/patients", Reason::Allowed, false),
    ] {
        let d = p.decide(raw);
        assert_eq!(d.reason, reason);
        assert_eq!(d.external().is_some(), open);
    }
}

#[test]
fn permission_requests_use_the_requesting_page_before_the_container() {
    let p = practice();
    let page = p.start().as_str();
    for name in [
        "clipboard-read",
        "display-capture",
        "geolocation",
        "media",
        "notifications",
    ] {
        assert!(p.permits(name, page, ""));
        assert!(p.permits(name, "", page));
        for other in [
            "https://viewer.example",
            "https://clinic.example:8443/app/dev",
            "about:blank",
            "relative",
            " ",
        ] {
            assert!(!p.permits(name, other, page));
        }
        assert!(!p.permits(name, "", ""));
    }
    for name in [
        "midiSysex",
        "usb",
        "serial",
        "hid",
        "geolocation-approximate",
        "",
    ] {
        assert!(!p.permits(name, page, page));
    }
}

#[test]
fn link_paths_use_the_start_origin_without_duplicating_slashes() {
    let p = practice();
    for (link, path) in [
        ("yosemitecrew://", "/"),
        ("yosemitecrew://inbox?tab=unread", "/inbox?tab=unread"),
        (
            "yosemitecrew:///appointments//123#vitals",
            "/appointments/123#vitals",
        ),
        (
            "yosemitecrew://patients//42?from=visits#labs",
            "/patients/42?from=visits#labs",
        ),
        ("yosemitecrew:inbox", "/inbox"),
    ] {
        assert_eq!(
            p.deep_link(link).unwrap().as_str(),
            format!("https://clinic.example:8443{path}")
        );
    }
    for bad in [
        "not a url",
        "https://clinic.example:8443/home",
        "yosemitecrew://library/docs",
        "yosemitecrew://[",
        "yosemitecrew://app/dev",
    ] {
        assert!(p.deep_link(bad).is_none());
    }
    // The deep link is resolved against the origin, without URL userinfo.
    let named = Navigation::from_settings(|key| {
        (key == "YC_DESKTOP_START_URL").then(|| "https://demo@clinic.example/desk".into())
    });
    assert_eq!(
        named.deep_link("yosemitecrew://inbox").unwrap().as_str(),
        "https://clinic.example/inbox"
    );
    let launch = [
        "desktop",
        "--quiet",
        "yosemitecrew://one",
        "yosemitecrew://two",
    ]
    .map(str::to_string);
    assert_eq!(launch_argument(&launch), Some("yosemitecrew://one"));
    assert_eq!(launch_argument(&launch[..2]), None);
}

#[derive(Default)]
struct Shell {
    tab: Option<u64>,
    locked: bool,
    loads: Vec<(u64, String)>,
    focuses: u32,
}
impl Workspace for Shell {
    fn active_tab(&self) -> Option<u64> {
        self.tab
    }
    fn locked(&self) -> bool {
        self.locked
    }
    fn load(&mut self, tab: u64, url: &Url) {
        self.loads.push((tab, url.to_string()));
    }
    fn focus_window(&mut self) {
        self.focuses += 1;
    }
}
fn tabs() -> Tabs {
    Tabs::new(practice(), Url::parse("file:///app/offline.html").unwrap())
}

#[test]
fn offline_origins_default_only_to_the_start_page() {
    let policy = Navigation::from_settings(|key| match key {
        "YC_DESKTOP_START_URL" => Some("https://local.example/home".into()),
        "YC_DESKTOP_ALLOWED_ORIGINS" => Some(" , bad-url, mailto:unused, ".into()),
        _ => None,
    });
    assert_eq!(
        policy.offline_origins().collect::<Vec<_>>(),
        ["https://local.example"]
    );
    assert_eq!(
        practice().offline_origins().collect::<Vec<_>>(),
        ["https://files.example", "https://xn--caf-dma.example"]
    );
}

#[cfg(unix)]
#[test]
fn offline_redirects_observe_current_navigation_and_profile() {
    use yc_desktop::cache::{Cache, Entry};
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path();
    let tabs = tabs();
    let shell = Shell::default();
    let url = "https://files.example/history";
    let mut pages = Cache::memory(
        profile,
        &["https://files.example", "https://clinic.example:8443"],
    )
    .unwrap();
    for location in [
        url,
        "https://files.example/library/guide",
        "https://clinic.example:8443/desk/start",
    ] {
        pages
            .set(Entry::new(location, "page", "text/html", 10))
            .unwrap();
    }
    let redirect = |path: &std::path::Path, url: &str| {
        tabs.offline_page(&shell, path, Some(&pages), false, url)
    };
    assert_eq!(
        redirect(profile, url),
        json!({"redirectURL":"data:text/html;charset=utf-8,page"})
    );
    assert_eq!(
        redirect(&profile.join("other"), url),
        json!({"cancel":false})
    );
    assert_eq!(
        redirect(profile, "https://files.example/library/guide"),
        json!({"cancel":false})
    );
    assert_eq!(
        redirect(profile, "https://clinic.example:8443/desk/start"),
        json!({"cancel":false})
    );
}

#[cfg(unix)]
#[test]
fn locked_and_retired_tabs_cannot_serve_saved_pages() {
    use yc_desktop::cache::{Cache, Entry, ipc};
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path();
    let mut tabs = tabs();
    let mut shell = Shell::default();
    let url = "https://files.example/history";
    let mut pages = Cache::memory(profile, &[url]).unwrap();
    pages.set(Entry::new(url, "page", "text/html", 10)).unwrap();
    let read = |tabs: &Tabs, shell: &Shell, pages: &mut Cache<'_>| {
        ipc(
            Some(pages),
            tabs.offline_session(shell, profile),
            "yc:get-cached-content",
            &[json!(url)],
        )
        .unwrap()
    };
    assert_eq!(read(&tabs, &shell, &mut pages)["ok"], true);
    shell.locked = true;
    assert_eq!(read(&tabs, &shell, &mut pages)["ok"], false);
    assert_eq!(
        tabs.offline_page(&shell, profile, Some(&pages), false, url),
        json!({"cancel":false})
    );
    shell.locked = false;
    assert_eq!(read(&tabs, &shell, &mut pages)["ok"], true);
    tabs.signed_out();
    assert_eq!(read(&tabs, &shell, &mut pages)["ok"], false);
    assert_eq!(
        tabs.offline_page(&shell, profile, Some(&pages), false, url),
        json!({"cancel":false})
    );
}

#[test]
fn a_blank_window_retries_once_on_the_current_tab() {
    let mut tabs = tabs();
    let mut w = Shell::default();
    assert_eq!(tabs.start_window(100), Some(6100));
    assert_eq!(tabs.start_window(200), None);
    tabs.window_loaded("about:blank", &mut w);
    tabs.startup_tick(6100, "", &mut w);
    w.tab = Some(8);
    tabs.startup_tick(6099, "", &mut w);
    assert!(w.loads.is_empty());
    tabs.startup_tick(6100, "about:blank", &mut w);
    tabs.startup_tick(7800, "", &mut w);
    assert_eq!(w.loads, [(8, practice().start().to_string())]);
    assert_eq!(w.focuses, 0);
}

#[test]
fn a_loaded_window_cancels_the_timer_and_resumes_the_pending_link_once() {
    let mut tabs = tabs();
    let mut w = Shell::default();
    tabs.start_window(0);
    assert!(tabs.open_link("yosemitecrew://patients", &mut w));
    w.tab = Some(2);
    w.locked = true;
    tabs.window_loaded("file:///app/welcome.html", &mut w);
    w.locked = false;
    tabs.startup_tick(6000, "", &mut w);
    assert!(w.loads.is_empty());
    tabs.window_loaded("https://clinic.example:8443/desk/start", &mut w);
    tabs.window_loaded("https://clinic.example:8443/patients", &mut w);
    assert_eq!(
        w.loads,
        [(2, "https://clinic.example:8443/patients".into())]
    );
    assert_eq!(w.focuses, 1);
}

#[test]
fn repeated_crashes_preserve_the_page_until_an_internal_load_resets_recovery() {
    let mut tabs = tabs();
    let mut w = Shell {
        tab: Some(12),
        ..Shell::default()
    };
    let current = "https://clinic.example:8443/visits";
    tabs.renderer_gone("clean-exit", current, 0, &mut w);
    for now in 1..=3 {
        tabs.renderer_gone("crashed", current, now, &mut w);
    }
    assert_eq!(w.loads, vec![(12, practice().start().to_string()); 3]);
    tabs.window_loaded("https://other.example/", &mut w);
    tabs.window_loaded("", &mut w);
    tabs.renderer_gone("crashed", current, 4, &mut w);
    let page = Url::parse(&w.loads[3].1).unwrap();
    assert_eq!(page.path(), "/app/offline.html");
    assert_eq!(
        page.query_pairs().next().unwrap().1,
        "Yosemite Crew PIMS stopped responding repeatedly. Please try again."
    );
    tabs.retry(12, &page, &mut w);
    assert_eq!(w.loads[4], (12, current.to_owned()));
    tabs.window_loaded(current, &mut w);
    tabs.renderer_gone("crashed", current, 5, &mut w);
    assert_eq!(w.loads[5], (12, practice().start().to_string()));
}

fn failure() -> LoadFailure<'static> {
    LoadFailure {
        tab: 5,
        main_frame: true,
        code: -106,
        url: "https://clinic.example:8443/visit?a=one&b=two",
        current: "https://clinic.example:8443/previous",
        description: "",
    }
}

#[test]
fn only_the_visible_document_failure_opens_an_offline_page_in_its_own_tab() {
    let mut tabs = tabs();
    let mut w = Shell {
        tab: Some(5),
        ..Shell::default()
    };
    for ignored in [
        LoadFailure {
            tab: 4,
            ..failure()
        },
        LoadFailure {
            main_frame: false,
            ..failure()
        },
        LoadFailure {
            code: -3,
            ..failure()
        },
    ] {
        tabs.tab_load_failed(ignored, &mut w);
    }
    assert!(w.loads.is_empty());
    tabs.tab_load_failed(failure(), &mut w);
    let page = Url::parse(&w.loads[0].1).unwrap();
    assert_eq!(w.loads[0].0, 5);
    assert_eq!(page.query_pairs().count(), 1);
    assert_eq!(
        page.query_pairs().next().unwrap().1,
        format!("Could not reach {}", failure().url)
    );
    assert_eq!(tabs.retry_target(5, &page).as_str(), failure().url);
    tabs.tab_load_failed(
        LoadFailure {
            description: "Unavailable & retry",
            url: "https://other.example/",
            ..failure()
        },
        &mut w,
    );
    let other = Url::parse(&w.loads[1].1).unwrap();
    assert_eq!(other.query_pairs().next().unwrap().1, "Unavailable & retry");
    assert_eq!(tabs.retry_target(5, &other).as_str(), failure().current);
}

#[test]
fn late_events_cannot_reopen_a_locked_or_signed_out_window() {
    let mut tabs = tabs();
    let mut w = Shell {
        tab: Some(5),
        locked: true,
        ..Shell::default()
    };
    assert_eq!(tabs.start_window(0), Some(6000));
    for locked in [true, false] {
        w.locked = locked;
        if !locked {
            tabs.signed_out();
            assert_eq!(tabs.start_window(100), None);
        }
        tabs.startup_tick(6500, "", &mut w);
        tabs.renderer_gone("crashed", "/", 6500, &mut w);
        tabs.tab_load_failed(failure(), &mut w);
        assert!(w.loads.is_empty());
    }
}

#[test]
fn only_the_latest_link_opens_once_in_the_available_workspace() {
    let mut tabs = tabs();
    let mut w = Shell::default();
    assert!(tabs.open_link("yosemitecrew://visits", &mut w));
    w.tab = Some(8);
    w.locked = true;
    tabs.resume(&mut w);
    assert!(tabs.open_link("yosemitecrew://inbox", &mut w));
    assert!(!tabs.open_link("yosemitecrew://library", &mut w));
    assert!(w.loads.is_empty());
    assert_eq!(w.focuses, 0);
    w.locked = false;
    w.tab = Some(23);
    tabs.resume(&mut w);
    tabs.resume(&mut w);
    assert_eq!(w.loads, [(23, "https://clinic.example:8443/inbox".into())]);
    assert_eq!(w.focuses, 1);
    assert!(tabs.open_link("yosemitecrew://patients", &mut w));
    assert_eq!(w.focuses, 2);
}

#[test]
fn sign_out_discards_queued_links_and_failed_pages() {
    let mut tabs = tabs();
    let mut w = Shell::default();
    tabs.remember(9, Some("/inbox"), "");
    tabs.open_link("yosemitecrew://appointments", &mut w);
    tabs.signed_out();
    w.tab = Some(9);
    let offline = Url::parse("file:///app/offline.html").unwrap();
    tabs.retry(9, &offline, &mut w);
    assert_eq!(tabs.remember(9, Some("/late"), ""), practice().start());
    assert!(!tabs.open_link("yosemitecrew://inbox", &mut w));
    tabs.resume(&mut w);
    assert!(w.loads.is_empty());
    assert_eq!(
        tabs.retry_target(9, &Url::parse("file:///app/offline.html").unwrap()),
        practice().start()
    );
}

#[test]
fn retries_stay_with_the_failed_tab_and_expire_when_it_closes() {
    let mut tabs = tabs();
    let mut shell = Shell {
        tab: Some(2),
        ..Shell::default()
    };
    let failed = Url::parse("file:///app/offline.html?reason=disconnected").unwrap();
    let welcome = Url::parse("file:///app/welcome.html").unwrap();
    let start = practice();
    tabs.remember(1, Some("/calendar"), "");
    assert_eq!(
        tabs.remember(1, Some("/appointments/7"), "/inbox").path(),
        "/appointments/7"
    );
    assert_eq!(
        tabs.remember(2, Some("file:///app/index"), "/patients")
            .path(),
        "/patients"
    );
    assert_eq!(tabs.remember(3, None, "/schedule").path(), "/schedule");
    assert_eq!(
        tabs.remember(4, Some("https://external.example"), ""),
        start.start()
    );
    assert_eq!(tabs.retry_target(1, &welcome), start.start());
    assert_eq!(
        tabs.retry_target(1, &Url::parse("file:///app/offline.html.backup").unwrap()),
        start.start()
    );
    assert_eq!(tabs.retry_target(2, &failed).path(), "/patients");
    shell.locked = true;
    tabs.retry(1, &failed, &mut shell);
    assert!(shell.loads.is_empty());
    shell.locked = false;
    tabs.retry(1, &failed, &mut shell);
    assert_eq!(
        shell.loads,
        [(1, "https://clinic.example:8443/appointments/7".into())]
    );
    assert_eq!(shell.focuses, 0);
    tabs.closed(1);
    assert_eq!(tabs.retry_target(1, &failed), start.start());
    assert_eq!(tabs.retry_target(2, &failed).path(), "/patients");
}

#[test]
fn telehealth_routes_use_explicit_or_derived_call_ids_in_order() {
    let p = practice();
    for (value, query) in [
        (Value::Null, ""),
        (
            json!({"appointmentId":"  appt-1  ","companionId":"pet.7"}),
            "&callId=yc-appt-appt-1&appointmentId=appt-1&companionId=pet.7",
        ),
        (
            json!({"appointmentId":"appt-1","callId":"a:b","extra":1}),
            "&callId=a%3Ab&appointmentId=appt-1",
        ),
        (json!({"callId":"direct_1"}), "&callId=direct_1"),
    ] {
        let intent = Intent::parse(&value).unwrap();
        let path = format!("/appointments?action=telehealth&provider=getstream{query}");
        let url = intent.destination(&p);
        assert_eq!(url.as_str(), format!("https://clinic.example:8443{path}"));
        assert_eq!(p.deep_link(&intent.link(&p)).unwrap(), url);
    }
}

#[test]
fn invalid_call_fields_stop_before_a_link_can_be_opened() {
    for (input, reason) in [
        (json!([]), "invalid-telehealth-intent"),
        (
            json!({"appointmentId":"  ","callId":false}),
            "invalid-appointment-id",
        ),
        (json!({"callId":null}), "invalid-call-id"),
        (json!({"companionId":"pet/7"}), "invalid-companion-id"),
        (json!({"callId":"x".repeat(129)}), "invalid-call-id"),
    ] {
        assert_eq!(Intent::parse(&input).err(), Some(reason));
    }
    assert!(Intent::parse(&json!({"callId":"x".repeat(128)})).is_ok());
}
