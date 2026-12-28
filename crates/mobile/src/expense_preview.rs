//! ExpensePreviewScreen with no I/O. The caller supplies one authorized
//! snapshot and opaque mount-local aliases. No callback performs navigation
//! or opens a document. Native controls own their accessibility defaults.

use crate::expense_list::{Code, Companion, ExpenseId, Visual, category_label, visit_label};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Alias(pub u64);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Attachment(pub Alias);

/// Distinguish an empty fallback value from an omitted image prop.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Photo {
    Empty,
    Image(Alias),
}

#[derive(Default)]
pub struct Business<'a> {
    pub name: Option<&'a str>,
    pub line: Option<&'a str>,
    pub city: Option<&'a str>,
    pub state: Option<&'a str>,
    pub postal_code: Option<&'a str>,
    pub image: Option<Photo>,
    /// Host classification from isDummyPhoto, without passing a URI.
    pub dummy: bool,
    pub fallback: Option<Photo>,
}

pub struct CompanionName<'a> {
    pub id: Companion<'a>,
    pub name: Option<&'a str>,
}

/// Opaque arguments to the screen's single bottom action. The original
/// hasInvoice flag and the presence of resolved summary data are independent.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Subject {
    pub expense: Alias,
    pub invoice_data: Option<Alias>,
    pub context: Option<Alias>,
}

pub struct Expense<'a> {
    /// Match against the route using only mount-local, nonpersonal aliases.
    pub id: ExpenseId<'a>,
    pub subject: Subject,
    pub companion: Option<Companion<'a>>,
    pub source: Option<&'a str>,
    pub status: Option<&'a str>,
    /// Truthiness of invoiceId, independent of the summary slot.
    pub has_invoice: bool,
    pub title: &'a str,
    pub amount: Option<f64>,
    pub currency: Code<'a>,
    /// Host Date.toLocaleDateString("en-US") with short weekday and month,
    /// numeric day and year in the host time zone, including invalid dates.
    pub hero_date: &'a str,
    pub category: Option<&'a str>,
    pub subcategory: Option<&'a str>,
    pub visit_type: Option<&'a str>,
    pub description: Option<&'a str>,
    pub business_name: Option<&'a str>,
    pub organization: Business<'a>,
    pub attachments: Option<&'a [Attachment]>,
}

#[derive(Clone, Copy, Default)]
pub struct Snapshot<'a> {
    /// Host must supply only the authorized record for this route and
    /// aliases for this viewer. Route matching does not check permissions.
    pub route: Option<ExpenseId<'a>>,
    pub expense: Option<&'a Expense<'a>>,
    pub companions: &'a [CompanionName<'a>],
    pub user_currency: Code<'a>,
    pub loading: bool,
    pub processing: bool,
}

pub struct Amount<'a> {
    pub value: f64,
    pub currency: Code<'a>,
    pub locale: &'static str,
    pub minimum_fraction_digits: f64,
}

/// The host implements currency.ts formatCurrency, including its unsupported
/// code fallback. The hero and button preserve the exact same formatted text.
pub trait Formatter {
    fn format_currency(&self, request: Amount<'_>) -> String;
}

pub fn subcategory_label<'a>(category: Option<&str>, id: &'a str) -> &'a str {
    match (category, id) {
        (Some("admin"), "passport") => "Passport",
        (Some("admin"), "certificates") => {
            "Certificates (incl. pedigree, microchip, awards, breeder papers)"
        }
        (Some("admin"), "insurance") => "Insurance",
        (Some("health"), "hospital-visits") => "Hospital visits",
        (Some("health"), "prescriptions-treatments" | "prescriptions-&-treatments") => {
            "Prescriptions & treatments"
        }
        (
            Some("health"),
            "vaccination-parasite" | "vaccination,-parasite-prevention-&-chronic-condition",
        ) => "Vaccination, parasite prevention & chronic condition",
        (Some("health"), "lab-tests") => "Lab tests",
        (Some("hygiene-maintenance"), "grooming-visits") => "Grooming visits",
        (Some("hygiene-maintenance"), "boarding-records") => "Boarding records",
        (Some("hygiene-maintenance"), "training-behaviour" | "training-&-behaviour-reports") => {
            "Training & behaviour reports"
        }
        (Some("hygiene-maintenance"), "breeder-interactions") => "Breeder interactions",
        (Some("dietary-plans"), "nutrition-plans") => "Nutrition plans",
        (Some("others"), "weight-logs") => "Weight logs, behaviour notes, photos of wounds, etc.",
        _ => id,
    }
}

// Preview matches raw category IDs exactly. Its tiles differ from list cards.
fn visual(category: Option<&str>) -> Visual {
    let (icon, background, color) = match category {
        Some("hygiene-maintenance") => ("cut-outline", "pinkGlow", "pink"),
        Some("dietary-plans") => ("nutrition-outline", "avatarGreenBg", "avatarGreenInk"),
        Some("admin") => ("document-text-outline", "avatarVioletBg", "avatarVioletInk"),
        Some("others") => ("pricetag-outline", "avatarAmberBg", "avatarAmberInk"),
        _ => ("medkit-outline", "blueSoft", "blueText"),
    };
    Visual {
        icon,
        background,
        color,
    }
}

pub struct Badge {
    pub text: &'static str,
    pub background: &'static str,
    pub color: &'static str,
}

fn badge(in_app: bool, pending: bool) -> Badge {
    let (text, background, color) = if !in_app {
        ("External expense", "infoSurface", "blueText")
    } else if pending {
        ("Awaiting Payment", "warningSurface", "warning")
    } else {
        ("Paid", "successSurface", "success")
    };
    Badge {
        text,
        background,
        color,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Intent<'a> {
    Back,
    EditExpense(ExpenseId<'a>),
    Primary(Subject),
    PdfTouch { interacting: bool },
}

/// Cloning preserves the identity of the originating screen snapshot.
#[derive(Clone)]
pub struct Callback<'a> {
    scope: Rc<()>,
    intent: Option<Intent<'a>>,
}

pub struct Header<'a> {
    pub title: &'static str,
    /// Always present, corresponding to showBackButton on both headers.
    pub back: Callback<'a>,
    pub glass: bool,
    pub edit: Option<(&'static str, Callback<'a>)>,
    pub card_gap: &'static str,
    pub content_padding: &'static str,
}

/// Theme names and explicit numeric overrides for the three hero lines.
pub struct HeroText {
    pub typography: &'static str,
    pub color: &'static str,
    pub size: Option<f64>,
    pub line_height: Option<f64>,
    pub weight: Option<&'static str>,
    pub tabular_nums: bool,
}

pub struct Hero<'a> {
    pub tile: Visual,
    pub tile_size: f64,
    pub icon_size: f64,
    pub amount: String,
    pub title: &'a str,
    pub date: &'a str,
    pub badge: Badge,
    pub text_styles: [HeroText; 3],
}

pub struct Summary<'a> {
    pub title: &'a str,
    pub subtitle_primary: String,
    pub subtitle_secondary: Option<&'a str>,
    pub image: Option<Photo>,
    pub interactive: bool,
    pub margin_bottom: &'static str,
}

pub struct Detail<'a> {
    pub label: &'static str,
    /// A missing category still has a visible label and an empty native slot.
    pub value: Option<&'a str>,
    pub divider: bool,
}

pub enum Receipt<'a> {
    Viewer {
        attachments: &'a [Attachment],
        start: Callback<'a>,
        end: Callback<'a>,
    },
    Empty {
        tile: Visual,
        icon_size: f64,
        title: &'static str,
        description: &'static str,
    },
}

pub enum Action<'a> {
    Spinner {
        size: &'static str,
        color: &'static str,
    },
    Button {
        title: String,
        disabled: bool,
        height: f64,
        radius: f64,
        tint: &'static str,
        shadow: &'static str,
        text_color: &'static str,
        press: Callback<'a>,
    },
}

/// Scroll children in source order. The summary and action slots may be absent.
pub struct Content<'a> {
    pub scroll_enabled: bool,
    pub nested_scroll_enabled: bool,
    pub show_vertical_indicator: bool,
    pub hero: Hero<'a>,
    pub summary: Option<Summary<'a>>,
    pub details: Vec<Detail<'a>>,
    pub receipt_title: &'static str,
    pub receipt: Receipt<'a>,
    pub action: Option<Action<'a>>,
}

pub enum Body<'a> {
    Missing {
        message: &'static str,
        color: &'static str,
    },
    Content(Box<Content<'a>>),
}

pub struct View<'a> {
    scope: Rc<()>,
    pub header: Header<'a>,
    pub body: Body<'a>,
}

impl<'a> Expense<'a> {
    fn provider(&self) -> &'a str {
        self.organization
            .name
            .or(self.business_name)
            .unwrap_or("Healthcare Provider")
    }

    fn summary(&self) -> Summary<'a> {
        let org = &self.organization;
        let address = [
            Some(org.line.unwrap_or("Address not available")),
            org.city,
            org.state,
            org.postal_code,
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
        let image = match org.image {
            Some(Photo::Image(handle)) if !org.dummy => Some(Photo::Image(handle)),
            _ => org.fallback,
        };
        Summary {
            title: self.provider(),
            subtitle_primary: address,
            subtitle_secondary: None,
            image,
            interactive: false,
            margin_bottom: "1",
        }
    }

    fn details(&self, companions: &[CompanionName<'a>]) -> Vec<Detail<'a>> {
        let name = self
            .companion
            .filter(|id| !id.0.is_empty())
            .and_then(|id| companions.iter().find(|c| c.id == id))
            .and_then(|c| c.name);
        let mut rows = Vec::with_capacity(6);
        let mut push = |label, value| {
            rows.push(Detail {
                label,
                value,
                divider: true,
            })
        };
        push("Provider", Some(self.provider()));
        if let Some(s) = name.filter(|s| !s.is_empty()) {
            push("Companion", Some(s));
        }
        push("Category", self.category.map(category_label));
        if let Some(s) = self.subcategory.filter(|s| !matches!(*s, "" | "none")) {
            push("Sub category", Some(subcategory_label(self.category, s)));
        }
        if let Some(s) = self.visit_type.filter(|s| !matches!(*s, "" | "other")) {
            push("Visit type", Some(visit_label(s)));
        }
        if let Some(s) = self.description.filter(|s| !s.is_empty()) {
            push("Description", Some(s));
        }
        if let Some(last) = rows.last_mut() {
            last.divider = false;
        }
        rows
    }
}

#[derive(Default)]
pub struct Screen<'a> {
    current: Option<View<'a>>,
    external: Option<ExpenseId<'a>>,
    refresh: Option<ExpenseId<'a>>,
    pdf_interacting: bool,
}

impl<'a> Screen<'a> {
    pub fn view(&self) -> Option<&View<'a>> {
        self.current.as_ref()
    }
    pub fn unmount(&mut self) {
        *self = Self::default();
    }

    /// Consume the external expense refresh requested by the current mount.
    pub fn take_refresh(&mut self) -> Option<ExpenseId<'a>> {
        self.refresh.take()
    }

    /// Start a fresh mount after a viewer or store change.
    pub fn commit(&mut self, input: Snapshot<'a>, host: &impl Formatter) -> &View<'a> {
        self.unmount();
        self.update(input, host)
    }

    /// Replace the snapshot on the same mount. Keep the receipt gesture
    /// across redraws and refresh only on entry into an external expense.
    pub fn update(&mut self, input: Snapshot<'a>, host: &impl Formatter) -> &View<'a> {
        let route = input.route.unwrap_or(ExpenseId(""));
        let expense = input.expense.filter(|e| e.id == route);
        let editable = expense.is_some_and(|e| e.source == Some("external"));
        let external = (editable && !route.0.is_empty()).then_some(route);
        if self.external != external {
            self.external = external;
            self.refresh = external;
        }
        let scope = Rc::new(());
        let bind = |intent| Callback {
            scope: Rc::clone(&scope),
            intent,
        };
        let header = Header {
            title: if expense.is_some() {
                "Expense"
            } else {
                "Expenses"
            },
            back: bind(Some(Intent::Back)),
            glass: false,
            edit: editable.then(|| ("blackEdit", bind(Some(Intent::EditExpense(route))))),
            card_gap: if expense.is_some() { "4" } else { "3" },
            content_padding: "4",
        };
        let currency = match expense.map(|e| e.currency) {
            Some(code @ Code::Value(_)) => code,
            _ => match input.user_currency {
                Code::Missing => Code::Value("USD"),
                other => other,
            },
        };
        let amount = host.format_currency(Amount {
            value: expense.and_then(|e| e.amount).unwrap_or(0.0),
            currency,
            locale: "en-US",
            minimum_fraction_digits: 0.0,
        });
        let body = if let Some(e) = expense {
            let in_app = e.source == Some("inApp");
            let status = e.status.unwrap_or_default().to_uppercase();
            let pending = in_app && !matches!(status.as_str(), "PAID" | "REFUNDED" | "CANCELLED");
            let action = if !(in_app && (pending || e.has_invoice)) {
                None
            } else if input.loading {
                Some(Action::Spinner {
                    size: "small",
                    color: "blueText",
                })
            } else {
                Some(Action::Button {
                    title: if pending {
                        format!("Pay {amount}")
                    } else {
                        "View Invoice".into()
                    },
                    disabled: input.processing,
                    height: 48.,
                    radius: 16.,
                    tint: "secondary",
                    shadow: "medium",
                    text_color: "ctaText",
                    press: bind((!input.processing).then_some(Intent::Primary(e.subject))),
                })
            };
            let receipt = match e.attachments {
                Some(files) if !files.is_empty() => Receipt::Viewer {
                    attachments: files,
                    start: bind(Some(Intent::PdfTouch { interacting: true })),
                    end: bind(Some(Intent::PdfTouch { interacting: false })),
                },
                _ => Receipt::Empty {
                    tile: Visual {
                        icon: "receipt-outline",
                        background: "avatarAmberBg",
                        color: "avatarAmberInk",
                    },
                    icon_size: 18.,
                    title: "No attachments",
                    description: "There are no files attached to this expense.",
                },
            };
            Body::Content(Box::new(Content {
                scroll_enabled: !self.pdf_interacting,
                nested_scroll_enabled: true,
                show_vertical_indicator: false,
                hero: Hero {
                    tile: visual(e.category),
                    tile_size: 64.,
                    icon_size: 28.,
                    amount,
                    title: e.title,
                    date: e.hero_date,
                    badge: badge(in_app, pending),
                    text_styles: [
                        HeroText {
                            typography: "amountHero",
                            color: "ink",
                            size: Some(36.),
                            line_height: Some(40.),
                            weight: None,
                            tabular_nums: true,
                        },
                        HeroText {
                            typography: "bodyMedium",
                            color: "inkBody",
                            size: Some(15.5),
                            line_height: None,
                            weight: Some("600"),
                            tabular_nums: false,
                        },
                        HeroText {
                            typography: "body13",
                            color: "inkMuted",
                            size: None,
                            line_height: None,
                            weight: None,
                            tabular_nums: false,
                        },
                    ],
                },
                summary: (in_app && e.subject.invoice_data.is_some()).then(|| e.summary()),
                details: e.details(input.companions),
                receipt_title: "Receipt",
                receipt,
                action,
            }))
        } else {
            Body::Missing {
                message: "Expense not found",
                color: "textSecondary",
            }
        };
        self.current.insert(View {
            scope,
            header,
            body,
        })
    }

    /// Pass the current back-stack answer for a Back press. Other controls
    /// ignore it. Only PDF touch changes the in-memory presentation.
    pub fn invoke(&mut self, callback: &Callback<'a>, can_go_back: bool) -> Option<Intent<'a>> {
        let view = self.current.as_mut()?;
        if !Rc::ptr_eq(&view.scope, &callback.scope) {
            return None;
        }
        let intent = callback.intent?;
        match intent {
            Intent::Back if !can_go_back => return None,
            Intent::PdfTouch { interacting } => {
                if let Body::Content(body) = &mut view.body {
                    self.pdf_interacting = interacting;
                    body.scroll_enabled = !interacting;
                }
            }
            _ => {}
        }
        Some(intent)
    }
}
