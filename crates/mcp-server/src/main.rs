mod api;
mod params;
mod result;

use api::Api;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResult, Implementation, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerInfo, Tool,
    },
    service::RequestContext,
    transport::stdio,
};
use std::process::ExitCode;

struct Server {
    api: Api,
    tools: Vec<Tool>,
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerInfo {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .build();
        ServerInfo::new(capabilities).with_server_info(Implementation::new(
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
    ) -> Result<CallToolResult, ErrorData> {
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
    let server = Server {
        api: Api::new()?,
        tools: serde_json::from_str(include_str!("../tools.json"))
            .map_err(|_| "Invalid tool list.")?,
    };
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
