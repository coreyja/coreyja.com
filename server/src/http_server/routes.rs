use std::{path::PathBuf, str::FromStr};

use posts::blog::BlogPosts;
use serde::{Deserialize, Serialize};

use super::{
    admin, auth, get, pages, post, templates, webhooks, AppState, Arc, IntoResponse, Path,
    Redirect, Response, ResponseResult, Result, Router, ServerError, State, ToCanonicalPath, Uri,
    COMIC_CODE_STYLES, STATIC_ASSETS, TAILWIND_STYLES,
};

const ARBORIUM_CSS: &str = include_str!("../styles/arborium.css");

#[allow(clippy::too_many_lines)]
pub(crate) fn make_router() -> Router<AppState> {
    Router::new()
        .route("/_", get(pages::admin::versions))
        .route("/static/{*path}", get(static_assets))
        .route("/styles/syntax.css", get(|| async { ARBORIUM_CSS }))
        .route("/styles/tailwind.css", get(|| async { TAILWIND_STYLES }))
        .route(
            "/styles/comic_code.css",
            get(|| async { COMIC_CODE_STYLES }),
        )
        .route("/", get(pages::home::home_page))
        .route("/privacy", get(pages::legal::privacy_policy))
        .route("/contact", get(pages::contact::contact))
        .route("/posts/rss.xml", get(pages::blog::rss_feed))
        .route("/rss.xml", get(pages::blog::full_rss_feed))
        .route("/posts", get(pages::blog::posts_index))
        .route(
            "/posts/weekly/",
            // I accidentally published by first newsletter under this path
            // so I'm redirecting it to the newsletter home page. I'll
            // update the few links I made outside this blog to the correct link
            get(|| async { Redirect::permanent("/newsletter") }),
        )
        .route("/posts/{*key}", get(pages::blog::post_get))
        .route("/pace", get(pages::pace::pace_dashboard))
        .route("/notes", get(pages::notes::notes_index))
        .route("/notes/rss.xml", get(pages::notes::rss_feed))
        .route("/notes/{slug}", get(pages::notes::notes_get))
        .route("/til", get(|| async { Redirect::permanent("/notes") }))
        .route(
            "/til/rss.xml",
            get(|| async { Redirect::permanent("/notes/rss.xml") }),
        )
        .route(
            "/til/{slug}",
            get(|Path(slug): Path<String>| async move {
                Redirect::permanent(&format!("/notes/{slug}"))
            }),
        )
        .route("/podcast", get(pages::podcast::podcast_index))
        .route("/podcast/feed.xml", get(pages::podcast::podcast_rss_feed))
        .route("/podcast/{slug}", get(pages::podcast::podcast_get))
        // OG card SVG routes — these are bare `{slug}` (no `.svg` suffix in the matcher)
        // because axum 0.8's `matchit` router rejects literal text after a path param
        // within the same segment (`{slug}.svg` errors). Handlers `strip_suffix(".svg")`
        // on the captured slug so URLs work with or without the suffix, and the
        // `og:image` URLs emitted in page meta tags include `.svg` so the response shape
        // is unambiguous to scrapers. Don't reintroduce `.svg` here without first
        // verifying axum's matchit supports it. See `pages/og.rs`.
        .route("/og/posts/{slug}", get(pages::og::og_post_svg))
        .route("/og/podcast/{slug}", get(pages::og::og_podcast_svg))
        .route("/og/weekly/{slug}", get(pages::og::og_weekly_svg))
        .route("/og/notes/{slug}", get(pages::og::og_note_svg))
        .route("/og/publication/{key}", get(pages::og::og_publication_svg))
        // standard.site verification endpoints (plain text, publication AT URI).
        // `/.well-known/site.standard.publication`        → publication at domain root
        // `/.well-known/site.standard.publication/{path}` → publication at `/{path}`
        .route(
            "/.well-known/site.standard.publication",
            get(pages::well_known::well_known_publication_root),
        )
        .route(
            "/.well-known/site.standard.publication/{*path}",
            get(pages::well_known::well_known_publication_with_path),
        )
        .route("/projects", get(pages::projects::projects_index))
        .route("/projects/{slug}", get(pages::projects::projects_get))
        .route("/videos", get(pages::videos::video_index))
        .route("/videos/{id}", get(pages::videos::video_get))
        .route("/tags/{*tag}", get(redirect_to_posts_index))
        .route("/year/{*year}", get(redirect_to_posts_index))
        .nest("/blog", old_blog_routes())
        .route("/newsletter", get(newsletter_get))
        .route("/auth/github", get(auth::github_oauth::github_oauth))
        .route("/api/linear/auth", get(auth::linear_oauth::linear_auth))
        .route(
            "/api/linear/callback",
            get(auth::linear_oauth::linear_callback),
        )
        .nest("/login", pages::login::routes())
        .route("/my/account", get(pages::account::account_page))
        .route("/my/sponsorship", get(pages::account::sponsorship_page))
        .route("/admin/auth/google", get(admin::auth::google_auth))
        .route(
            "/admin/auth/google/callback",
            get(admin::auth::google_auth_callback),
        )
        .route(
            "/admin/auth/linkedin",
            get(admin::linkedin_auth::linkedin_auth),
        )
        .route(
            "/admin/auth/linkedin/callback",
            get(admin::linkedin_auth::linkedin_auth_callback),
        )
        .route(
            "/admin/jobs/refresh_youtube",
            post(admin::job_routes::refresh_youtube),
        )
        .route("/admin", get(admin::dashboard))
        .route("/admin/crons", get(admin::crons::list_crons))
        .route("/admin/crons/reset", post(admin::crons::reset_cron))
        .route("/admin/crons/run", post(admin::crons::run_cron))
        .route("/admin/threads", get(admin::threads::threads_list))
        .route("/admin/threads/{id}", get(admin::threads::thread_detail))
        .route(
            "/admin/threads/{id}/messages",
            get(admin::threads::thread_messages),
        )
        .route("/admin/threads/{id}/json", get(admin::threads::thread_json))
        .route(
            "/admin/tool-suggestions",
            get(admin::tool_suggestions::tool_suggestions_list),
        )
        .route(
            "/admin/tool-suggestions/{id}/dismiss",
            post(admin::tool_suggestions::dismiss_suggestion),
        )
        .route(
            "/admin/tool-suggestions/{id}/skip",
            post(admin::tool_suggestions::skip_suggestion),
        )
        .nest("/admin/persona", admin::persona::router())
        .nest("/admin/memories", admin::memories::router())
        .route(
            "/api/linear/webhooks",
            post(webhooks::linear::linear_webhook),
        )
        .route("/bytes", get(pages::bytes::bytes_index))
        .route("/bytes/{slug}", get(pages::bytes::byte_get))
        .route(
            "/bytes/{slug}/leaderboard",
            get(pages::bytes::single_leaderboard),
        )
        .route("/bytes_leaderboard", get(pages::bytes::overall_leaderboard))
        .fallback(fallback)
}

fn old_blog_routes() -> Router<AppState> {
    #[derive(Serialize, Deserialize)]
    struct OldRoutePath {
        year: String,
        month: String,
        date: String,
        slug: String,
    }

    Router::new()
        .route(
            "/{year}/{month}/{date}/{slug}",
            get(
                |Path(OldRoutePath { slug, .. }): Path<OldRoutePath>| async move {
                    let Ok(mut slug) = PathBuf::from_str(&slug);

                    slug.set_extension("");

                    Redirect::permanent(&format!("/posts/{}", slug.display())).into_response()
                },
            ),
        )
        .fallback(redirect_to_posts_index)
}

async fn redirect_to_posts_index() -> impl IntoResponse {
    Redirect::permanent("/posts")
}

async fn fallback(uri: Uri, State(posts): State<Arc<BlogPosts>>) -> Result<Response, ServerError> {
    let path = uri.path();
    let decoded = urlencoding::decode(path)?;
    let key = decoded.as_ref();
    let key = key.strip_prefix('/').unwrap_or(key);
    let key = key.strip_suffix('/').unwrap_or(key);

    let post = posts.posts().iter().find(|p| p.matches_path(key).is_some());

    let resp = match post {
        Some(post) => {
            Redirect::permanent(&format!("/posts/{}", post.path.canonical_path())).into_response()
        }
        None => axum::http::StatusCode::NOT_FOUND.into_response(),
    };

    Ok(resp)
}

async fn static_assets(Path(p): Path<String>) -> ResponseResult {
    let path = p.strip_prefix('/').unwrap_or(&p);
    let path = path.strip_suffix('/').unwrap_or(path);

    let entry = STATIC_ASSETS.get_file(path);

    let Some(entry) = entry else {
        return Ok((
            axum::http::StatusCode::NOT_FOUND,
            format!("Static asset {path} not found"),
        )
            .into_response());
    };

    let mime = mime_guess::from_path(path).first_or_octet_stream();

    let mut headers = axum::http::HeaderMap::new();
    headers.insert(axum::http::header::CONTENT_TYPE, mime.to_string().parse()?);

    Ok((headers, entry.contents()).into_response())
}

async fn newsletter_get(State(posts): State<Arc<BlogPosts>>) -> ResponseResult {
    let newsletters = posts
        .by_recency()
        .into_iter()
        .filter(|p| p.frontmatter.is_newsletter)
        .collect::<Vec<_>>();

    Ok((
        axum::http::StatusCode::OK,
        templates::newsletter::newsletter_page(newsletters),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use crate::http_server::test_helpers::{create_test_app, create_test_app_with_pool};
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    /// DEV-3251: the unauthenticated cookd webhook route is removed. A POST
    /// that previously reached the handler must now fall through to the
    /// router fallback and 404 before any body parsing or Cookd DB writes.
    /// (This drives the bare `make_router()` exactly as `create_test_app`
    /// builds it — no pageview middleware. Production wraps the router in
    /// `pageview_middleware`, which resolves a session and captures a
    /// `PostHog` event even for 404s; that middleware is out of scope here.)
    #[tokio::test]
    async fn cookd_webhook_route_is_gone() {
        let app = create_test_app().await;

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/webhooks/cookd")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    /// DEV-3251: the historical leaderboard read path survives the webhook
    /// removal — cookdwebhooks rows still render on /bytes/{slug}/leaderboard.
    #[sqlx::test(migrations = "../db/migrations")]
    async fn bytes_leaderboard_still_reads_cookdwebhooks(pool: sqlx::PgPool) {
        sqlx::query(
            "INSERT INTO CookdWebhooks (subdomain, slug, player_github_username, score, created_at, updated_at) \
             VALUES ('coreyja', 'color-blending', 'dev3251-test-user', 250, now(), now())",
        )
        .execute(&pool)
        .await
        .unwrap();

        let app = create_test_app_with_pool(pool).await;

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/bytes/color-blending/leaderboard")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8_lossy(&bytes);
        assert!(
            body.contains("dev3251-test-user"),
            "seeded submission missing from leaderboard"
        );
    }
}
