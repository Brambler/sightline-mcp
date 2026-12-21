//! sightline-mcp: an MCP server on stdio that drives a running Sightline over
//! its live control channel (research §28). stdout carries only MCP
//! messages; anything else goes to stderr, and the token never does.

mod link;
mod params;
mod text;
mod tools;

use rmcp::{ServiceExt, transport::stdio};

/// rmcp's request futures are large; Windows gives the main thread 1 MiB,
/// which an unoptimised build overflows. The server runs on its own thread.
const STACK: usize = 8 * 1024 * 1024;

fn main() -> std::process::ExitCode {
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
        let service = match tools::Sightline::default().serve(stdio()).await {
            Ok(s) => s,
            Err(e) => {
                eprintln!("sightline-mcp: MCP start failed: {e}");
                return std::process::ExitCode::FAILURE;
            }
        };
        match service.waiting().await {
            Ok(_) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("sightline-mcp: stopped: {e}");
                std::process::ExitCode::FAILURE
            }
        }
    })
}
