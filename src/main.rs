//! sightline-mcp: an MCP server on stdio that drives a running Sightline over
//! its live control channel (research §28). stdout carries only MCP
//! messages; anything else goes to stderr, and the token never does.
//!
//! `sightline-mcp setup …` instead puts it into the assistants' settings
//! ([`setup`]).

mod link;
mod params;
mod setup;
mod text;
mod tools;

use rmcp::{ServiceExt, transport::stdio};

/// rmcp's request futures are large; Windows gives the main thread 1 MiB,
/// which an unoptimised build overflows. The server runs on its own thread.
const STACK: usize = 8 * 1024 * 1024;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match args.split_first() {
        None => {}
        Some((first, rest)) if first == "setup" => return setup::main(rest),
        Some(_) => {
            eprintln!("sightline-mcp: an assistant starts it without arguments");
            return std::process::ExitCode::from(2);
        }
    }
    let server = std::thread::Builder::new()
        .name("sightline-mcp".into())
        .stack_size(STACK)
        .spawn(run);
    match server.map(|h| h.join()) {
        Ok(Ok(code)) => code,
        Ok(Err(_)) => std::process::ExitCode::FAILURE,
        Err(e) => {
            eprintln!("sightline-mcp: couldn't start: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> std::process::ExitCode {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("sightline-mcp: couldn't start: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    rt.block_on(async {
        let tools = tools::Sightline::default();
        let service = match tools.clone().serve(stdio()).await {
            Ok(s) => s,
            Err(e) => {
                eprintln!("sightline-mcp: MCP start failed: {e}");
                return std::process::ExitCode::FAILURE;
            }
        };
        if let Some(info) = service.peer().peer_info() {
            let app = &info.client_info;
            tools
                .used_from(link::app_name(&app.name, app.title.as_deref()))
                .await;
        }
        match service.waiting().await {
            Ok(_) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("sightline-mcp: stopped: {e}");
                std::process::ExitCode::FAILURE
            }
        }
    })
}
