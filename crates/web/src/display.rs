use super::*;
pub(super) fn failure(status: u16, message: Option<String>) -> Option<String> {
    let detail = message
        .filter(|s| !s.is_empty())
        .map(|s| format!(" The API said: \"{s}\"."))
        .unwrap_or_default();
    Some(match status {
        200..=299 => return None,
        0 => "The request did not reach the API. Check your connection and try again.".into(),
        400 => {
            format!("The API rejected the inputs.{detail} Fix the highlighted value and run again.")
        }
        401 => format!(
            "The key was missing, invalid, revoked or expired.{detail} Create a new key on the API keys page and paste it here."
        ),
        403 => format!(
            "The key or your practice membership does not grant this operation.{detail} Check the key's scopes and that you are an active member of the practice."
        ),
        404 => format!("Nothing with that id exists in a practice this key can read.{detail}"),
        429 => format!(
            "This key has used its quota for the current period.{detail} Read usage and quota shows the limit."
        ),
        500.. => {
            format!("The API failed to handle the request ({status}).{detail} Try again shortly.")
        }
        _ => format!("The API answered {status}.{detail}"),
    })
}
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
impl Playground {
    pub(super) fn reset_copy(&mut self) {
        self.copy_id += 1;
        self.copied_until = 0.
    }
    pub fn tab(&mut self, name: &str) {
        if let Some(i) = TABS.iter().position(|(k, _)| *k == name) {
            self.tab = i;
            self.reset_copy()
        }
    }
    pub fn copy(&mut self) -> Option<(u64, String)> {
        self.reset_copy();
        Some((self.copy_id, self.example()?))
    }
    pub fn copied(&mut self, id: u64, ok: bool, now: f64) {
        if id == self.copy_id && ok {
            self.copied_until = now + 1500.
        }
    }
    pub fn example(&self) -> Option<String> {
        let b = self.build()?;
        let o = &OPS[self.op];
        let url = json!(b.url);
        let org = b.headers["x-org-id"].as_str();
        let header = org
            .map(|s| format!("    \"x-org-id\": {},\n", json!(s)))
            .unwrap_or_default();
        let text=match self.tab{
 0=>{let mut lines=vec!["curl --fail-with-body -sS -X GET".into(),"  -H \"Authorization: Bearer $YC_API_KEY\"".into()];
 if let Some(s)=org{lines.push(format!("  -H {}",quote(&format!("x-org-id: {s}"))))}
 lines.push(format!("  {}",quote(&b.url)));lines.join(" \\\n")},
 1=>format!(r#"const response = await fetch({url}, {{
  method: "GET",
  headers: {{
    Authorization: `Bearer ${{process.env.YC_API_KEY}}`,
{header}  }},
}});
const body = await response.json();
if (!response.ok) {{
  throw new Error(`${{response.status}}: ${{body.message ?? "request failed"}}`);
}}
console.log(body);"#),
 2=>format!(r#"import os
import requests

url = {url}
headers = {{
    "Authorization": f"Bearer {{os.environ.get('YC_API_KEY')}}",
{header}}}

response = requests.request("GET", url, headers=headers)
response.raise_for_status()
print(response.json())"#),
 3=>{let mut h=json!({"Authorization":"Bearer <YC_API_KEY>"});if let Some(v)=org{h["x-org-id"]=json!(v)}
 serde_json::to_string_pretty(&json!({"operation":o.id,"method":"GET","url":url,"headers":h})).unwrap()},
 _=>serde_json::to_string_pretty(&json!({"mcpServers":{"yosemite-crew":{"command":"npx","args":["-y","@yosemitecrew/mcp-server"],"env":{"YC_API_KEY":"<YC_API_KEY>","YC_API_BASE_URL":self.base}}},"toolCall":{"name":o.tool,"arguments":b.args}})).unwrap()
 };
        Some(self.scrub(&text))
    }
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
const BACK_ICON: &str = r##"<svg stroke="currentColor" fill="currentColor" stroke-width="0" viewBox="0 0 512 512" height="18" width="18" xmlns="http://www.w3.org/2000/svg"><path fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="48" d="M244 400 100 256l144-144M120 256h292"></path></svg>"##;
const COPY_ICON: &str = r##"<svg stroke="currentColor" fill="currentColor" stroke-width="0" viewBox="0 0 512 512" aria-hidden="true" height="12" width="12" xmlns="http://www.w3.org/2000/svg"><rect width="336" height="336" x="128" y="128" fill="none" stroke-linejoin="round" stroke-width="32" rx="57" ry="57"></rect><path fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="32" d="m383.5 128 .5-24a56.16 56.16 0 0 0-56-56H112a64.19 64.19 0 0 0-64 64v216a56.16 56.16 0 0 0 56 56h24"></path></svg>"##;

fn button(action: Option<&'static str>, label: &'static str, inactive: bool) -> String {
    let (purpose, class, style) = match action {
        Some(name) => (
            format!(r#"type="button" data-action="{name}""#),
            "min-h-10 px-[18px] text-[13.5px] gap-[7px] flex items-center justify-center rounded-full! transition-all duration-200 ease-out font-semibold text-center font-satoshi border border-[var(--divider)]! text-[var(--ink-body)]! hover:text-[var(--blue-text)]! hover:border-[var(--blue)]!",
            "",
        ),
        None => (
            r#"type="submit""#.to_owned(),
            "min-h-10 px-[18px] yc-primary-button gap-[7px] flex items-center justify-center rounded-full! transition-[background-color] duration-200 ease-out text-center",
            r#" style="background-color:var(--cta)""#,
        ),
    };
    let muted = if inactive {
        " pointer-events-none opacity-60"
    } else {
        ""
    };
    format!(
        r#"<button {purpose} aria-disabled="{inactive}" class="{class}{muted}"{style}{}><span>{label}</span></button>"#,
        disabled(inactive)
    )
}

fn disabled(b: bool) -> &'static str {
    if b { " disabled" } else { "" }
}
fn selected(b: bool) -> &'static str {
    if b { " selected" } else { "" }
}
fn count(n: usize) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{},{:03}", count(n / 1000), n % 1000)
    }
}
impl Playground {
    fn field(&self, f: &Field) -> String {
        let name = f.name;
        let value = self.value(name);
        let error = if name == "key" {
            self.key_error
                .then_some("Paste an API key from the API keys page.")
        } else {
            self.errors.get(name).map(String::as_str)
        };
        let required = if f.required {
            r#"<span class="PlaygroundRequired"> (required)</span>"#
        } else {
            ""
        };
        let attrs = if error.is_some() {
            format!(
                r#"class="PlaygroundInput has-error" aria-invalid="true" aria-describedby="pg-{name}-hint pg-{name}-error""#
            )
        } else {
            format!(r#"class="PlaygroundInput" aria-describedby="pg-{name}-hint""#)
        };
        let mut html = format!(
            r#"<div class="PlaygroundField"><label class="PlaygroundLabel" for="pg-{name}">{}{required}</label>"#,
            f.label
        );
        let common = format!(r#"id="pg-{name}" data-field="{name}" {attrs}"#);
        if name == "status" {
            html += &format!(r#"<select {common}><option value="">Any</option>"#);
            for status in STATUS {
                html += &format!(r#"<option{}>{status}</option>"#, selected(*status == value))
            }
            html += "</select>"
        } else {
            let settings = match name {
                "key" => r#"type="password" placeholder="yc_live_…""#.to_owned(),
                _ => {
                    let extra = match name {
                        "limit" => r#" inputmode="numeric""#,
                        "x-org-id" if !self.practices.is_empty() => r#" list="pg-practices""#,
                        _ => "",
                    };
                    format!(r#"type="text" value="{}"{extra}"#, esc(&self.scrub(value)))
                }
            };
            html +=
                &format!(r#"<input {common} {settings} autocomplete="off" spellcheck="false">"#);
        }
        html += &format!(
            r#"<span class="PlaygroundHint" id="pg-{name}-hint">{}</span>"#,
            f.hint
        );
        if let Some(e) = error {
            html += &format!(
                r#"<span class="PlaygroundError" role="alert" id="pg-{name}-error">{}</span>"#,
                esc(e)
            )
        }
        html + "</div>"
    }
    fn panel(&self) -> String {
        if self.pending.is_some() {
            return r#"<p class="PlaygroundHint">Waiting for the API...</p>"#.into();
        }
        match &self.result {
            None => r#"<p class="PlaygroundHint">Run an operation to see its response here.</p>"#.into(),
            Some(Outcome::Missing) => {r#"<p class="PlaygroundError">This portal has no API address configured, so nothing can be sent.</p>"#.into()},
            Some(Outcome::Cancelled) => {r#"<p class="PlaygroundText">Request cancelled. Your inputs are unchanged.</p>"#.into()},
            Some(Outcome::Done { status, elapsed, body, total, failure, correlation, .. }) => {
                let status = if *status == 0 { "No response".into() } else { status.to_string() };
                let mut s = format!(r#"<dl class="PlaygroundFacts"><div><dt>Status</dt><dd data-testid="playground-status">{status}</dd></div><div><dt>Elapsed</dt><dd>{elapsed} ms</dd></div><div><dt>Request id</dt><dd>{}</dd></div></dl>"#, esc(&self.scrub(correlation)));
                if let Some(f) = failure { s += &format!(r#"<p class="PlaygroundError" role="alert">{}</p>"#, esc(&self.scrub(f)))}
                if self.cursor().is_some() { s += &button(Some("next"), "Load next page", false); }
                if *total > 100_000 { s += &format!(r#"<p class="PlaygroundHint">Showing the first 100,000 of {} characters.</p>"#, count(*total))}
                if !body.is_empty() { s += &format!(r#"<pre class="PlaygroundPre" aria-label="Response body">{}</pre>"#, esc(&self.scrub(body)))}
                s
            }
        }
    }
    /// Bind data-field to edits, data-tab to tab, submit to run and data-action
    /// to the matching action. Re-render at the copy deadline using the same clock.
    pub fn render(&self, now: f64) -> String {
        let o = &OPS[self.op];
        let host = self
            .base
            .as_ref()
            .map(|s| s.split('/').nth(2).unwrap())
            .unwrap_or("the API");
        let mut html = format!(
            r#"<section class="PlaygroundWrapper"><div class="PlaygroundHeader"><a href="/developers/documentation" class="PlaygroundBackLink text-body-4-emphasis">{BACK_ICON}<span>Back to documentation</span></a></div>
<div class="PlaygroundShell"><div class="PlaygroundIntro"><h1 class="PlaygroundTitle">API playground</h1><p class="PlaygroundText">Run a read operation of the developer API with one of your keys and see the real response. Calls are made from this browser straight to <strong>{}</strong> and count toward the key&#39;s quota. They read live data from the practices your account belongs to; nothing is written.</p></div><form class="PlaygroundForm" novalidate>"#,
            esc(&self.scrub(host))
        );
        html+=&self.field(&Field{name:"key",label:"API key",required:false,hint:r#"Held in this page only. It is not saved, not put in the address bar and not included in anything you copy; exports read <code>YC_API_KEY</code> instead. <a href="/developers/api-keys">Manage keys</a>"#});
        html += r#"<div class="PlaygroundField"><label class="PlaygroundLabel" for="pg-operation">Operation</label><select id="pg-operation" data-field="operation" class="PlaygroundInput">"#;
        for (i, op) in OPS.iter().enumerate() {
            html += &format!(
                r#"<option value="{}"{}>{} - GET {}</option>"#,
                op.id,
                selected(i == self.op),
                op.summary,
                op.path
            )
        }
        html += &format!(
            r#"</select></div><dl class="PlaygroundFacts"><div><dt>Request</dt><dd><code>GET {}</code></dd></div><div><dt>Key scope</dt><dd>{}</dd></div><div><dt>Practice permission</dt><dd>{}</dd></div></dl>"#,
            o.path, o.scope, o.permission
        );
        for f in o.fields {
            html += &self.field(f)
        }
        if !self.practices.is_empty() {
            html += r#"<datalist id="pg-practices">"#;
            for (id, name) in &self.practices {
                html += &format!(
                    r#"<option value="{}">{}</option>"#,
                    esc(&self.scrub(id)),
                    esc(&self.scrub(name))
                )
            }
            html += "</datalist>"
        }
        html += r#"<div class="PlaygroundActions">"#;
        if self.pending.is_some() {
            html += &button(None, "Running...", true);
            html += &button(Some("cancel"), "Cancel", false);
        } else {
            html += &button(None, "Run", false);
            html += &button(Some("clear"), "Clear result", self.result.is_none());
        }
        html += &format!(
            r#"</div></form><section class="PlaygroundResult" aria-label="Result" aria-live="polite">{}</section>
<section class="PlaygroundExport" aria-label="Use this request in your project"><div class="PlaygroundTabs" role="tablist" aria-label="Export format">"#,
            self.panel()
        );
        for (i, (id, label)) in TABS.iter().enumerate() {
            let active = i == self.tab;
            html += &format!(
                r#"<button type="button" role="tab" data-tab="{id}" id="pg-tab-{id}" aria-controls="pg-panel" aria-selected="{active}" class="PlaygroundTab{}">{label}</button>"#,
                if active { " is-active" } else { "" }
            )
        }
        let text = self.example();
        let copy = if now < self.copied_until {
            "Copied"
        } else {
            "Copy"
        };
        let hint = if self.tab == 4 {
            "Add the server to your MCP client config and put your key in its <code>YC_API_KEY</code> entry, then ask the agent to call the tool shown."
        } else {
            "Set <code>YC_API_KEY</code> in your environment before running it."
        };
        html + &format!(
            r#"<button type="button" class="PlaygroundCopy" data-action="copy"{}>{COPY_ICON}{copy}</button></div><pre class="PlaygroundPre" role="tabpanel" id="pg-panel" aria-labelledby="pg-tab-{}" tabindex="0">{}</pre><p class="PlaygroundHint">{hint} The example is generated from your inputs, not from the response above.</p></section></div></section>"#,
            disabled(text.is_none()),
            TABS[self.tab].0,
            esc(text
                .as_deref()
                .unwrap_or("No API address is configured for this portal."))
        )
    }
}
