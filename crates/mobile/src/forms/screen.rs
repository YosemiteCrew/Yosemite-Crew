//! Appointment form presentation. Only an authenticated read can supply an entry.
use super::*;
use serde_json::Map;

type Result<T> = std::result::Result<T, &'static str>;

/// Resolve only the requested appointment and its companion within this account.
pub trait DisplayHost: Host {
    fn details(&self, account: &Account, appointment: &str) -> Option<Details>;
    /// Short en-US month, day and year, with local ISO date fallback. Invalid dates display blank.
    fn display_date(&self, value: &str) -> String;
    fn message(&self, key: &str) -> String;
}
#[derive(Clone, Default, PartialEq)]
pub struct Details {
    pub organisation: String,
    pub date: String,
    pub companion: String,
    pub companion_id: Option<String>,
    pub first: String,
    pub last: String,
    pub email: String,
    pub service: Option<String>,
    pub species: Option<String>,
}
/// A selection belongs to one Forms instance and expires on replacement or reset.
pub struct Selection(Arc<()>);
/// Dispatch by field id and option index from the current ordered controls.
/// Hidden fields are omitted. Display-only buttons have no corresponding action.
pub enum Action<'a> {
    Render,
    Back,
    KeepEditing,
    Discard,
    DismissKeyboard,
    Text(&'a str, &'a str),
    Check(&'a str, bool),
    Choose(&'a str, usize),
    Submit(&'a mut Preview),
}
/// In-memory receiver only. No transport, navigation or persistence.
#[derive(Default)]
pub struct Preview(Option<(Arc<()>, Intent)>);
pub struct Intent {
    pub appointment: String,
    pub companion: Option<String>,
    pub form: V,
    pub version: V,
    pub answers: V,
    pub source: String,
    pub epoch: u64,
}
impl Preview {
    pub(super) fn consume(mut self, state: &State) -> Option<(Intent, Details)> {
        let (key, intent) = self.0.take()?;
        let e = state.screen.as_ref()?;
        if !Arc::ptr_eq(&key, &e.revision) || e.lookup(state) != e.entry || e.readonly() {
            return None;
        }
        Some((intent, e.details.clone()?))
    }

    pub fn take(&mut self, forms: &mut Forms, h: &impl DisplayHost) -> Option<Intent> {
        let (key, intent) = self.0.take()?;
        forms.validate(h).ok()?;
        let e = forms.state.screen.as_ref()?;
        if !Arc::ptr_eq(&key, &e.revision)
            || e.lookup(&forms.state) != e.entry
            || e.details != h.details(&forms.account, &e.appointment)
        {
            return None;
        }
        forms.validate(h).ok()?;
        Some(intent)
    }
}
#[derive(Default)]
pub(super) struct Editor {
    key: Arc<()>,
    revision: Arc<()>,
    appointment: String,
    id: String,
    allow_sign: bool,
    focused: bool,
    details: Option<Details>,
    entry: V,
    values: Map<String, V>,
    drafts: HashMap<String, String>,
    dirty: bool,
    confirm: bool,
    error: Option<String>,
}
impl Forms {
    pub fn open_screen(
        &mut self,
        h: &impl DisplayHost,
        appointment: &str,
        id: &str,
        allow_sign: bool,
    ) -> Result<Selection> {
        self.validate(h)?;
        self.state.screen = None;
        valid(appointment)?;
        valid(id)?;
        let key = Arc::new(());
        self.state.screen = Some(Editor {
            key: key.clone(),
            appointment: appointment.into(),
            id: id.into(),
            allow_sign,
            ..Editor::default()
        });
        Ok(Selection(key))
    }
    fn selected(&mut self, h: &impl DisplayHost, key: &Selection) -> Result<&Editor> {
        self.validate(h)?;
        self.state
            .screen
            .as_ref()
            .filter(|e| Arc::ptr_eq(&e.key, &key.0))
            .ok_or("Selection expired")
    }
    /// Pass the pending read to fetch_appointment_forms. Repeated focus does not repeat it.
    pub fn focus_screen(
        &mut self,
        h: &impl DisplayHost,
        key: &Selection,
        focused: bool,
    ) -> Result<Option<Pending>> {
        let e = self.selected(h, key)?;
        let id = e.appointment.clone();
        let was = e.focused;
        let found = !self
            .state
            .screen
            .as_ref()
            .unwrap()
            .lookup(&self.state)
            .is_null();
        let details = h.details(&self.account, &id);
        self.validate(h)?;
        self.state.screen.as_mut().unwrap().focused = focused && details.is_some();
        if focused
            && !was
            && !found
            && let Some(d) = details
        {
            return self
                .begin(
                    h,
                    Query {
                        appointment_id: id,
                        service_id: d.service,
                        species: d.species,
                    },
                )
                .map(Some);
        }
        Ok(None)
    }
    /// Returns ordered controls. A back result closes the selection. Render after a refresh
    /// before dispatching actions for the new entry.
    pub fn screen(
        &mut self,
        h: &impl DisplayHost,
        key: &Selection,
        mut action: Action<'_>,
    ) -> Result<V> {
        if let Action::Submit(receiver) = &mut action {
            receiver.0 = None
        }
        self.selected(h, key)?;
        let mut e = self.state.screen.take().unwrap();
        let row = e.lookup(&self.state);
        let details = h.details(&self.account, &e.appointment);
        let changed = e.entry != row || e.details != details;
        if changed && !matches!(action, Action::Render) {
            self.state.screen = Some(e);
            self.validate(h)?;
            return Err("Refresh the form");
        }
        if changed {
            e.refresh(row, details, h)
        }
        if changed || !matches!(action, Action::Render) {
            e.revision = Arc::new(())
        }
        let result = e.act(h, &self.state, &self.account, action);
        self.validate(h)?;
        if !matches!(&result,Ok(v) if v["action"]=="back") {
            self.state.screen = Some(e)
        }
        result
    }
}
fn text(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')
}
fn clean(s: &str, word: &str) -> String {
    let mut out = String::new();
    let mut start = 0;
    for (i, _) in s.to_ascii_lowercase().match_indices("pet") {
        out.push_str(&s[start..i]);
        out.push_str(word);
        start = i + 3
    }
    out.push_str(&s[start..]);
    out
}
fn wrap(s: &str) -> String {
    if trim(s).is_empty() {
        return String::new();
    }
    s.split('\n')
        .map(|l| {
            format!(
                "<p>{}</p>",
                l.replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
            )
        })
        .collect()
}
// Each pass removes only innermost tags. Introduce block breaks before stripping.
fn tags(s: &str, breaks: bool) -> String {
    let mut out = String::new();
    let mut start = 0;
    let mut open = None;
    for (i, c) in s.char_indices() {
        if c == '<' {
            open = Some(i)
        }
        if c == '>'
            && let Some(j) = open.take()
        {
            let tag = s[j + 1..i].to_ascii_lowercase();
            if breaks
                && !(trim(tag.strip_suffix('/').unwrap_or(&tag)) == "br"
                    || tag
                        .strip_prefix('/')
                        .is_some_and(|x| matches!(trim(x), "p" | "div" | "li")))
            {
                continue;
            }
            out.push_str(&s[start..j]);
            if breaks {
                out.push('\n')
            }
            start = i + 1;
        }
    }
    out.push_str(&s[start..]);
    out
}
fn plain(s: &str) -> String {
    let mut x = tags(s, true);
    let units: Vec<_> = x.encode_utf16().take(20001).collect();
    if units.len() > 20000 {
        x = String::from_utf16_lossy(&units[..20000]).replace(['<', '>'], "")
    } else {
        for i in 1..=20 {
            let next = tags(&x, false);
            if next == x {
                break;
            }
            x = next;
            if i == 20 {
                x = x.replace(['<', '>'], "")
            }
        }
        for (a, b) in [
            ("&nbsp;", " "),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&#39;", "'"),
            ("&amp;", "&"),
        ] {
            x = x.replace(a, b)
        }
    }
    while x.contains("\n\n\n") {
        x = x.replace("\n\n\n", "\n\n")
    }
    trim(&x).into()
}
fn filled(field: &V, v: &V) -> bool {
    if field["type"] == "richtext" {
        return !plain(text(v)).is_empty();
    }
    match v {
        V::Null => false,
        V::Array(a) => !a.is_empty(),
        V::String(s) => !trim(s).is_empty(),
        _ => true,
    }
}
fn fields<'a>(schema: &'a V, depth: usize, out: &mut Vec<(usize, &'a V)>) {
    for f in list(schema) {
        out.push((depth, f));
        if f["type"] == "group" {
            fields(&f["fields"], depth + 1, out)
        }
    }
}
fn matches_name(f: &V, words: &[&str]) -> bool {
    ["id", "label"].iter().any(|k| {
        let s = text(&f[*k]).to_lowercase();
        words.iter().any(|w| s.contains(w))
    })
}
fn label(f: &V) -> String {
    clean(text(&f["label"]), "Companion")
}
fn placeholder(f: &V) -> String {
    clean(text(&f["placeholder"]), "companion")
}
fn display(h: &impl DisplayHost, f: &V, v: &V) -> String {
    let raw = |x: &V| {
        if let Some(n) = x.as_f64() {
            yc_shared::form_response::number(n)
        } else {
            x.as_str().map_or_else(|| x.to_string(), String::from)
        }
    };
    let s = match text(&f["type"]) {
        _ if v.is_null() => String::new(),
        "date" => h.display_date(text(v)),
        "boolean" => if truth(v) { "Yes" } else { "No" }.into(),
        "richtext" => plain(text(v)),
        _ if v.is_array() => list(v).iter().map(raw).collect::<Vec<_>>().join(", "),
        _ => raw(v),
    };
    if s == "—" || s.is_empty() && (v != "" || matches!(text(&f["type"]), "date" | "richtext")) {
        let p = placeholder(f);
        if p.is_empty() { "—".into() } else { p }
    } else {
        s
    }
}
fn truth(v: &V) -> bool {
    !v.is_null() && v != false && v != "" && v.as_f64() != Some(0.)
}
impl Editor {
    fn lookup(&self, state: &State) -> V {
        state
            .forms_for_appointment(&self.appointment)
            .iter()
            .find(|r| r["source"] == "appointment" && r["form"]["_id"] == self.id)
            .cloned()
            .unwrap_or_default()
    }
    fn locked(&self) -> bool {
        self.allow_sign
            && text(&self.entry["form"]["category"])
                .to_lowercase()
                .contains("consent")
    }
    fn readonly(&self) -> bool {
        !self.entry["submission"].is_null()
            || matches!(
                text(&self.entry["status"]),
                "submitted" | "signed" | "signing" | "completed"
            )
    }
    fn refresh(&mut self, row: V, details: Option<Details>, h: &impl DisplayHost) {
        if self.entry["submission"] != row["submission"]
            || self.entry["formVersion"] != row["formVersion"]
            || self.entry["form"]["schema"] != row["form"]["schema"]
            || self.entry["form"]["category"] != row["form"]["category"]
            || self.entry["form"]["orgId"] != row["form"]["orgId"]
            || self.readonly()
            || row["status"] != "not_started"
            || self.details.as_ref().and_then(|d| d.companion_id.as_ref())
                != details.as_ref().and_then(|d| d.companion_id.as_ref())
        {
            self.values = row["submission"]["answers"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            self.drafts.clear();
            self.dirty = false;
            self.confirm = false;
            self.error = None;
        }
        self.entry = row;
        self.details = details;
        let empty = Details::default();
        let d = self.details.as_ref().unwrap_or(&empty);
        let name = format!("{} {}", d.first, d.last);
        let owner = if trim(&name).is_empty() {
            &d.email
        } else {
            trim(&name)
        };
        let mut all = vec![];
        fields(&self.entry["form"]["schema"], 0, &mut all);
        let today = json!(h.now());
        for (_, f) in all {
            let id = text(&f["id"]);
            if matches!(text(&f["type"]), "checkbox" | "group")
                || filled(f, self.values.get(id).unwrap_or(&V::Null))
            {
                continue;
            }
            let default = text(&f["meta"]["defaultValue"]);
            let v = if f["type"] == "date" {
                today.clone()
            } else if !owner.is_empty()
                && matches_name(f, &["owner", "guardian", "client", "parent"])
            {
                json!(owner)
            } else if !d.companion.is_empty()
                && matches_name(f, &["companion", "patient", "pet", "animal"])
            {
                json!(d.companion)
            } else if !trim(default).is_empty() {
                json!(default)
            } else if self.locked() && !placeholder(f).is_empty() {
                json!(placeholder(f))
            } else {
                continue;
            };
            self.values.insert(id.into(), v);
        }
    }
    fn note(&self, h: &impl DisplayHost) -> String {
        let e = &self.entry;
        let date = text(&e["submission"]["submittedAt"]);
        if e["status"] == "signed" {
            return if date.is_empty() {
                String::new()
            } else {
                format!("Signed on {}", h.display_date(date))
            };
        }
        if !matches!(text(&e["status"]), "submitted" | "signing" | "completed") {
            return String::new();
        }
        let mut s = "Submitted".to_owned();
        if !date.is_empty() {
            s += &format!(" on {}", h.display_date(date))
        }
        if e["signingRequired"] == true {
            if e["canSign"] == true {
                s += ". Waiting for your signature."
            } else if e["signingRequested"] == true
                || matches!(text(&e["form"]["requiredSigner"]), "CLIENT" | "VET")
            {
                s += ". Waiting for a signature."
            }
        }
        s
    }
    fn act(
        &mut self,
        h: &impl DisplayHost,
        state: &State,
        account: &Account,
        a: Action<'_>,
    ) -> Result<V> {
        if self.confirm {
            match a {
                Action::Discard => return Ok(json!({"action":"back"})),
                Action::KeepEditing => self.confirm = false,
                Action::Render => {}
                _ => return Err("Confirm discard"),
            }
        } else if matches!(a, Action::Back) {
            if !self.dirty || self.readonly() {
                return Ok(json!({"action":"back"}));
            }
            self.confirm = true;
        } else if matches!(a, Action::Discard | Action::KeepEditing) {
            return Err("No pending action");
        }
        if self.entry.is_null() {
            if !matches!(a, Action::Render) {
                return Err("Missing form");
            }
            let loading = state.loading(&self.appointment);
            return Ok(
                json!({"title":"Form","back":true,"loading":loading,"message":if loading{""}else{"Form is not available right now."}}),
            );
        }
        let mut all = vec![];
        fields(&self.entry["form"]["schema"], 0, &mut all);
        let locked = self.locked();
        match a {
            Action::DismissKeyboard => return Ok(json!({"action":"dismissKeyboard"})),
            Action::Render | Action::KeepEditing | Action::Back => {}
            _ if self.readonly() => return Err("Read only"),
            Action::Submit(receiver) => {
                if state.form_submitting(&self.id) {
                    return Err("Busy");
                }
                self.error = all
                    .iter()
                    .map(|(_, f)| *f)
                    .find(|f| {
                        f["required"] == true
                            && !matches!(text(&f["type"]), "group" | "signature")
                            && (!locked || f["type"] == "checkbox")
                            && !filled(f, self.value(f))
                    })
                    .map(|f| text(&f["id"]).into());
                if self.error.is_none() {
                    check(h, account)?;
                    receiver.0 = Some((
                        self.revision.clone(),
                        Intent {
                            appointment: self.appointment.clone(),
                            companion: self.details.as_ref().and_then(|d| d.companion_id.clone()),
                            form: self.entry["form"].clone(),
                            version: self.entry["formVersion"].clone(),
                            answers: V::Object(self.values.clone()),
                            source: "appointment".into(),
                            epoch: account.epoch,
                        },
                    ));
                    return Ok(json!({"action":"preview"}));
                }
            }
            Action::Text(id, _) | Action::Check(id, _) | Action::Choose(id, _) => {
                let mut matching = all.iter().map(|(_, f)| *f).filter(|f| f["id"] == id);
                let f = matching.next().ok_or("Unknown field")?;
                if matching.next().is_some()
                    || locked && !matches!(text(&f["type"]), "checkbox" | "boolean")
                {
                    return Err("Locked field");
                }
                let v = match (text(&f["type"]), a) {
                    ("richtext", Action::Text(_, s)) => {
                        self.drafts.insert(id.into(), s.into());
                        json!(wrap(s))
                    }
                    ("input" | "textarea" | "number", Action::Text(_, s)) => json!(s),
                    ("boolean", Action::Check(_, b)) => json!(b),
                    ("radio" | "checkbox" | "dropdown", Action::Choose(_, i)) => {
                        let value = f["options"].get(i).ok_or("Unknown option")?["value"].clone();
                        if f["type"] == "checkbox" {
                            let mut next = list(self.value(f)).to_vec();
                            if let Some(i) = next.iter().position(|v| *v == value) {
                                next.remove(i);
                            } else {
                                next.push(value)
                            }
                            V::Array(next)
                        } else {
                            value
                        }
                    }
                    _ => return Err("Invalid edit"),
                };
                self.values.insert(id.into(), v);
                self.dirty = true;
                if self.error.as_deref() == Some(id) {
                    self.error = None
                }
            }
            _ => return Err("Invalid action"),
        }
        Ok(self.view(h, state, &all))
    }
    fn value(&self, f: &V) -> &V {
        self.values.get(text(&f["id"])).unwrap_or(&V::Null)
    }
    fn control(&self, h: &impl DisplayHost, f: &V, depth: usize) -> Option<V> {
        let id = text(&f["id"]);
        let kind = text(&f["type"]);
        let v = self.value(f);
        let signed = self.entry["status"] == "signed";
        let mut c = json!({
            "id":id, "depth":depth, "label":label(f), "role":"input",
            "disabled":true, "multiline":matches!(kind,"textarea"|"richtext")
        });
        if kind == "group" {
            c["role"] = json!("group");
            c["label"] = f["label"].clone()
        } else if signed && (kind == "signature" || matches_name(f, &["date"])) {
            return None;
        } else if self.readonly() {
            if kind == "checkbox" {
                c["role"] = json!("checkbox");
                if let Some(l) = f["options"][0].get("label") {
                    c["label"] = l.clone()
                }
                // Signed display fallback only. Never copy a check mark into answers.
                c["selected"] = json!(if v.is_null()
                    || v == ""
                    || v.as_array().is_some_and(Vec::is_empty)
                {
                    signed
                } else {
                    truth(v)
                });
            } else {
                c["value"] = json!(display(h, f, v))
            }
        } else {
            let locked = self.locked();
            c["disabled"] = json!(locked && !matches!(kind, "checkbox" | "boolean"));
            match kind {
                "input" | "number" | "textarea" | "richtext" => {
                    c["value"] = if kind == "richtext" {
                        json!(
                            self.drafts
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| plain(text(v)))
                        )
                    } else if v.is_null() {
                        json!("")
                    } else {
                        v.clone()
                    };
                    if !locked && !placeholder(f).is_empty() {
                        c["placeholder"] = json!(placeholder(f))
                    }
                    c["keyboard"] = json!(if kind == "number" {
                        "numeric"
                    } else {
                        "default"
                    });
                }
                "boolean" => {
                    c["role"] = json!("checkbox");
                    c["label"] = f["label"].clone();
                    c["selected"] = json!(truth(v))
                }
                "radio" | "dropdown" | "checkbox" => {
                    let multi = kind == "checkbox";
                    c["role"] = json!("group");
                    c["options"] = V::Array(list(&f["options"]).iter().map(|o| {
                        let selected = if multi {list(v).contains(&o["value"])} else {v == &o["value"]};
                        json!({
                            "label": o["label"], "role": if multi {"checkbox"} else {"radio"},
                            "disabled": locked && !multi, "selected": selected
                        })
                    }).collect())
                }
                "date" => {
                    c["disabled"] = json!(true);
                    c["placeholder"] = json!("Select date");
                    c["value"] = json!(h.display_date(text(v)))
                }
                "signature" => {
                    c["role"] = json!("text");
                    c["disabled"] = json!(true);
                    c["value"] = json!("Signature will be captured during the signing process")
                }
                _ => return None,
            }
            if self.error.as_deref() == Some(id) {
                c["error"] = json!("Required")
            }
        }
        Some(c)
    }
    fn view(&self, h: &impl DisplayHost, state: &State, fields: &[(usize, &V)]) -> V {
        let e = &self.entry;
        let ro = self.readonly();
        let mut subtitle = String::new();
        if let Some(d) = &self.details {
            subtitle = d.organisation.clone();
            let date = h.display_date(&d.date);
            let detail = [&date, &d.companion]
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            if !detail.is_empty() {
                if !subtitle.is_empty() {
                    subtitle += " · "
                }
                subtitle += &format!("for {detail}")
            }
        }
        let mut total = 0;
        let mut count = 0;
        let mut controls = vec![];
        for &(depth, f) in fields {
            if !matches!(text(&f["type"]), "signature" | "group") {
                total += 1;
                count += i32::from(filled(f, self.value(f)))
            }
            if let Some(c) = self.control(h, f, depth) {
                controls.push(c)
            }
        }
        let required = e["signingRequired"] == true;
        let sub = &e["submission"];
        let mut view = json!({
            "title": e["form"]["name"], "description": e["form"]["description"],
            "subtitle": subtitle, "readOnly": ro, "dirty": self.dirty,
            "controls": controls, "note": self.note(h),
            "back": [{"label":"Go back","role":"button"},{"label":"Back","role":"button"}],
            "dismiss": {"accessible":false}
        });
        let primary = if !ro {
            view["progress"] = json!((count as f64 / total.max(1) as f64 * 100.).round() as u32);
            view["helper"] = json!(
                "Answers are only saved when you submit. Leaving before then will discard your progress."
            );
            Some((
                if required {
                    "Submit & Continue"
                } else {
                    "Submit"
                },
                state.form_submitting(&self.id),
            ))
        } else if e["status"] == "signed" && truth(&sub["signing"]["pdf"]["url"]) {
            Some(("View & Download", false))
        } else if e["status"] != "signed" && self.allow_sign && required && !sub.is_null() {
            Some(("View & Sign", state.signing_status(text(&sub["_id"]))))
        } else {
            None
        };
        if let Some((title, busy)) = primary {
            view["primary"] = json!({"role":"button","label":title,"disabled":busy,"loading":busy,"displayOnly":ro})
        }
        if self.confirm {
            view["alert"] = json!([
                h.message("alerts.forms.discardChanges"),
                h.message("alerts.forms.discardChangesBody"),
                "Keep Editing",
                "Discard"
            ])
        }
        view
    }
}
