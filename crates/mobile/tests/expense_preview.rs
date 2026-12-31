use yc_mobile::expense_list::{Code, Companion, ExpenseId};
use yc_mobile::expense_preview::*;

struct Host;
impl Formatter for Host {
    fn format_currency(&self, _: Amount<'_>) -> String {
        "¤ 1.25".into()
    }
}

fn item() -> Expense<'static> {
    Expense {
        id: ExpenseId("a"),
        subject: Subject {
            expense: Alias(1),
            invoice_data: Some(Alias(2)),
            context: Some(Alias(3)),
        },
        companion: Some(Companion("b")),
        source: Some("inApp"),
        status: Some("PAID"),
        has_invoice: true,
        title: "T",
        amount: Some(1.25),
        currency: Code::Missing,
        hero_date: "D",
        category: Some("health"),
        subcategory: Some("hospital-visits"),
        visit_type: Some("hospital"),
        description: Some("X"),
        business_name: Some("B"),
        organization: Business::default(),
        attachments: None,
    }
}
fn input<'a>(e: &'a Expense<'a>) -> Snapshot<'a> {
    Snapshot {
        route: Some(e.id),
        expense: Some(e),
        ..Default::default()
    }
}
fn content<'s, 'a>(view: &'s View<'a>) -> &'s Content<'a> {
    let Body::Content(c) = &view.body else {
        panic!("missing content")
    };
    c
}
fn press<'a>(view: &View<'a>) -> Callback<'a> {
    let Some(Action::Button { press, .. }) = &content(view).action else {
        panic!("missing button")
    };
    press.clone()
}

#[test]
fn route_miss_is_closed_and_back_consults_the_current_stack() {
    let e = item();
    let mut screen = Screen::default();
    for snapshot in [
        Snapshot::default(),
        Snapshot {
            route: None,
            ..input(&e)
        },
        Snapshot {
            route: Some(ExpenseId("z")),
            ..input(&e)
        },
    ] {
        let v = screen.commit(snapshot, &Host);
        assert!(matches!(
            v.body,
            Body::Missing {
                message: "Expense not found",
                color: "textSecondary"
            }
        ));
        let h = &v.header;
        assert!(
            h.title == "Expenses"
                && !h.glass
                && h.edit.is_none()
                && h.card_gap == "3"
                && h.content_padding == "4"
        );
        let back = h.back.clone();
        assert!(screen.invoke(&back, false).is_none());
        assert!(screen.invoke(&back, true) == Some(Intent::Back));
    }
    let blank = Expense {
        id: ExpenseId(""),
        ..item()
    };
    assert!(matches!(
        screen
            .commit(
                Snapshot {
                    route: None,
                    ..input(&blank)
                },
                &Host
            )
            .body,
        Body::Content(_)
    ));
}

#[test]
fn external_only_edit_is_independent_of_busy_flags() {
    for source in [Some("external"), Some("External"), None] {
        let e = Expense { source, ..item() };
        let mut screen = Screen::default();
        let v = screen.commit(
            Snapshot {
                loading: true,
                processing: true,
                ..input(&e)
            },
            &Host,
        );
        assert!(v.header.title == "Expense" && !v.header.glass && v.header.card_gap == "4");
        let c = content(v);
        let b = &c.hero.badge;
        assert!((b.text, b.background, b.color) == ("External expense", "infoSurface", "blueText"));
        assert!(c.summary.is_none() && c.action.is_none());
        if source == Some("external") {
            let (icon, edit) = v.header.edit.clone().unwrap();
            assert!(
                icon == "blackEdit"
                    && screen.invoke(&edit, false) == Some(Intent::EditExpense(e.id))
            );
        } else {
            assert!(v.header.edit.is_none());
        }
    }
}

#[test]
fn exact_category_tiles_and_hero_lines() {
    for (category, icon, bg, ink) in [
        (
            "admin",
            "document-text-outline",
            "avatarVioletBg",
            "avatarVioletInk",
        ),
        (
            "dietary-plans",
            "nutrition-outline",
            "avatarGreenBg",
            "avatarGreenInk",
        ),
        ("hygiene-maintenance", "cut-outline", "pinkGlow", "pink"),
        (
            "others",
            "pricetag-outline",
            "avatarAmberBg",
            "avatarAmberInk",
        ),
        ("Admin", "medkit-outline", "blueSoft", "blueText"),
        ("health", "medkit-outline", "blueSoft", "blueText"),
    ] {
        let e = Expense {
            category: Some(category),
            ..item()
        };
        let mut screen = Screen::default();
        let h = &content(screen.commit(input(&e), &Host)).hero;
        assert!((h.tile.icon, h.tile.background, h.tile.color) == (icon, bg, ink));
        assert!(h.tile_size == 64. && h.icon_size == 28.);
        assert!((h.amount.as_str(), h.title, h.date) == ("¤ 1.25", "T", "D"));
        let [a, t, d] = &h.text_styles;
        assert!(
            a.typography == "amountHero"
                && a.tabular_nums
                && a.size == Some(36.)
                && a.line_height == Some(40.)
        );
        assert!(t.weight == Some("600") && t.size == Some(15.5) && d.color == "inkMuted");
    }
}

#[test]
fn ordered_metadata_uses_first_matching_companion() {
    let e = item();
    let names = [("x", "A"), ("b", "B1"), ("b", "B2")].map(|(id, name)| CompanionName {
        id: Companion(id),
        name: Some(name),
    });
    let mut screen = Screen::default();
    let c = content(screen.commit(
        Snapshot {
            companions: &names,
            ..input(&e)
        },
        &Host,
    ));
    let expected = [
        ("Provider", "B"),
        ("Companion", "B1"),
        ("Category", "Health"),
        ("Sub category", "Hospital visits"),
        ("Visit type", "Hospital"),
        ("Description", "X"),
    ];
    assert!(c.details.len() == expected.len());
    for (i, (d, (label, value))) in c.details.iter().zip(expected).enumerate() {
        assert!(d.label == label && d.value == Some(value) && d.divider == (i < 5));
    }
}

#[test]
fn sentinels_hide_only_optional_rows() {
    let names = [
        CompanionName {
            id: Companion(""),
            name: Some("unused"),
        },
        CompanionName {
            id: Companion("b"),
            name: Some(""),
        },
    ];
    for (id, sub, visit) in [
        ("", Some("none"), Some("other")),
        ("b", Some(""), Some("")),
        ("x", None, None),
    ] {
        let e = Expense {
            companion: Some(Companion(id)),
            category: None,
            subcategory: sub,
            visit_type: visit,
            description: Some(""),
            business_name: None,
            ..item()
        };
        let mut screen = Screen::default();
        let rows = &content(screen.commit(
            Snapshot {
                companions: &names,
                ..input(&e)
            },
            &Host,
        ))
        .details;
        assert!(rows.len() == 2 && rows[0].value == Some("Healthcare Provider"));
        assert!(rows[1].label == "Category" && rows[1].value.is_none() && !rows[1].divider);
    }
    let e = Expense {
        category: Some("q"),
        subcategory: Some("Other"),
        visit_type: Some("Other"),
        description: Some(" "),
        ..item()
    };
    let mut screen = Screen::default();
    assert!(
        content(screen.commit(input(&e), &Host))
            .details
            .iter()
            .map(|d| d.value)
            .eq(["B", "q", "Other", "Other", " "].map(Some))
    );
}

#[test]
fn subcategory_aliases_are_category_scoped() {
    for (category, id, expected) in [
        ("admin", "passport", "Passport"),
        (
            "admin",
            "certificates",
            "Certificates (incl. pedigree, microchip, awards, breeder papers)",
        ),
        ("admin", "insurance", "Insurance"),
        (
            "health",
            "prescriptions-treatments",
            "Prescriptions & treatments",
        ),
        (
            "health",
            "prescriptions-&-treatments",
            "Prescriptions & treatments",
        ),
        (
            "health",
            "vaccination-parasite",
            "Vaccination, parasite prevention & chronic condition",
        ),
        (
            "health",
            "vaccination,-parasite-prevention-&-chronic-condition",
            "Vaccination, parasite prevention & chronic condition",
        ),
        ("health", "lab-tests", "Lab tests"),
        ("hygiene-maintenance", "grooming-visits", "Grooming visits"),
        (
            "hygiene-maintenance",
            "boarding-records",
            "Boarding records",
        ),
        (
            "hygiene-maintenance",
            "training-behaviour",
            "Training & behaviour reports",
        ),
        (
            "hygiene-maintenance",
            "training-&-behaviour-reports",
            "Training & behaviour reports",
        ),
        (
            "hygiene-maintenance",
            "breeder-interactions",
            "Breeder interactions",
        ),
        ("dietary-plans", "nutrition-plans", "Nutrition plans"),
        (
            "others",
            "weight-logs",
            "Weight logs, behaviour notes, photos of wounds, etc.",
        ),
        ("health", "passport", "passport"),
    ] {
        assert!(subcategory_label(Some(category), id) == expected);
        assert!(subcategory_label(None, id) == id);
    }
}

#[test]
fn organization_preserves_blanks_and_filters_address_parts() {
    let e = Expense {
        organization: Business {
            name: Some(""),
            line: Some(""),
            city: Some("C"),
            state: Some(" "),
            postal_code: Some("Z"),
            ..Default::default()
        },
        ..item()
    };
    let mut screen = Screen::default();
    let c = content(screen.commit(input(&e), &Host));
    let s = c.summary.as_ref().unwrap();
    assert!(
        s.title.is_empty() && c.details[0].value == Some("") && s.subtitle_primary == "C,  , Z"
    );
    assert!(!s.interactive && s.subtitle_secondary.is_none() && s.margin_bottom == "1");
    let plain = item();
    let s = content(screen.commit(input(&plain), &Host))
        .summary
        .as_ref()
        .unwrap();
    assert!(s.title == "B" && s.subtitle_primary == "Address not available" && s.image.is_none());
}

#[test]
fn photo_classification_and_fallback_are_separate() {
    let a = Some(Photo::Image(Alias(7)));
    let b = Some(Photo::Image(Alias(8)));
    let blank = Some(Photo::Empty);
    for (image, dummy, fallback, expected) in [
        (a, false, b, a),
        (a, true, b, b),
        (blank, false, b, b),
        (None, false, blank, blank),
        (a, true, None, None),
    ] {
        let e = Expense {
            organization: Business {
                image,
                dummy,
                fallback,
                ..Default::default()
            },
            ..item()
        };
        let mut screen = Screen::default();
        assert!(
            content(screen.commit(input(&e), &Host))
                .summary
                .as_ref()
                .unwrap()
                .image
                == expected
        );
    }
}

#[test]
fn exact_amount_request_and_display_reuse() {
    struct Check(f64, Code<'static>);
    impl Formatter for Check {
        fn format_currency(&self, r: Amount<'_>) -> String {
            assert!(r.value.to_bits() == self.0.to_bits() && r.currency == self.1);
            assert!(r.locale == "en-US" && r.minimum_fraction_digits == 0.0);
            "¤ A".into()
        }
    }
    use Code::*;
    for (currency, user_currency, amount, code, val) in [
        (Null, Value("EUR"), Some(-0.0), Value("EUR"), -0.0),
        (Value(""), Value("USD"), Some(1.005), Value(""), 1.005),
        (Missing, Missing, None, Value("USD"), 0.),
        (Missing, Null, None, Null, 0.),
        (Value("uSd"), Null, Some(12345.6), Value("uSd"), 12345.6),
    ] {
        let e = Expense {
            currency,
            amount,
            status: None,
            ..item()
        };
        let mut screen = Screen::default();
        let c = content(screen.commit(
            Snapshot {
                user_currency,
                ..input(&e)
            },
            &Check(val, code),
        ));
        assert!(
            c.hero.amount == "¤ A"
                && matches!(&c.action,Some(Action::Button{title,..}) if title=="Pay ¤ A")
        );
    }
}

#[test]
fn settled_badge_does_not_imply_action_or_summary() {
    for status in ["paid", "ReFuNdEd", "CANCELLED"] {
        let mut e = Expense {
            status: Some(status),
            has_invoice: false,
            ..item()
        };
        let mut screen = Screen::default();
        let c = content(screen.commit(
            Snapshot {
                loading: true,
                ..input(&e)
            },
            &Host,
        ));
        let b = &c.hero.badge;
        assert!((b.text, b.background, b.color) == ("Paid", "successSurface", "success"));
        assert!(c.action.is_none() && c.summary.is_some());
        e.has_invoice = true;
        e.subject.invoice_data = None;
        let mut other = Screen::default();
        let c = content(other.commit(input(&e), &Host));
        assert!(
            c.summary.is_none()
                && matches!(&c.action,Some(Action::Button{title,..}) if title=="View Invoice")
        );
    }
}

#[test]
fn pending_without_invoice_still_offers_bound_button() {
    for status in [
        None,
        Some(""),
        Some("NO_PAYMENT"),
        Some("paid "),
        Some("CANCELED"),
    ] {
        let mut e = Expense {
            status,
            has_invoice: false,
            ..item()
        };
        e.subject.invoice_data = None;
        let mut screen = Screen::default();
        let v = screen.commit(input(&e), &Host);
        let c = content(v);
        let b = &c.hero.badge;
        assert!(
            (b.text, b.background, b.color) == ("Awaiting Payment", "warningSurface", "warning")
        );
        assert!(
            matches!(&c.action,Some(Action::Button{title,disabled:false,height:48.,radius:16.,tint:"secondary",shadow:"medium",text_color:"ctaText",..}) if title=="Pay ¤ 1.25")
        );
        let cb = press(v);
        assert!(screen.invoke(&cb, false) == Some(Intent::Primary(e.subject)));
    }
}

#[test]
fn loading_replaces_button_and_processing_blocks_callback() {
    let e = item();
    let mut screen = Screen::default();
    for processing in [true, false] {
        let c = content(screen.commit(
            Snapshot {
                loading: true,
                processing,
                ..input(&e)
            },
            &Host,
        ));
        assert!(matches!(
            c.action,
            Some(Action::Spinner {
                size: "small",
                color: "blueText"
            })
        ));
    }
    let v = screen.commit(
        Snapshot {
            processing: true,
            ..input(&e)
        },
        &Host,
    );
    assert!(matches!(
        content(v).action,
        Some(Action::Button { disabled: true, .. })
    ));
    let cb = press(v);
    assert!(screen.invoke(&cb, true).is_none());
    let ready = press(screen.commit(input(&e), &Host));
    assert!(screen.invoke(&ready, true) == Some(Intent::Primary(e.subject)));
}

#[test]
fn empty_receipt_has_no_viewer() {
    for attachments in [None, Some([].as_slice())] {
        let e = Expense {
            attachments,
            ..item()
        };
        let mut screen = Screen::default();
        let c = content(screen.commit(input(&e), &Host));
        assert!(
            c.receipt_title == "Receipt"
                && c.nested_scroll_enabled
                && c.scroll_enabled
                && !c.show_vertical_indicator
        );
        assert!(
            matches!(&c.receipt,Receipt::Empty{tile,icon_size:18.,title:"No attachments",description:"There are no files attached to this expense."} if (tile.icon,tile.background,tile.color)==("receipt-outline","avatarAmberBg","avatarAmberInk"))
        );
    }
}

#[test]
fn pdf_touch_owns_scroll_only_during_current_view() {
    let files = [Attachment(Alias(2)), Attachment(Alias(1))];
    let e = Expense {
        attachments: Some(&files),
        ..item()
    };
    let mut screen = Screen::default();
    let Receipt::Viewer {
        attachments,
        start,
        end,
    } = &content(screen.commit(input(&e), &Host)).receipt
    else {
        panic!("expected viewer")
    };
    assert!(std::ptr::eq(*attachments, files.as_slice()));
    let (begin, finish) = (start.clone(), end.clone());
    for (cb, interacting) in [
        (&begin, true),
        (&begin, true),
        (&finish, false),
        (&begin, true),
    ] {
        assert!(screen.invoke(cb, false) == Some(Intent::PdfTouch { interacting }));
        assert_ne!(content(screen.view().unwrap()).scroll_enabled, interacting);
    }
    assert!(content(screen.commit(input(&e), &Host)).scroll_enabled);
    assert!(screen.invoke(&finish, false).is_none());
}

#[test]
fn identical_aliases_do_not_revive_stale_controls() {
    let a = item();
    let b = Expense {
        companion: Some(Companion("c")),
        ..item()
    };
    let external = Expense {
        source: Some("external"),
        ..item()
    };
    let mut screen = Screen::default();
    let mut other = Screen::default();
    let old = press(screen.commit(input(&a), &Host));
    other.commit(input(&a), &Host);
    assert!(other.invoke(&old, true).is_none());
    for next in [&a, &b, &a] {
        screen.commit(input(next), &Host);
        assert!(screen.invoke(&old, true).is_none());
    }
    let v = screen.commit(input(&external), &Host);
    let edit = v.header.edit.clone().unwrap().1;
    let back = v.header.back.clone();
    screen.unmount();
    assert!(screen.view().is_none() && screen.invoke(&edit, true).is_none());
    screen.commit(input(&external), &Host);
    assert!(screen.invoke(&edit, true).is_none() && screen.invoke(&back, true).is_none());
}

#[test]
fn refresh_tracks_route_and_source_on_the_same_mount() {
    let a = Expense {
        source: Some("external"),
        ..item()
    };
    let b = Expense {
        id: ExpenseId("b"),
        source: a.source,
        ..item()
    };
    let internal = item();
    let mut screen = Screen::default();
    screen.commit(input(&a), &Host);
    screen.update(input(&a), &Host);
    assert!(screen.take_refresh() == Some(a.id));
    assert!(screen.take_refresh().is_none());
    screen.update(
        Snapshot {
            processing: true,
            ..input(&a)
        },
        &Host,
    );
    assert!(screen.take_refresh().is_none());
    screen.update(input(&b), &Host);
    assert!(screen.take_refresh() == Some(b.id));
    screen.update(input(&internal), &Host);
    assert!(screen.take_refresh().is_none());
    screen.update(input(&a), &Host);
    assert!(screen.take_refresh() == Some(a.id));
    screen.commit(input(&a), &Host);
    assert!(screen.take_refresh() == Some(a.id));
}

#[test]
fn missing_or_replaced_expense_cannot_refresh_an_earlier_route() {
    let a = Expense {
        source: Some("external"),
        ..item()
    };
    let blank = Expense {
        id: ExpenseId(""),
        source: a.source,
        ..item()
    };
    let mut screen = Screen::default();
    screen.commit(input(&a), &Host);
    screen.update(
        Snapshot {
            route: Some(ExpenseId("b")),
            ..input(&a)
        },
        &Host,
    );
    assert!(screen.take_refresh().is_none());
    screen.update(input(&blank), &Host);
    assert!(screen.take_refresh().is_none());
    screen.update(input(&a), &Host);
    screen.unmount();
    assert!(screen.take_refresh().is_none());
}

#[test]
fn a_receipt_drag_survives_redraws_until_the_current_view_ends_it() {
    let files = [Attachment(Alias(1))];
    let e = Expense {
        attachments: Some(&files),
        ..item()
    };
    let mut screen = Screen::default();
    let Receipt::Viewer { start, end, .. } = &content(screen.commit(input(&e), &Host)).receipt
    else {
        panic!("expected receipt");
    };
    let (begin, old_end) = (start.clone(), end.clone());
    screen.invoke(&begin, false);
    assert!(!content(screen.update(input(&e), &Host)).scroll_enabled);
    assert!(matches!(
        screen.update(Snapshot::default(), &Host).body,
        Body::Missing { .. }
    ));
    let visible = content(screen.update(input(&e), &Host));
    assert!(!visible.scroll_enabled);
    let Receipt::Viewer { end, .. } = &visible.receipt else {
        panic!("expected receipt")
    };
    let end = end.clone();
    assert!(screen.invoke(&old_end, false).is_none());
    assert!(!content(screen.view().unwrap()).scroll_enabled);
    screen.invoke(&end, false);
    assert!(content(screen.update(input(&e), &Host)).scroll_enabled);
}
