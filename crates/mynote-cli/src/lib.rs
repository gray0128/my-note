pub mod cli;
pub mod clip_watch;
pub mod clipboard;
pub mod daemon;
pub mod exec_host;
pub mod formatters;
pub mod help;
pub mod local_ipc;
pub mod mcp;
pub mod output;
pub mod runner;
pub mod share_config_sync;
pub mod share_drivers;
pub mod sync_client;
pub mod upgrade;
pub mod wasm_host;

pub fn run() -> i32 {
    runner::run_from(std::env::args_os())
}
