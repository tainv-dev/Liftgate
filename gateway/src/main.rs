mod antigravity;
mod auth;
mod cli;
mod config;
mod fsutil;
mod jsonutil;
mod protocol;
mod router;
mod server;
mod telemetry;

fn main() {
    std::process::exit(cli::run());
}
