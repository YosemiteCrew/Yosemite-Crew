use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        ClientNotification, ClientRequest, CustomResult, ProtocolVersion, ServerConfig,
        ServerResult,
    },
    service::{NotificationContext, RequestContext, Service},
};
use serde_json::json;
use std::borrow::Cow;

/// Preserve the published tool descriptors for clients using the initialization handshake.
pub struct Published<H>(pub H);

impl<H: ServerHandler> Service<RoleServer> for Published<H> {
    async fn handle_request(
        &self,
        request: ClientRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<ServerResult, ErrorData> {
        let response = self.0.handle_request(request, context).await?;
        let ServerResult::ListToolsResult(list) = response else {
            return Ok(response);
        };
        // This revision of the SDK no longer represents execution.taskSupport on Tool.
        let mut wire = json!(list);
        if let Some(tools) = wire["tools"].as_array_mut() {
            for tool in tools {
                tool["execution"] = json!({"taskSupport":"forbidden"});
            }
        }
        Ok(ServerResult::CustomResult(CustomResult::new(wire)))
    }

    async fn handle_notification(
        &self,
        notification: ClientNotification,
        context: NotificationContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        self.0.handle_notification(notification, context).await
    }

    fn get_info(&self) -> ServerConfig {
        ServerHandler::get_info(&self.0)
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        ServerHandler::supported_protocol_versions(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::ServerCapabilities;

    struct Fixture;

    impl ServerHandler for Fixture {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
                .with_instructions("Practice appointments")
        }

        fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
            Cow::Borrowed(ProtocolVersion::known_up_to(&ProtocolVersion::V_2025_03_26))
        }
    }

    #[test]
    fn service_discovery_keeps_the_handler_capabilities_and_supported_versions() {
        let service = Published(Fixture);
        let info = service.get_info();
        assert_eq!(info.instructions.as_deref(), Some("Practice appointments"));
        assert!(info.capabilities.tools.is_some());
        assert_eq!(
            service.supported_protocol_versions().as_ref(),
            [ProtocolVersion::V_2024_11_05, ProtocolVersion::V_2025_03_26]
        );
    }
}
