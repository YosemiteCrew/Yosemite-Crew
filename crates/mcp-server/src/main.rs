mod api;
mod params;
mod published;
mod result;

use api::Api;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, Implementation, ListToolsResult,
        PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
    transport::stdio,
};
use std::{borrow::Cow, process::ExitCode, sync::LazyLock};

// Keep the handshake versions accepted by the published client, including its earliest revision.
static VERSIONS: LazyLock<Vec<ProtocolVersion>> = LazyLock::new(|| {
    let mut versions = vec![serde_json::from_value("2024-10-07".into()).expect("protocol date")];
    versions.extend_from_slice(ProtocolVersion::known_up_to(&ProtocolVersion::V_2025_11_25));
    versions
});

struct Server {
    api: Api,
    tools: Vec<Tool>,
}

impl ServerHandler for Server {
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(&VERSIONS)
    }

    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .build();
        ServerConfig::new(capabilities).with_server_info(Implementation::new(
            "yosemite-crew",
            env!("CARGO_PKG_VERSION"),
        ))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools.clone()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.iter().find(|t| t.name == name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(tool) = self.get_tool(&request.name) else {
            return Ok(result::error(format!(
                "MCP error -32602: Tool {} not found",
                request.name
            )));
        };
        let args = request.arguments.unwrap_or_default();
        if let Err(message) = params::validate(&tool, &args) {
            return Ok(result::error(message));
        }
        Ok(match self.api.read(&tool.name, &args).await {
            Ok(text) => result::success(text),
            Err(message) => result::error(message),
        })
    }
}

async fn run() -> Result<(), &'static str> {
    let server = published::Published(Server {
        api: Api::new()?,
        tools: serde_json::from_str(include_str!("../tools.json"))
            .map_err(|_| "Invalid tool list.")?,
    });
    let service = server
        .serve(stdio())
        .await
        .map_err(|_| "Unable to initialize the MCP connection.")?;
    service
        .waiting()
        .await
        .map_err(|_| "MCP connection interrupted.")?;
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if let Err(message) = run().await {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
