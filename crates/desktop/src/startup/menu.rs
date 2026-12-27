//! Native application menu. Only opaque callbacks leave the builder.
//! No renderer IPC, command lookup by label, or user-supplied navigation.
use super::*;
use crate::tabs::surfaces::Lifetime;
use palette::Surface;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}
pub struct Config<'a> {
    pub platform: Platform,
    pub packaged: bool,
    pub locale: Option<&'a str>,
    pub app_name: &'a str,
    pub provider: &'a str,
    pub help: &'a [(&'a str, &'a str)],
}
/// Fixed requests. The adapter owns all native behavior and must atomically
/// match the surface, generation and lock state before any delivery.
#[derive(Clone)]
pub enum MenuEffect {
    Quit,
    CheckForUpdates,
    Print,
    External(Url),
    Find,
    Next,
    Previous,
    DeveloperTools,
    Back,
    Forward,
    VerifyAuditTrail,
    ExportCsDailyLog,
    ShowDeaStatus,
    GenerateDeaReportAction,
    ShowPmpStatus,
    OpenVaultWindow,
    ShowVaultInfo,
    BackUpNow,
    SavePageAsPdf,
    OpenOnSecondScreen,
    ShowPrintStatus,
    StartTelehealth,
    ExportDiagnostics,
    Cheatsheet(u64),
}
#[derive(Clone)]
enum Command {
    Host(MenuEffect),
    Palette,
    Settings,
    New,
    Close,
    Reopen,
    Search,
    Home,
    Browser,
    Vertical,
    Split,
    Sheet,
    Help(String),
}
#[derive(Clone, Copy)]
struct Stamp {
    key: Key,
    epoch: Key,
    instance: Key,
    owner: Lifetime,
}
#[derive(Clone)]
pub struct Click {
    stamp: Stamp,
    command: Command,
}
#[derive(Default)]
pub struct Item {
    pub label: Option<String>,
    pub role: Option<&'static str>,
    pub accelerator: Option<&'static str>,
    pub separator: bool,
    pub submenu: Option<Vec<Item>>,
    pub click: Option<Click>,
}
/// Supply only trusted shell configuration. Replace the whole template
/// synchronously. A failed install must leave the previous menu intact.
/// Dispatch clicks synchronously from the native owner, never from IPC.
pub trait Adapter: controls::Native {
    fn config(&self) -> Config<'_>;
    fn install(&mut self, key: Key, tree: Vec<Item>) -> bool;
    fn request(&mut self, target: Surface, effect: MenuEffect) -> bool;
    fn has_view(&self, key: Key, view: u64) -> bool;
}
fn role(r: &'static str) -> Item {
    Item {
        role: Some(r),
        ..Item::default()
    }
}
fn sep() -> Item {
    Item {
        separator: true,
        ..Item::default()
    }
}
fn group(label: &str, items: Vec<Item>) -> Item {
    Item {
        label: Some(label.into()),
        submenu: Some(items),
        ..Item::default()
    }
}
fn tree(c: Config<'_>, stamp: Stamp, split: bool) -> Vec<Item> {
    use Command::*;
    use MenuEffect::*;
    let mac = c.platform == Platform::Mac;
    let es = c
        .locale
        .unwrap_or_default()
        .split(['-', '_'])
        .next()
        .unwrap()
        .eq_ignore_ascii_case("es");
    let updates = if es {
        "Buscar actualizaciones..."
    } else {
        "Check for Updates..."
    };
    let quit = if es {
        "Salir de Yosemite Crew PIMS"
    } else {
        "Quit Yosemite Crew PIMS"
    };
    let action = |label: &str, accelerator, command| Item {
        label: Some(label.into()),
        accelerator,
        click: Some(Click { stamp, command }),
        ..Item::default()
    };
    let plain = |name: &str, op| action(name, None, Host(op));
    let palette = || {
        action(
            "Command Palette…",
            Some(if mac { "Cmd+Shift+P" } else { "Ctrl+Shift+P" }),
            Palette,
        )
    };
    let settings = || {
        action(
            "Preferences…",
            Some(if mac { "Cmd+," } else { "Ctrl+," }),
            Settings,
        )
    };
    let mut out = vec![];
    if mac {
        out.push(group(
            c.app_name,
            vec![
                role("about"),
                plain(updates, CheckForUpdates),
                sep(),
                palette(),
                settings(),
                sep(),
                role("services"),
                sep(),
                role("hide"),
                role("hideOthers"),
                role("unhide"),
                sep(),
                action(quit, Some("Cmd+Q"), Host(Quit)),
            ],
        ))
    }
    let mut file = vec![
        action("New Tab", Some("CmdOrCtrl+T"), New),
        action("Close Tab", Some("CmdOrCtrl+W"), Close),
        action("Reopen Closed Tab", Some("CmdOrCtrl+Shift+T"), Reopen),
        action("Search Tabs…", Some("CmdOrCtrl+Shift+Y"), Search),
        sep(),
        action("Home", Some("CmdOrCtrl+Shift+H"), Home),
        action("Print...", Some("CmdOrCtrl+P"), Host(Print)),
        action("Open in Browser", Some("CmdOrCtrl+Shift+B"), Browser),
        sep(),
    ];
    if !mac {
        file.extend([palette(), sep(), settings()])
    }
    file.extend([
        sep(),
        Item {
            label: Some("Close Window".into()),
            accelerator: Some("Shift+CmdOrCtrl+W"),
            ..role("close")
        },
    ]);
    if !mac {
        file.push(role("quit"))
    }
    out.push(group("File", file));
    out.push(group(
        "Edit",
        vec![
            role("undo"),
            role("redo"),
            sep(),
            role("cut"),
            role("copy"),
            role("paste"),
            role("selectAll"),
            sep(),
            action("Find…", Some("CmdOrCtrl+F"), Host(Find)),
            action("Find Next", Some("CmdOrCtrl+G"), Host(Next)),
            action("Find Previous", Some("CmdOrCtrl+Shift+G"), Host(Previous)),
        ],
    ));
    let mut view = vec![role("reload"), role("forceReload")];
    if !c.packaged {
        view.push(action(
            "Toggle Developer Tools",
            Some(if mac { "Alt+Cmd+I" } else { "Ctrl+Shift+I" }),
            Host(DeveloperTools),
        ))
    }
    view.extend([
        sep(),
        role("resetZoom"),
        role("zoomIn"),
        role("zoomOut"),
        sep(),
        action("Toggle Vertical Tabs", Some("CmdOrCtrl+Shift+E"), Vertical),
        action(
            if split {
                "Close Split View"
            } else {
                "Split View"
            },
            Some("CmdOrCtrl+Shift+\\"),
            Split,
        ),
        sep(),
        role("togglefullscreen"),
    ]);
    out.push(group("View", view));
    out.push(group(
        "Navigate",
        vec![
            action("Back", Some("Alt+Left"), Host(Back)),
            action("Forward", Some("Alt+Right"), Host(Forward)),
        ],
    ));
    out.push(group(
        "Compliance",
        vec![
            plain("Verify Audit Trail Integrity", VerifyAuditTrail),
            plain("Export Controlled-Substance Daily Log", ExportCsDailyLog),
            sep(),
            plain("DEA Renewal Status", ShowDeaStatus),
            plain("Generate DEA Biennial Report…", GenerateDeaReportAction),
            plain("PMP Reporting…", ShowPmpStatus),
        ],
    ));
    out.push(group(
        "Data",
        vec![
            plain("Document Vault Browser…", OpenVaultWindow),
            plain("Document Vault Info", ShowVaultInfo),
            sep(),
            plain("Back Up Data Now", BackUpNow),
        ],
    ));
    out.push(group(
        "Tools",
        vec![
            plain("Save Page as PDF...", SavePageAsPdf),
            plain("Open on Second Screen", OpenOnSecondScreen),
            plain("Printing & Label Status", ShowPrintStatus),
            sep(),
            plain(c.provider, StartTelehealth),
        ],
    ));
    let mut help = vec![
        action("Keyboard Shortcuts", Some("CmdOrCtrl+/"), Sheet),
        sep(),
        plain(updates, CheckForUpdates),
        sep(),
        plain("Export Diagnostics...", ExportDiagnostics),
        sep(),
    ];
    help.extend(
        c.help
            .iter()
            .map(|(name, url)| action(name, None, Help((*url).into()))),
    );
    if !mac {
        help.extend([sep(), role("about")])
    }
    out.push(Item {
        submenu: Some(help),
        ..role("help")
    });
    out
}
fn applied(ok: bool) -> Result {
    ok.then_some(()).ok_or(Error::Host)
}
fn external(raw: &str) -> Result<Url> {
    Url::parse(raw)
        .ok()
        .filter(|u| {
            matches!(u.scheme(), "https" | "http" | "mailto")
                && u.username().is_empty()
                && u.password().is_none()
        })
        .ok_or(Error::Tab(tabs::Error::Forbidden))
}
impl<S: Storage> Desktop<S> {
    /// Called by the trusted startup adapter when the menu surface is ready.
    pub fn install_menu(&mut self, key: Key, h: &mut dyn Adapter) -> Result {
        let w = self.live(key, h)?;
        if self.closing || self.revoked {
            return Err(Error::Stale);
        }
        let view = w.active().map_or(0, |t| t.view);
        let (t, _) = h.palette(key, view).ok_or(Error::Stale)?;
        if t.key != key || t.view != view {
            return Err(Error::Stale);
        }
        let stamp = Stamp {
            key,
            epoch: w.control_epoch,
            owner: t.owner,
            instance: Key::fresh(),
        };
        let items = tree(h.config(), stamp, w.tabs.state().split_id.is_some());
        applied(h.install(key, items))?;
        self.window.as_mut().unwrap().menu = Some(stamp.instance);
        Ok(())
    }
    pub fn menu_click(&mut self, click: &Click, now: u64, h: &mut dyn Adapter) -> Result {
        use Command::*;
        let s = click.stamp;
        let k = s.key;
        let w = self.live(k, h)?;
        if self.revoked || self.closing || w.menu != Some(s.instance) || w.control_epoch != s.epoch
        {
            return Err(Error::Stale);
        }
        let view = w.active().map_or(0, |t| t.view);
        let (t, url) = h.palette(k, view).ok_or(Error::Stale)?;
        if t.owner != s.owner || t.key != k || t.view != view {
            return Err(Error::Stale);
        }
        if matches!(click.command, Host(MenuEffect::Quit)) {
            return applied(h.request(t, MenuEffect::Quit));
        }
        if self.palette_target(k, h)? != t {
            return Err(Error::Stale);
        }
        let state = w.tabs.state();
        let id;
        let action = match &click.command {
            Host(op) => return applied(h.request(t, op.clone())),
            Palette => return self.open_palette(t, h),
            Settings => return applied(h.palette_effect(t, palette::Op::Settings)),
            Home => {
                self.pending_page = None;
                return applied(h.apply(
                    k,
                    &self.policy,
                    &Step::Load(view, self.policy.start().clone()),
                ));
            }
            Browser => {
                let raw = if url.is_empty() {
                    self.policy.start().as_str()
                } else {
                    url
                };
                if !self.policy.allows(raw) {
                    return Err(Error::Tab(tabs::Error::Forbidden));
                }
                let dest = external(raw)?;
                return applied(h.request(t, MenuEffect::External(dest)));
            }
            Help(raw) => return applied(h.request(t, MenuEffect::External(external(raw)?))),
            New if !w.entered => return self.handle(k, Event::Enter, now, h),
            New => {
                let raw = if self.policy.allows(url) {
                    url
                } else {
                    self.policy.start().as_str()
                }
                .to_owned();
                return self.handle(
                    k,
                    Event::Tab(Action::Open {
                        url: Some(&raw),
                        title: "",
                        pinned: false,
                    }),
                    now,
                    h,
                );
            }
            Close => {
                let Some(active) = state.active_id else {
                    return Ok(());
                };
                id = active.to_owned();
                Action::Close(&id)
            }
            Reopen if state.closed_stack.is_empty() || !w.entered => return Ok(()),
            Reopen => Action::Reopen,
            Split if state.split_id.is_some() => Action::Split(None),
            Split => {
                let Some(other) = state
                    .tabs
                    .iter()
                    .find(|tab| Some(tab.id.as_str()) != state.active_id)
                else {
                    return Ok(());
                };
                if !h.has_view(k, other.view) || self.palette_target(k, h)? != t {
                    return Err(Error::Stale);
                }
                id = other.id.clone();
                Action::Split(Some(&id))
            }
            Vertical => {
                let orientation = if state.orientation == Orientation::Vertical {
                    Orientation::Horizontal
                } else {
                    Orientation::Vertical
                };
                let w = self.window.as_mut().unwrap();
                w.batch
                    .steps
                    .push_back(Step::Tab(crate::tabs::Effect::SetOrientation(orientation)));
                w.tabs
                    .dispatch(
                        Action::Resize(Layout {
                            width: t.width,
                            height: t.height,
                            orientation,
                        }),
                        now as i64,
                        &mut w.batch,
                    )
                    .map_err(Error::Tab)?;
                return self.flush(k, h);
            }
            Search | Sheet => {
                if !w.entered {
                    return Ok(());
                }
                let Some(chrome) = h.chrome(k, w.bar) else {
                    return Ok(());
                };
                if self.palette_target(k, h)? != t {
                    return Err(Error::Stale);
                }
                if matches!(click.command, Sheet) {
                    return applied(h.request(t, MenuEffect::Cheatsheet(chrome)));
                }
                applied(h.palette_effect(t, palette::Op::Overlay(chrome)))?;
                if h.chrome(k, w.bar) != Some(chrome) || self.palette_target(k, h)? != t {
                    return Err(Error::Stale);
                }
                return applied(h.palette_effect(t, palette::Op::Search(chrome)));
            }
        };
        self.handle(k, Event::Tab(action), now, h)
    }
}
