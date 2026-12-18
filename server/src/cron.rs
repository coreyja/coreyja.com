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
    jiff::tz::TimeZone::get("America/New_York").wrap_err("Failed to load America/New_York timezone")
}

pub(crate) async fn run_cron(
    app_state: AppState,
    registry: CronRegistry<AppState>,
    timezone: jiff::tz::TimeZone,
    shutdown: cja::jobs::CancellationToken,
) -> cja::Result<()> {
    Worker::new_with_timezone(app_state, registry, timezone, Duration::from_secs(10))
        .run(shutdown)
        .await;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cja::jobs::registry::JobRegistry;

    use super::*;
    use crate::jobs::Jobs;

    #[test]
    fn registry_has_exactly_the_three_refresh_crons() {
        let registry = cron_registry();

        let mut names: Vec<_> = registry.jobs().keys().copied().collect();
        names.sort_unstable();
        assert_eq!(
            names,
            vec!["RefreshDiscordChannels", "RefreshSponsors", "RefreshVideos"]
        );

        for cron in registry.jobs().values() {
            match &cron.schedule {
                cja::cron::Schedule::Interval(cja::cron::IntervalSchedule(interval)) => {
                    assert_eq!(interval, &Duration::from_secs(3600), "cron {}", cron.name);
                }
                cja::cron::Schedule::Cron(_) => {
                    panic!("expected interval schedule for cron {}", cron.name)
                }
            }
        }
    }

    #[test]
    fn cron_timezone_resolves_america_new_york() {
        let tz = cron_timezone().unwrap();
        let expected = jiff::tz::TimeZone::get("America/New_York").unwrap();
        assert_eq!(tz, expected);
    }

    /// Every cron enqueues a job type; a name missing from the job registry
    /// would enqueue an unregistered type on every tick (the failure mode a
    /// prior cja app shipped).
    #[test]
    fn every_cron_name_is_a_registered_job() {
        let job_names = <Jobs as JobRegistry<AppState>>::job_names();
        for name in cron_registry().jobs().keys() {
            assert!(
                job_names.contains(name),
                "cron {name} is not in the job registry"
            );
        }
    }
}
