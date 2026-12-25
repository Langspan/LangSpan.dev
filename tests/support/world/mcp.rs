use std::{path::Path, time::Duration};

use rmcp::{
    RoleClient, ServiceExt,
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
    transport::TokioChildProcess,
};
use serde_json::Value;

/// `langspan mcp` run and asked as a host does it.
pub struct Mcp {
    runtime: tokio::runtime::Runtime,
    client: Option<RunningService<RoleClient, ()>>,
}

impl Mcp {
    pub fn of(state_dir: &Path) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut command = tokio::process::Command::new(crate::support::langspan_executable());
        command
            .env("LANGSPAN_AUTOSTART", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS)
            .arg("mcp")
            .arg("--state-dir")
            .arg(state_dir);
        let client = runtime.block_on(async {
            let server = TokioChildProcess::new(command).unwrap();
            ().serve(server).await.unwrap()
        });
        let client = Some(client);
        Self { runtime, client }
    }

    pub fn call(&self, tool: &str, arguments: Value) -> CallToolResult {
        let Value::Object(arguments) = arguments else {
            panic!("{tool}: {arguments}")
        };
        let request = CallToolRequestParams::new(tool.to_owned()).with_arguments(arguments);
        let client = self.client.as_ref().unwrap();
        let reply = self.runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(60), client.call_tool(request)).await
        });
        reply.expect(tool).unwrap()
    }

    /// What a call that must succeed answers.
    pub fn answer(&self, tool: &str, arguments: Value) -> Value {
        let result = self.call(tool, arguments);
        assert_eq!(result.is_error, Some(false), "{result:?}");
        result.structured_content.unwrap()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let client = self.client.take().unwrap();
        let _ = self.runtime.block_on(client.cancel());
    }
}
