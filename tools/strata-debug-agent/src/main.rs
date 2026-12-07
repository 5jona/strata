//! Entry point for `strata-debug` static Linux/Android binary.

mod app;
mod cdp;
mod cli;
mod dispatch;
mod env_probe;
mod gesture;
mod health;
mod host;
mod host_exec;
mod logcat;
mod observe;
mod perfetto;
mod rpc_loop;
mod system;
mod ui;
mod visual;

use clap::Parser;
use serde_json::{Value, json};

use cli::{CdpCmd, Cli, Command};

fn main() {
    let parsed = Cli::parse();
    if let Command::HostExec { socket, cmd } = parsed.cmd {
        std::process::exit(host_exec::run(&socket, &cmd));
    }

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("strata-debug: failed to initialize async runtime: {err}");
            std::process::exit(1);
        }
    };
    rt.block_on(async_main(parsed));
}

async fn async_main(parsed: Cli) {
    if matches!(parsed.cmd, Command::ServeRpc) {
        std::process::exit(Box::pin(rpc_loop::run_serve_rpc()).await);
    }
    if let Command::Cdp {
        sub: CdpCmd::Forward { port, target, pid },
    } = parsed.cmd
    {
        let Some(sock) = cdp::match_socket(target.as_deref(), pid) else {
            println!(
                "{}",
                json!({"ok": false, "error": "no devtools socket found"})
            );
            std::process::exit(1);
        };
        if let Err(err) = cdp::forward::serve_cdp_proxy(port, sock.socket).await {
            println!("{}", json!({"ok": false, "error": err}));
            std::process::exit(1);
        }
        return;
    }

    let payload = Box::pin(dispatch::dispatch(parsed.cmd)).await;
    println!("{payload}");
    if payload.get("ok").and_then(Value::as_bool) == Some(false) {
        std::process::exit(1);
    }
}
