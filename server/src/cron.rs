use std::time::Duration;

use cja::color_eyre::eyre::Context;
use cja::cron::{CronRegistry, Worker};

use crate::{
    jobs::{
        refresh_discord::RefreshDiscordChannels, sponsors::RefreshSponsors,
        youtube_videos::RefreshVideos,
    },
    state::AppState,
};

fn one_hour() -> Duration {
    Duration::from_hours(1)
}

pub(crate) fn cron_registry() -> CronRegistry<AppState> {
    let mut registry = CronRegistry::new();

    registry.register_job(RefreshSponsors, None, one_hour());
    registry.register_job(RefreshVideos, None, one_hour());
    registry.register_job(RefreshDiscordChannels, None, one_hour());

    registry
}

/// The IANA timezone the crons run in. One source for the cron worker, the
/// admin crons page's `next_run`, and the Blink boot manifest.
pub(crate) fn cron_timezone() -> cja::Result<jiff::tz::TimeZone> {
    jiff::tz::TimeZone::get("America/New_York")
        .wrap_err("Failed to load America/New_York timezone")
}

pub(crate) async fn run_cron(
    app_state: AppState,
    registry: CronRegistry<AppState>,
    timezone: jiff::tz::TimeZone,
    shutdown: cja::jobs::CancellationToken,
) -> cja::Result<()> {
    Worker::new_with_timezone(
        app_state,
        registry,
        timezone,
        Duration::from_secs(10),
    )
    .run(shutdown)
    .await;

    Ok(())
}
