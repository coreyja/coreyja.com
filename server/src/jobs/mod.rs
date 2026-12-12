use cja::impl_job_registry;

use crate::state::AppState;

use self::{
    discord_message_processor::ProcessDiscordMessage,
    discord_thread_create_processor::ProcessDiscordThreadCreate,
    linear_webhook_processor::ProcessLinearWebhook, sponsors::RefreshSponsors,
    thread_processor::ProcessThreadStep, youtube_videos::RefreshVideos,
};

pub mod bytes_discord_posts;
pub mod discord_message_processor;
pub mod discord_thread_create_processor;
pub mod linear_webhook_processor;
pub mod refresh_discord;
pub mod sponsors;
pub mod thread_processor;
pub mod youtube_videos;

impl_job_registry!(
    AppState,
    RefreshSponsors,
    RefreshVideos,
    bytes_discord_posts::PostByteSubmission,
    refresh_discord::RefreshDiscordChannels,
    ProcessThreadStep,
    ProcessDiscordMessage,
    ProcessDiscordThreadCreate,
    ProcessLinearWebhook
);

#[cfg(test)]
mod tests {
    use cja::jobs::registry::JobRegistry;

    use super::*;

    #[test]
    fn registry_has_exactly_eight_jobs() {
        let mut names = <Jobs as JobRegistry<AppState>>::job_names().to_vec();
        names.sort_unstable();
        assert_eq!(
            names,
            vec![
                "PostByteSubmission",
                "ProcessDiscordMessage",
                "ProcessDiscordThreadCreate",
                "ProcessLinearWebhook",
                "ProcessThreadStep",
                "RefreshDiscordChannels",
                "RefreshSponsors",
                "RefreshVideos"
            ]
        );
    }
}
