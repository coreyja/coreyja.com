#![allow(dead_code)]
#![allow(clippy::unused_async)]
#![allow(clippy::struct_field_names)]

use std::sync::Arc;

use clap::Parser;
use commands::Command;

use serde::{Deserialize, Serialize};

use tracing::instrument;

pub use cja::Result;

mod twitch;

mod http_server;

mod github;

mod commands;

mod encrypt;

pub mod tracking;

pub mod cron;
pub mod jobs;
pub mod state;
pub(crate) use state::{AppConfig, AppState};

pub(crate) mod anthropic;
pub(crate) mod buttondown;
pub(crate) mod google;
pub(crate) mod human_time;

pub(crate) mod linear;

pub(crate) mod discord;
pub(crate) mod discord_interactive;

pub(crate) mod bluesky;
pub(crate) mod bsky;

pub(crate) mod al;

pub(crate) mod memory;

pub(crate) mod agentic_threads;

pub(crate) mod agent_config;

#[derive(Parser)]
#[command(author, version, about)]
struct CliArgs {
    #[clap(subcommand)]
    command: Option<Command>,
}

fn main() -> Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()?
        .block_on(async { async_main().await })
}

async fn async_main() -> Result<()> {
    // Hold the telemetry handle and flush it on exit: cja's TracingConfig
    // installs the Eyes and PostHog OTLP layers, and without the explicit
    // `shutdown().await` every buffer is dropped on exit instead of flushed
    // (cja bounds the flush at ~3s).
    let telemetry = cja::setup::TracingConfig::new("server")
        .version(env!("CARGO_PKG_VERSION"))
        .init()?;

    let cli = CliArgs::parse();
    let command = cli.command.unwrap_or_default();

    let result = command.run().await;
    if let Err(error) = &result {
        tracing::error!(error = %format!("{error:#}"), "application command failed");
    }
    let flush = telemetry.shutdown().await;
    if result.is_ok() {
        flush?;
    }
    result
}

#[cfg(test)]
mod test {

    #[test]
    fn validate() -> cja::Result<()> {
        crate::commands::validate::validate()
    }
}
