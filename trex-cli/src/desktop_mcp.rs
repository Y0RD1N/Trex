//! Desktop control as an MCP server (`trex-agent desktop-mcp`), one process per session.
use crate::{
    desktop::{DesktopProvider, DesktopUncertain},
    mcp_server::{self, Spec},
    tools::ToolProvider,
};
use anyhow::{ensure, Result};
use std::{path::PathBuf, sync::Arc};

pub async fn serve(mode: &str, fast: bool, assist: bool, live: bool) -> Result<()> {
    ensure!(
        matches!(mode, "plan" | "full"),
        "desktop MCP mode must be plan or full"
    );
    ensure!(!fast || cfg!(windows), "fast desktop requires Windows");
    ensure!(!assist || fast, "assist requires fast desktop");
    ensure!(!live || (assist && mode == "full"), "live requires full assisted desktop");
    let provider = Arc::new(DesktopProvider::new(fast).with_assist(assist).with_live(live));
    let spec = Spec {
        server_name: "trex-desktop",
        label: "Desktop",
        instructions: provider.guidance(mode).unwrap_or_default(),
        read_only: crate::desktop::read_only,
        is_uncertain: |error| error.downcast_ref::<DesktopUncertain>().is_some(),
        uncertain_error: || DesktopUncertain.into(),
        cwd: PathBuf::from("."),
        no_replay: &["desktop_screenshot"],
        rotate_replies: true,
        queue: false,
    };
    let shared: Arc<dyn ToolProvider> = provider.clone();
    let outcome = mcp_server::serve(shared, spec, mode).await;
    provider.invalidate_observation();
    outcome
}
