//! UI-thread owner for AppNavigator's single mounted child. Deliver host
//! replies after the current call returns. Render after store or accessibility
//! replies. Feed tab callbacks the current trusted props, including access.
//! The host owns the native views and executes any returned UI intents.

use crate::navigator::{Alias, Auth, AuthKey, Destination, Effect, Event, Navigator, Root};
use crate::onboarding::{Accessibility, Action, Page, Screen, Scroll, Slide, Storage, Store};
use crate::tabs::{Frame, Host, Layout, Props, Tab, Tabs};
use crate::task_record::collection::{
    Collection,
    editor::{Editor, Effects},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Weak},
};

/// A callback binding cannot keep the child alive, even across a remount
/// of the same route. Its identity is also unique across applications.
#[derive(Clone, Debug)]
pub struct Mount(Weak<()>);

impl Mount {
    pub fn is_live(&self) -> bool {
        self.0.strong_count() != 0
    }
}

impl PartialEq for Mount {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for Mount {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct View {
    pub root: Root,
    pub mount: Mount,
}

/// Send this opaque binding to the task worker when the main screen appears.
/// It cannot prolong the session or keep a retired screen alive.
pub struct TaskBinding {
    mount: Mount,
    profile: Weak<()>,
}

/// Create one on the editor thread. Keep it through a temporary loading screen,
/// and drop it on sign-out. Forward results to the UI with their original Mount.
#[derive(Default)]
pub struct TaskWorker {
    active: Option<Rc<Tasks>>,
}

impl TaskWorker {
    pub fn bind(&mut self, binding: TaskBinding) -> Option<Rc<Tasks>> {
        if !binding.mount.is_live() {
            return None;
        }
        let data = match &self.active {
            Some(current) if current.binding.mount.is_live() => {
                return (current.binding.mount == binding.mount).then(|| Rc::clone(current));
            }
            Some(current) if current.binding.profile.ptr_eq(&binding.profile) => {
                current.data.try_borrow_mut().ok()?.remount();
                Rc::clone(&current.data)
            }
            _ => Rc::default(),
        };
        let tasks = Rc::new(Tasks { binding, data });
        self.active = Some(Rc::clone(&tasks));
        Some(tasks)
    }
}

/// Keep the screen identity supplied when opening this account's services.
/// Restore the account separately before opening its saved reminders.
pub trait MountedEffects: Effects {
    fn task_mount(&self) -> Option<&Mount>;
}

/// Task state for one mounted account. Pending operations can outlive
/// their screen, but cannot move to the next account.
pub struct Tasks {
    binding: TaskBinding,
    data: Rc<RefCell<Collection>>,
}

impl Tasks {
    /// Apply a store change only while this account is still on screen.
    pub fn update<R>(&self, change: impl FnOnce(&mut Collection) -> R) -> Option<R> {
        if !self.binding.mount.is_live() {
            return None;
        }
        let mut data = self.data.try_borrow_mut().ok()?;
        let result = change(&mut data);
        self.binding.mount.is_live().then_some(result)
    }

    pub fn editor<'a, E: MountedEffects>(&'a self, effects: &'a E) -> Option<Editor<'a, E>> {
        if effects.task_mount()? != &self.binding.mount {
            return None;
        }
        let _available = self.data.try_borrow().ok()?;
        self.binding
            .mount
            .is_live()
            .then(|| Editor::new(&self.data, effects).on_mount(self.binding.mount.clone()))
    }
}

enum Child<S> {
    Onboarding(Screen<S>),
    Auth(AuthKey),
    Main(Option<Alias>, Tabs),
}

impl<S> Child<S> {
    fn matches(&self, destination: &Destination, subject: Option<Alias>) -> bool {
        match (self, destination) {
            (Self::Onboarding(_), Destination::Onboarding) => true,
            (Self::Auth(old), Destination::Auth { key, .. }) => old == key,
            (Self::Main(owner, ..), Destination::Main) => *owner == subject,
            _ => false,
        }
    }
}

struct Mounted<S> {
    // Drop the identity before the screen runs its accessibility cleanup.
    identity: Arc<()>,
    child: Child<S>,
}

impl<S> Mounted<S> {
    fn binding(&self) -> Mount {
        Mount(Arc::downgrade(&self.identity))
    }
}

pub struct Application<S: Storage + 'static, A: Accessibility> {
    mounted: Option<Mounted<S>>,
    navigator: Navigator<S>,
    store: Rc<Store<S>>,
    accessibility: A,
    subject: Option<Alias>,
    profile: Arc<()>,
}

impl<S: Storage + 'static, A: Accessibility> Application<S, A> {
    /// The navigator owns both selectors and the host event subscription.
    /// Use the same store for every child, including after a loading gap.
    pub fn mount(
        store: Rc<Store<S>>,
        auth: Auth,
        accessibility: A,
        send: impl Fn(Effect) + 'static,
    ) -> Self {
        Self {
            mounted: None,
            subject: auth.user.as_ref().map(|u| u.key),
            profile: Arc::default(),
            navigator: Navigator::mount(store.clone(), auth, send),
            store,
            accessibility,
        }
    }

    pub fn update(&mut self, auth: Auth) -> Option<View> {
        let subject = auth.user.as_ref().map(|u| u.key);
        if self.subject != subject
            || !auth.signed_in
            || !auth.user.as_ref().is_some_and(|user| user.linked)
        {
            self.profile = Arc::default();
        }
        self.subject = subject;
        self.navigator.update(auth);
        self.render()
    }

    pub fn handle(&mut self, event: Event) -> Option<View> {
        self.navigator.handle(event);
        self.render()
    }

    /// The navigator alone selects the route. A fresh descriptor with the
    /// same key updates the host's props without replacing its mounted child.
    pub fn render(&mut self) -> Option<View> {
        let Some(root) = self.navigator.root() else {
            self.mounted = None;
            return None;
        };
        if let Some(mounted) = &self.mounted
            && mounted.child.matches(&root.screen, self.subject)
        {
            return Some(View {
                root,
                mount: mounted.binding(),
            });
        }

        self.mounted = None;
        let identity = Arc::new(());
        let child = match &root.screen {
            Destination::Onboarding => Child::Onboarding(self.store.mount(&self.accessibility)?),
            Destination::Auth { key, .. } => Child::Auth(*key),
            Destination::Main => Child::Main(self.subject, Tabs::default()),
        };
        let mounted = Mounted { identity, child };
        let mount = mounted.binding();
        self.mounted = Some(mounted);
        Some(View { root, mount })
    }

    fn current(&mut self, mount: &Mount) -> Option<&mut Child<S>> {
        if self.mounted.as_ref()?.binding() != *mount {
            return None;
        }
        // A write may have settled between drawing a page and its callback.
        if self.render()?.mount != *mount {
            return None;
        }
        self.mounted.as_mut().map(|m| &mut m.child)
    }

    fn screen(&mut self, mount: &Mount) -> Option<&mut Screen<S>> {
        match self.current(mount)? {
            Child::Onboarding(screen) => Some(screen),
            _ => None,
        }
    }

    pub fn page(&mut self, mount: &Mount, item: Slide, width: f64, height: f64) -> Option<Page> {
        Some(self.screen(mount)?.present(item, width, height))
    }

    pub fn viewable_items_changed(&mut self, mount: &Mount, items: &[Option<Slide>]) {
        if let Some(screen) = self.screen(mount) {
            screen.viewable_items_changed(items);
        }
    }

    #[must_use]
    pub fn press_onboarding(
        &mut self,
        mount: &Mount,
        item: Slide,
        action: Action,
    ) -> Option<Scroll> {
        self.screen(mount)?.press(item, action)
    }

    pub fn task_binding(&mut self, mount: &Mount) -> Option<TaskBinding> {
        match self.current(mount)? {
            Child::Main(..) => Some(TaskBinding {
                mount: mount.clone(),
                profile: Arc::downgrade(&self.profile),
            }),
            _ => None,
        }
    }

    fn tabs(&mut self, mount: &Mount) -> Option<&mut Tabs> {
        match self.current(mount)? {
            Child::Main(_, tabs) => Some(tabs),
            _ => None,
        }
    }

    /// Apply the returned frame's effects once, even when its bar is hidden.
    pub fn render_tabs<'a>(&mut self, mount: &Mount, props: &Props<'a>) -> Option<Frame<'a>> {
        Some(self.tabs(mount)?.render(props))
    }

    pub fn tab_layout(&mut self, mount: &Mount, index: usize, layout: Layout) {
        if let Some(tabs) = self.tabs(mount) {
            tabs.layout(index, layout);
        }
    }

    pub fn press_tab<'a>(
        &mut self,
        mount: &Mount,
        props: &Props<'a>,
        index: usize,
        host: &mut impl Host<'a>,
    ) {
        if let Some(tabs) = self.tabs(mount) {
            tabs.press(props, index, host);
        }
    }

    /// Only for independent native listener events. press_tab already runs
    /// the registered interceptor as part of the button's emission.
    pub fn intercept_tab<'a>(
        &mut self,
        mount: &Mount,
        tab: Tab,
        props: &Props<'a>,
        host: &mut impl Host<'a>,
    ) -> bool {
        self.tabs(mount).is_some() && Tabs::intercept(tab, props, host)
    }

    pub fn dispose(&mut self) {
        self.mounted = None;
        self.profile = Arc::default();
        self.navigator.dispose();
    }
}
