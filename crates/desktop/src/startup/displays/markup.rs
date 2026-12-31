//! Inert static markup only. The caller supplies the localized date.
const HEAD: &str = r##"<!DOCTYPE html><html><head>
<style>
  body {
    margin: 0; padding: 20px;
    font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;
    background: #0f172a; color: #e2e8f0;
    display: flex; flex-direction: column; height: 100vh;
  }
  .header { border-bottom: 1px solid #334155; padding-bottom: 12px; margin-bottom: 20px; }
  .header h1 { font-size: 24px; margin: 0; color: #f8fafc; }
  .header .date { color: #94a3b8; font-size: 14px; }
  .patient-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(280px, 1fr)); gap: 16px; flex: 1; overflow-y: auto; }
  .patient-card { background: #1e293b; border-radius: 8px; padding: 16px; border-left: 4px solid #3b82f6; }
  .patient-card.checked-in { border-left-color: #22c55e; }
  .patient-card.in-treatment { border-left-color: #eab308; }
  .patient-card.waiting { border-left-color: #3b82f6; }
  .patient-name { font-size: 18px; font-weight: 600; margin: 0 0 4px; }
  .patient-info { font-size: 13px; color: #94a3b8; }
  .patient-status { font-size: 12px; margin-top: 8px; padding: 2px 8px; border-radius: 4px; display: inline-block; }
  .status-waiting { background: #1e3a5f; color: #60a5fa; }
  .status-checked-in { background: #14532d; color: #4ade80; }
  .status-treatment { background: #713f12; color: #facc15; }
  .footer { border-top: 1px solid #334155; padding-top: 12px; font-size: 12px; color: #64748b; text-align: center; }
</style>
<meta charset="utf-8"><title>Exam Room Whiteboard</title></head><body>
    <div class="header">
      <h1>Exam Room Whiteboard</h1>
      <div class="date">"##;
const GRID: &str = r##"</div>
    </div>
    <div class="patient-grid">"##;
const FOOT: &str = r##"</div>
    <div class="footer">Yosemite Crew PIMS &mdash; Auto-refreshes every 30 seconds</div>
  </body></html>"##;
pub struct Label<'a> {
    pub name: &'a str,
    pub owner: &'a str,
    pub status: &'a str,
    pub reason: &'a str,
    pub wait: u32,
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
pub fn html(date: &str, items: &[Label<'_>]) -> String {
    let mut out = format!("{HEAD}{}{GRID}", escape(date));
    if items.is_empty() {
        out.push_str(r#"<p style="color: #64748b;">No patients currently in the clinic.</p>"#)
    }
    for (i, p) in items.iter().enumerate() {
        if i > 0 {
            out.push('\n')
        }
        let class = match p.status {
            "checked-in" | "in-treatment" => p.status,
            _ => "waiting",
        };
        let name = escape(p.name);
        let owner = if p.owner.is_empty() {
            String::new()
        } else {
            format!(r#"<p class="patient-info">Owner: {}</p>"#, escape(p.owner))
        };
        let reason = if p.reason.is_empty() {
            String::new()
        } else {
            format!(
                r#"<p class="patient-info" style="margin-top: 4px;">{}</p>"#,
                escape(p.reason)
            )
        };
        let wait = if p.wait == 0 {
            String::new()
        } else {
            format!(
                r#"<span class="patient-info" style="margin-left: 8px;">Wait: {}m</span>"#,
                p.wait
            )
        };
        let status = escape(&p.status.replacen('-', " ", 1));
        out.push_str(&format!(
            r#"<div class="patient-card {class}">
      <p class="patient-name">{name}</p>
      {owner}
      <span class="patient-status status-{class}">{status}</span>
      {wait}
      {reason}
    </div>"#
        ));
    }
    out.push_str(FOOT);
    out
}
