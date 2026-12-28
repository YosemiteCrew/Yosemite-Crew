use serde::Serialize;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    BannerRetry,
    Retry,
    OpenSaved,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Button {
    pub action: Action,
    #[serde(rename = "testID")]
    pub test_id: &'static str,
    pub accessibility_role: &'static str,
    pub accessibility_label: &'static str,
    pub text: &'static str,
}

impl Action {
    fn button(self) -> Button {
        let (test_id, label, text) = match self {
            Self::BannerRetry => ("network-offline-banner-retry", "Retry connection", "Retry"),
            Self::Retry => ("network-offline-retry", "Try again", "Try again"),
            Self::OpenSaved => (
                "network-offline-open-saved",
                "Open saved records",
                "Open saved records",
            ),
        };
        Button {
            action: self,
            test_id,
            accessibility_role: "button",
            accessibility_label: label,
            text,
        }
    }
}

#[derive(Serialize)]
pub struct Icon {
    pub name: &'static str,
    pub size: u8,
}

#[derive(Serialize)]
pub struct Banner {
    pub icon: Icon,
    pub text: &'static str,
    pub retry: Button,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineState {
    pub icon: Icon,
    pub title: &'static str,
    pub body: &'static str,
    pub retry_icon: Icon,
    pub retry: Button,
    pub open_saved: Button,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Behavior {
    pub pan_down_to_close: bool,
    pub backdrop: bool,
    pub handle_panning_gesture: bool,
    pub content_panning_gesture: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Presentation {
    pub snap_points: [&'static str; 1],
    pub initial_index: i32,
    pub z_index: u16,
    pub behavior: Behavior,
    pub backdrop_opacity: f64,
    pub backdrop_appears_on_index: i32,
    pub backdrop_disappears_on_index: i32,
    pub backdrop_press_behavior: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom_inset: Option<f64>,
    pub content_type: &'static str,
    pub banner: Banner,
    pub state: OfflineState,
}

pub enum Command {
    SnapToIndex(i32),
    Close,
    Refresh(Refresh),
}

/// Completing a retry leaves the sheet and connection state unchanged.
pub struct Refresh(());

pub struct Warning<E> {
    pub message: &'static str,
    pub error: E,
}

impl Refresh {
    pub fn finish<E>(self, result: Result<Option<bool>, E>) -> Option<Warning<E>> {
        result.err().map(|error| Warning {
            message: "[Network] Could not refresh the connection status",
            error,
        })
    }
}

struct Mounted {
    visible: Cell<bool>,
    inner_attached: Cell<bool>,
    send: Box<dyn Fn(Command)>,
}

/// A callback retained after the sheet is removed cannot control its replacement.
#[derive(Clone)]
pub struct Callbacks(Weak<Mounted>);

impl Callbacks {
    fn show(&self, visible: bool, command: Command) {
        if let Some(sheet) = self.0.upgrade() {
            sheet.visible.set(visible);
            if sheet.inner_attached.get() {
                (sheet.send)(command);
            }
        }
    }

    pub fn open(&self) {
        self.show(true, Command::SnapToIndex(0));
    }

    pub fn close(&self) {
        self.show(false, Command::Close);
    }

    pub fn index_changed(&self, index: i32) {
        if let Some(sheet) = self.0.upgrade() {
            sheet.visible.set(index != -1);
        }
    }

    pub fn press(&self, action: Action) {
        match action {
            Action::OpenSaved => self.close(),
            Action::BannerRetry | Action::Retry => {
                if let Some(sheet) = self.0.upgrade() {
                    (sheet.send)(Command::Refresh(Refresh(())));
                }
            }
        }
    }
}

/// The reference has a stable identity even while its current handle is missing.
#[derive(Clone, Default)]
pub struct SheetRef(Rc<RefCell<Weak<Mounted>>>);

impl SheetRef {
    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub fn current(&self) -> Option<Callbacks> {
        let handle = self.0.borrow();
        handle.upgrade().map(|_| Callbacks(handle.clone()))
    }
}

pub struct Sheet {
    mounted: Rc<Mounted>,
    reference: Option<SheetRef>,
    bottom_inset: Option<f64>,
}

impl Sheet {
    pub fn new(
        bottom_inset: Option<f64>,
        inner_attached: bool,
        send: impl Fn(Command) + 'static,
    ) -> Self {
        Self {
            mounted: Rc::new(Mounted {
                visible: Cell::new(false),
                inner_attached: Cell::new(inner_attached),
                send: Box::new(send),
            }),
            reference: None,
            bottom_inset,
        }
    }

    pub fn callbacks(&self) -> Callbacks {
        Callbacks(Rc::downgrade(&self.mounted))
    }

    pub fn attach(&mut self, reference: Option<&SheetRef>) {
        let handle = Rc::downgrade(&self.mounted);
        if let Some(previous) = self.reference.take() {
            let mut slot = previous.0.borrow_mut();
            if slot.ptr_eq(&handle) {
                *slot = Weak::new();
            }
        }
        if let Some(next) = reference {
            next.0.replace(handle);
            self.reference = Some(next.clone());
        }
    }

    pub fn set_inner_attached(&self, attached: bool) {
        self.mounted.inner_attached.set(attached);
    }

    pub fn set_bottom_inset(&mut self, inset: Option<f64>) {
        self.bottom_inset = inset;
    }

    pub fn visible(&self) -> bool {
        self.mounted.visible.get()
    }

    pub fn presentation(&self) -> Presentation {
        Presentation {
            snap_points: ["50%"],
            initial_index: -1,
            z_index: 250,
            behavior: Behavior {
                pan_down_to_close: false,
                backdrop: self.visible(),
                handle_panning_gesture: false,
                content_panning_gesture: false,
            },
            backdrop_opacity: 0.5,
            backdrop_appears_on_index: 0,
            backdrop_disappears_on_index: -1,
            backdrop_press_behavior: "none",
            bottom_inset: self.bottom_inset,
            content_type: "view",
            banner: Banner {
                icon: Icon {
                    name: "cloud-offline-outline",
                    size: 13,
                },
                text: "No connection · showing saved records",
                retry: Action::BannerRetry.button(),
            },
            state: OfflineState {
                icon: Icon {
                    name: "cloud-offline-outline",
                    size: 42,
                },
                title: "You're offline",
                body: "Your saved records still work. Booking, chat and sync will pick up where you left off once you're back.",
                retry_icon: Icon {
                    name: "refresh-outline",
                    size: 18,
                },
                retry: Action::Retry.button(),
                open_saved: Action::OpenSaved.button(),
            },
        }
    }
}

pub struct NavigatorSheet {
    reference: Rc<SheetRef>,
    sheet: Sheet,
}

impl NavigatorSheet {
    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    /// Attaching a handle alone does not replay a previous connection event.
    pub fn set_handle_attached(&mut self, attached: bool) {
        self.sheet
            .attach(attached.then_some(self.reference.as_ref()));
    }
}

/// Only the connection flag determines whether to show the offline sheet.
pub fn is_connected(info: &Value) -> Option<bool> {
    info.get("isConnected").and_then(Value::as_bool)
}

pub struct NetworkProvider {
    online: bool,
    bound: Option<SheetRef>,
    navigator: Weak<SheetRef>,
}

pub fn use_network_status(
    provider: Option<&NetworkProvider>,
) -> Result<&NetworkProvider, &'static str> {
    provider.ok_or("useNetworkStatus must be used within NetworkProvider")
}

impl NetworkProvider {
    pub fn new(connected: Option<bool>) -> Self {
        Self {
            online: connected.unwrap_or(true),
            bound: None,
            navigator: Weak::new(),
        }
    }

    pub fn is_online(&self) -> bool {
        self.online
    }

    pub fn sheet_ref(&self) -> Option<&SheetRef> {
        self.bound.as_ref()
    }

    pub fn connected(&mut self, connected: Option<bool>) {
        let online = connected.unwrap_or(true);
        if self.online != online {
            self.online = online;
            self.sync();
        }
    }

    pub fn set_network_sheet_ref(&mut self, reference: &SheetRef) {
        if self.bound.as_ref().is_none_or(|old| !old.same(reference)) {
            self.bound = Some(reference.clone());
            self.sync();
        }
    }

    fn sync(&mut self) {
        if let Some(handle) = self.bound.as_ref().and_then(SheetRef::current) {
            self.present(&handle);
        }
        // A mounted navigator reasserts its ref when the context setter changes.
        if let Some(nav) = self.navigator.upgrade()
            && self.bound.as_ref().is_none_or(|old| !old.same(&nav))
            && let Some(handle) = nav.current()
        {
            self.bound = Some(nav.as_ref().clone());
            self.present(&handle);
        }
    }

    fn present(&self, handle: &Callbacks) {
        if self.online {
            handle.close();
        } else {
            handle.open();
        }
    }

    pub fn mount_navigator(
        &mut self,
        handle_attached: bool,
        inner_attached: bool,
        send: impl Fn(Command) + 'static,
    ) -> NavigatorSheet {
        let reference = Rc::new(SheetRef::default());
        let mut nav = NavigatorSheet {
            reference: reference.clone(),
            sheet: Sheet::new(None, inner_attached, send),
        };
        nav.set_handle_attached(handle_attached);
        self.navigator = Rc::downgrade(&reference);
        if reference.current().is_some() {
            self.set_network_sheet_ref(&reference);
        }
        nav
    }
}
