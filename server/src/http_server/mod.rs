use axum::{
    extract::{Path, State},
    http::Uri,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Router,
};
use include_dir::{include_dir, Dir};

use posts::{
    blog::{BlogPost, ToCanonicalPath},
    date::PostedOn,
    notes::NotePost,
    podcast::PodcastEpisode,
    title::Title,
    Post,
};
use std::sync::Arc;

use crate::{AppConfig, AppState, Result};
use errors::ServerError;

use self::{
    pages::blog::md::{html::MarkdownRenderContext, IntoHtml, SyntaxHighlightingContext},
    templates::ShortDesc,
};

pub(crate) mod cmd;
pub(crate) mod components;

pub(crate) mod pages;

mod config;
pub mod current_user;
pub mod errors;
mod routes;
mod templates;

pub(crate) mod auth;

pub(crate) mod admin;

pub(crate) mod webhooks;

#[cfg(test)]
pub(crate) mod test_helpers;

const TAILWIND_STYLES: &str = include_str!("../../../target/tailwind.css");
const COMIC_CODE_STYLES: &str = include_str!("../styles/comic_code.css");

const STATIC_ASSETS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/static");

type ResponseResult<T = Response> = Result<T, ServerError>;

pub(crate) trait LinkTo {
    fn relative_link(&self) -> String;

    fn absolute_link(&self, config: &AppConfig) -> String {
        config.app_url(&self.relative_link())
    }
}

impl LinkTo for BlogPost {
    fn relative_link(&self) -> String {
        format!("/posts/{}", self.path.canonical_path())
    }
}

impl LinkTo for NotePost {
    fn relative_link(&self) -> String {
        format!("/notes/{}", self.frontmatter.slug)
    }
}

impl LinkTo for PodcastEpisode {
    fn relative_link(&self) -> String {
        format!("/podcast/{}", self.frontmatter.slug)
    }
}

pub(crate) trait ToRssItem {
    fn to_rss_item(
        &self,
        config: &AppConfig,
        context: &SyntaxHighlightingContext,
    ) -> Result<rss::Item>;
}

/// RFC 2822 writer for RSS `pubDate` (RSS 2.0 requires RFC 822/2822).
/// `Date::to_zoned_datetime(UTC)` goes from the civil date to midnight UTC,
/// and `jiff::fmt::rfc2822::to_string` is the only RFC 2822 formatter jiff
/// has (no `.to_rfc2822()` method exists on any jiff type).
pub(crate) fn rss_pub_date(d: jiff::civil::Date) -> crate::Result<String> {
    let midnight_utc = d.to_zoned_datetime(jiff::tz::TimeZone::UTC)?;
    jiff::fmt::rfc2822::to_string(&midnight_utc).map_err(Into::into)
}

impl<FrontMatter> ToRssItem for Post<FrontMatter>
where
    FrontMatter: PostedOn + Title,
    Post<FrontMatter>: LinkTo,
{
    fn to_rss_item(
        &self,
        config: &AppConfig,
        context: &SyntaxHighlightingContext,
    ) -> Result<rss::Item> {
        let link = self.absolute_link(config);

        let formatted_date = rss_pub_date(self.posted_on())?;

        Ok(rss::ItemBuilder::default()
            .title(Some(self.title().to_string()))
            .link(Some(link))
            .description(self.short_description())
            .pub_date(Some(formatted_date))
            .content(Some(
                self.markdown()
                    .ast
                    .0
                    .into_html(
                        config,
                        &MarkdownRenderContext {
                            syntax_highlighting: context.clone(),
                            current_article_path: self.relative_link(),
                        },
                    )?
                    .into_string(),
            ))
            .build())
    }
}

#[cfg(test)]
mod rss_tests {
    use super::rss_pub_date;

    /// RSS 2.0 `pubDate` is RFC 822/2822. 2025-01-06 is a Monday with a
    /// single-digit day, so this one string pins both the RFC 2822 layout
    /// and jiff's unpadded-day behavior.
    #[test]
    fn rss_pub_date_is_rfc2822_with_unpadded_day() {
        assert_eq!(
            rss_pub_date(jiff::civil::date(2025, 1, 6)).unwrap(),
            "Mon, 6 Jan 2025 00:00:00 +0000"
        );
    }
}
