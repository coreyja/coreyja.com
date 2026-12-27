use std::time::Duration;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use axum_extra::extract::Host;
use cja::server::session::Session;
use cja::tasks::{ShutdownBudget, Supervisor};
use cja::Result;
use cja::{
    jobs::{worker::job_worker, JobWorkerConfig},
    server::run_server_until,
};
use color_eyre::eyre::Context as _;
use serde_json::Map;
use tracing::info;

use crate::http_server::auth::session::DBSession;
use crate::tracking;
use crate::{cron::run_cron, http_server::routes, jobs::Jobs, AppState};

const IGNORED_PATH_PREFIXES: &[&str] = &["/static", "/styles"];

#[axum_macros::debug_middleware(state = AppState)]
async fn pageview_middleware(
    State(state): State<AppState>,
    Host(hostname): Host,
    Session(session): Session<DBSession>,
    request: Request,
    next: Next,
) -> Response {
    let uri = request.uri();

    let path = uri.path();
    let parsed_path = std::path::Path::new(&path);
    let extension = parsed_path.extension();

    if IGNORED_PATH_PREFIXES
        .iter()
        .any(|prefix| path.starts_with(prefix))
    {
        tracing::debug!(path =? path, "Ignoring pageview event for ignored path prefix");

        return next.run(request).await;
    }

    if let Some(ext) = extension {
        let ext = ext.to_string_lossy();
        tracing::debug!(path =? path, extension =% ext, "Ignoring pageview event for path with extension");

        return next.run(request).await;
    }

    let mut props = Map::new();
    props.insert("$current_url".to_string(), uri.to_string().into());
    props.insert("$host".to_string(), hostname.into());

    let fly_region = request
        .headers()
        .get("fly-region")
        .and_then(|h| h.to_str().ok());
    if let Some(fly_region) = fly_region {
        props.insert("fly-region".to_string(), fly_region.into());
    }

    let mut user_id = session.user_id.map(|u| u.to_string());

    let user_agent = request
        .headers()
        .get("user-agent")
        .and_then(|h| h.to_str().ok());

    if let Some(user_agent) = user_agent {
        if user_agent.contains("DigitalOcean Uptime Probe") {
            user_id = Some("service:digitalocean-uptime-probe".to_string());
        }

        props.insert("$user_agent".to_string(), user_agent.into());
    }

    let referrer = request
        .headers()
        .get("referer")
        .and_then(|h| h.to_str().ok());
    if let Some(referrer) = referrer {
        props.insert("$referrer".to_string(), referrer.into());

        let parsed_referer = url::Url::parse(referrer);
        if let Ok(parsed_referer) = parsed_referer {
            let host = parsed_referer.host_str();

            if let Some(host) = host {
                props.insert("$referring_domain".to_string(), host.into());
            } else {
                props.insert("$referring_domain".to_string(), "$direct".into());
            }
        } else {
            props.insert("$referring_domain".to_string(), "$direct".into());
        }
    } else {
        props.insert("$referrer".to_string(), "$direct".into());
        props.insert("$referring_domain".to_string(), "$direct".into());
    }

    if tracking::posthog::capture_event(&state, "$pageview", user_id, Some(props))
        .await
        .is_err()
    {
        tracing::error!("Failed to capture pageview event");
    }

    next.run(request).await
}

/// Parse the worker role gates from their raw env values: a role is enabled
/// only when its `*_DISABLED` var is unset or equals "false"; any other
/// value (including "true") disables it. This is exactly the parse the job
/// and cron worker spawn branches use, so the spawn branches and the boot
/// manifest gate below share one decision.
fn worker_roles(jobs_disabled: Option<&str>, cron_disabled: Option<&str>) -> (bool, bool) {
    fn role_enabled(disabled: Option<&str>) -> bool {
        disabled.unwrap_or("false") == "false"
    }

    (role_enabled(jobs_disabled), role_enabled(cron_disabled))
}

/// Only the process role with the complete cron + job registries (web +
/// jobs + cron in one process) may emit the boot manifest. A partial role
/// must never emit, because a later partial snapshot would overwrite the
/// full one in `PostHog`.
fn should_emit_manifest(jobs_enabled: bool, cron_enabled: bool) -> bool {
    jobs_enabled && cron_enabled
}

pub(crate) async fn serve() -> Result<()> {
    let discord = crate::discord::setup().await?;

    let app_state = AppState::from_env(discord.client.clone()).await?;

    *discord.app_state_holder.lock().unwrap() = Some(app_state.clone());
    let job_registry = Jobs;

    // Build the cron registry once to drive the cron worker (when enabled).
    let cron_registry = crate::cron::cron_registry();
    let timezone = crate::cron::cron_timezone()?;

    // Worker gates, parsed once and reused for the spawn branches and the
    // boot manifest gate below.
    let (jobs_enabled, cron_enabled) = worker_roles(
        std::env::var("JOBS_DISABLED").ok().as_deref(),
        std::env::var("CRON_DISABLED").ok().as_deref(),
    );

    // Blink discovers this app's crons, jobs and HTTP monitors only from the
    // `cja_manifest` PostHog capture event. Exactly one process role emits,
    // and only this role (web + jobs + cron in one process) has the complete
    // registries: a web-only or partial role must never emit, because a later
    // partial snapshot would overwrite the full one in PostHog. The app name
    // MUST equal the tracing service name ("server", given to
    // TracingConfig::new above) because Blink's go-live audit matches
    // apps.slug against PostHog logs.service_name. Emitted before the
    // registry moves into run_cron; the send is spawned by cja and never
    // blocks boot, but an invalid declaration returns Err even with no
    // token, so boot fails loudly.
    if should_emit_manifest(jobs_enabled, cron_enabled) {
        cja::posthog_manifest::emit_boot_manifest::<Jobs, AppState>(
            &app_state,
            &cja::posthog_manifest::BootManifest::new(
                "server",
                &cron_registry,
                &timezone,
                &[],
                &[],
            )
            .git_sha(env!("VERGEN_GIT_SHA")),
        )
        .wrap_err("invalid Blink boot manifest declaration")?;
    } else {
        info!("Skipping PostHog boot manifest: jobs or cron disabled in this process");
    }

    // Registers SIGTERM and SIGINT (Fly sends SIGINT, see `kill_signal` in
    // fly.toml) and stops every task within the budget. cja#105 defaults are
    // 1s of job drain plus 0.5s of exit grace (plus up to 3s of telemetry
    // flush, inside `main`), which fits the 5s `kill_timeout`.
    let mut supervisor = Supervisor::new(ShutdownBudget::from_env())?;
    let shutdown = supervisor.shutdown_token();

    info!("Spawning Tasks");
    supervisor.spawn(
        "server",
        run_server_until(
            routes::make_router()
                .layer(axum::middleware::from_fn_with_state(
                    app_state.clone(),
                    pageview_middleware,
                ))
                .with_state(app_state.clone()),
            shutdown.clone().cancelled_owned(),
        ),
    );

    if jobs_enabled {
        info!("Jobs Enabled");
        supervisor.spawn(
            "jobs",
            job_worker(
                app_state.clone(),
                job_registry,
                Duration::from_millis(500),
                cja::jobs::DEFAULT_MAX_RETRIES,
                shutdown.clone(),
                JobWorkerConfig {
                    shutdown_drain_timeout: supervisor.budget().job_drain,
                    ..JobWorkerConfig::default()
                },
            ),
        );
    } else {
        info!("Jobs Disabled");
    }

    if cron_enabled {
        info!("Cron Enabled");
        supervisor.spawn(
            "cron",
            run_cron(app_state.clone(), cron_registry, timezone, shutdown.clone()),
        );
    } else {
        info!("Cron Disabled");
    }

    if std::env::var("DISCORD_BOT_DISABLED").unwrap_or_else(|_| "false".to_string()) == "false" {
        info!("Discord Bot Enabled");
        supervisor.spawn("discord", run_discord_bot(discord.bot, shutdown));
    } else {
        info!("Discord Bot Disabled");
    }

    info!("Tasks Spawned");

    let result = supervisor.run().await;

    info!("Main Returning");

    result
}

/// The supervisor treats a task that ends by itself as fatal and stops the
/// process. The site should stay up without the bot (as it did before the
/// supervisor), so a bot failure is logged and the task then idles until
/// shutdown instead of returning.
async fn run_discord_bot(
    bot: crate::discord::DiscordBot,
    shutdown: cja::jobs::CancellationToken,
) -> Result<()> {
    if let Err(error) = bot.run(shutdown.clone()).await {
        tracing::error!(error = %format!("{error:#}"), "Discord bot stopped; continuing without it");
    }
    shutdown.cancelled().await;

    Ok(())
}

#[cfg(test)]
mod boot_manifest_tests {
    use cja::posthog_manifest::BootManifest;

    use super::*;

    /// A role is enabled only when its `*_DISABLED` var is unset or equals
    /// "false"; anything else (including "true" or a junk value) disables
    /// it. Only the role with BOTH workers enabled may emit the manifest.
    #[test]
    fn manifest_emits_when_both_gates_unset() {
        let (jobs, cron) = worker_roles(None, None);
        assert_eq!((jobs, cron), (true, true));
        assert!(should_emit_manifest(jobs, cron));
    }

    #[test]
    fn manifest_emits_when_both_gates_explicitly_false() {
        let (jobs, cron) = worker_roles(Some("false"), Some("false"));
        assert_eq!((jobs, cron), (true, true));
        assert!(should_emit_manifest(jobs, cron));
    }

    #[test]
    fn manifest_skips_when_jobs_disabled() {
        let (jobs, cron) = worker_roles(Some("true"), None);
        assert_eq!((jobs, cron), (false, true));
        assert!(!should_emit_manifest(jobs, cron));
    }

    #[test]
    fn manifest_skips_when_cron_disabled() {
        let (jobs, cron) = worker_roles(None, Some("true"));
        assert_eq!((jobs, cron), (true, false));
        assert!(!should_emit_manifest(jobs, cron));
    }

    #[test]
    fn junk_gate_value_disables_that_role() {
        let (jobs, cron) = worker_roles(None, Some("yes"));
        assert_eq!((jobs, cron), (true, false));
        assert!(!should_emit_manifest(jobs, cron));

        let (jobs, cron) = worker_roles(Some("yes"), None);
        assert_eq!((jobs, cron), (false, true));
        assert!(!should_emit_manifest(jobs, cron));
    }

    /// Invalid declarations must return `Err` even with no capture token:
    /// cja validates the manifest before reading `PostHogCredentials`, so
    /// boot surfaces the problem instead of swallowing it. Asserted with no
    /// env mutation — the `Err` path never touches the environment or the
    /// network, and the lazy pool is never queried.
    #[tokio::test]
    async fn emit_boot_manifest_rejects_invalid_declaration() {
        let pool = crate::http_server::test_helpers::lazy_test_pool();
        let state = crate::http_server::test_helpers::create_test_state(pool).await;
        let registry = crate::cron::cron_registry();
        let tz = crate::cron::cron_timezone().unwrap();

        let empty_name = BootManifest::new("", &registry, &tz, &[], &[]);
        let result =
            cja::posthog_manifest::emit_boot_manifest::<Jobs, AppState>(&state, &empty_name);
        assert!(result.is_err(), "empty app name must be rejected");

        let unknown_critical = BootManifest::new("server", &registry, &tz, &["NoSuchJob"], &[]);
        let result =
            cja::posthog_manifest::emit_boot_manifest::<Jobs, AppState>(&state, &unknown_critical);
        assert!(result.is_err(), "unknown critical job must be rejected");
    }
}
