//! Client setup for the developer portal.
use serde::Serialize;

#[cfg(target_arch = "wasm32")]
mod browser;

const LABELS: [&str; 5] = [
    "Claude Desktop config (~/Library/Application Support/Claude/claude_desktop_config.json on macOS)",
    "VS Code settings (settings.json)",
    "Cursor settings (settings.json)",
    "Docker-based config (for isolated environments)",
    "Direct npx command (for testing)",
];
const PROMPT: &str = "YOUR_API_KEY";
const PACKAGE: &str = "@yosemitecrew/mcp-server";
const IMAGE: &str = "ghcr.io/yosemitecrew/mcp-server:latest";

/// Render only after the portal has granted access. The numeric suffix
/// distinguishes labelled controls when more than one view is mounted.
pub fn page(instance: u32) -> String {
    include_str!("mcp/page.html").replace("{{field}}", &format!("mcp-{instance}-key"))
}

#[derive(Serialize)]
struct Environment<'a> {
    #[serde(rename = "YC_API_KEY")]
    key: &'static str,
    #[serde(rename = "YC_API_BASE_URL", skip_serializing_if = "Option::is_none")]
    base: Option<&'a str>,
}

#[derive(Serialize)]
struct Server<'a> {
    command: &'static str,
    args: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    env: Option<Environment<'a>>,
}

#[derive(Serialize)]
struct Servers<'a> {
    #[serde(rename = "yosemite-crew")]
    server: Server<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Config<'a> {
    Desktop {
        #[serde(rename = "mcpServers")]
        servers: Servers<'a>,
    },
    Editor {
        mcp: Editor<'a>,
    },
}

#[derive(Serialize)]
struct Editor<'a> {
    servers: Servers<'a>,
}

pub struct Export {
    pub label: &'static str,
    pub text: String,
}

impl Export {
    pub fn needs_key(&self) -> bool {
        self.text.contains(PROMPT)
    }
}

/// Compare the mount request with the address supplied by the portal build.
/// Only an address that can be used as one literal argument may be displayed.
pub fn portal_address<'a>(configured: &'a str, requested: &str) -> Option<&'a str> {
    let base = configured.trim_end_matches('/');
    if requested.trim_end_matches('/') != base {
        return None;
    }
    if base.is_empty() {
        return Some(base);
    }
    let (_, authority) = base.split_once("://")?;
    if authority.starts_with('/')
        || base.split('/').any(|part| matches!(part, "." | ".."))
        || !base
            .chars()
            .all(|c| c.is_alphanumeric() || "-._~:/".contains(c))
    {
        return None;
    }
    let url = url::Url::parse(base).ok()?;
    match url.scheme() {
        "https" => Some(base),
        "http" if matches!(url.host_str(), Some("localhost" | "127.0.0.1")) => Some(base),
        _ => None,
    }
}

/// The only variable in the export is the portal's configured API address.
pub fn configuration(index: usize, address: &str) -> Option<Export> {
    let label = *LABELS.get(index)?;
    let address = address.trim_end_matches('/');
    let base = (!address.is_empty()).then_some(address);
    let text = if index == 4 {
        let address = base.map_or_else(String::new, |url| format!(" YC_API_BASE_URL={url}"));
        format!("YC_API_KEY={PROMPT}{address} npx -y {PACKAGE}")
    } else {
        let server = if index == 3 {
            let mut args = vec!["run", "-i", "--rm", "-e", "YC_API_KEY"];
            if base.is_some() {
                args.extend(["-e", "YC_API_BASE_URL"]);
            }
            args.push(IMAGE);
            Server {
                command: "docker",
                args,
                env: None,
            }
        } else {
            Server {
                command: "npx",
                args: vec!["-y", PACKAGE],
                env: Some(Environment { key: PROMPT, base }),
            }
        };
        let servers = Servers { server };
        let config = if index == 1 {
            Config::Editor {
                mcp: Editor { servers },
            }
        } else {
            Config::Desktop { servers }
        };
        serde_json::to_string_pretty(&config).ok()?
    };
    Some(Export { label, text })
}
