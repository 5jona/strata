//! `strata tools` subcommand dispatcher.

use strata_protocol::rpc::{ToolsStatusParams, methods};

use crate::client::StrataClient;
use crate::commands::tools_args::{parse_list_args, parse_uninstall_args, parse_upgrade_args};
use crate::commands::{emit_typed, rpc_or_err};
use crate::format;

pub(crate) fn handle_tools(
    client: &mut StrataClient,
    container: Option<String>,
    rest: &[String],
    json_mode: bool,
) -> Result<i32, String> {
    let sub = rest.first().map_or("status", String::as_str);
    let args = rest.get(1..).unwrap_or(&[]);

    match sub {
        "status" => {
            let params = serde_json::to_value(ToolsStatusParams { container }).ok();
            let val = rpc_or_err(client.call(methods::TOOLS_STATUS, params))?;
            emit_typed(&val, json_mode, format::print_tools_status)?;
            Ok(0)
        }
        "list" => {
            let p = parse_list_args(container, args)?;
            let params = serde_json::to_value(p).ok();
            let val = rpc_or_err(client.call(methods::TOOLS_LIST, params))?;
            emit_typed(&val, json_mode, format::print_tools_list)?;
            Ok(0)
        }
        "uninstall" | "rm" => {
            let p = parse_uninstall_args(container, args)?;
            let val = serde_json::to_value(p).map_err(|e| e.to_string())?;
            client.run_streaming_rpc_task(methods::TOOLS_UNINSTALL, Some(val), json_mode)
        }
        "upgrade" => {
            let p = parse_upgrade_args(container, args)?;
            let val = serde_json::to_value(p).map_err(|e| e.to_string())?;
            client.run_streaming_rpc_task(methods::TOOLS_UPGRADE, Some(val), json_mode)
        }
        other => Err(format!(
            "unknown tools action '{other}' (expected status|list|uninstall|upgrade)"
        )),
    }
}
