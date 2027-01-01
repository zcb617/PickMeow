use crate::{
    models::{
        api,
        short_post::{PostMedia, PostMediaKind, PostMetrics, ShortPost},
    },
    platforms::x::short_post::media,
    repositories::short_post::ExternalPost,
    services::query,
};
use std::{collections::HashSet, path::Path};

pub(super) fn reposters(post: &ExternalPost) -> Vec<api::XAuthor> {
    let mut seen = HashSet::new();
    post.archived
        .reposters
        .iter()
        .filter(|a| seen.insert(a.handle.trim_start_matches('@').to_lowercase()))
        .map(query::author)
        .collect()
}
pub(super) fn metric(metrics: &PostMetrics, field: &str) -> Option<u64> {
    match field {
        "views" => metrics.views,
        "likes" => metrics.likes,
        "bookmarks" => metrics.bookmarks,
        "replies" => metrics.replies,
        "reposts" => metrics.reposts,
        "quotes" => metrics.quotes,
        _ => None,
    }
}
pub(super) fn text_matches(post: &ShortPost, q: &str) -> bool {
    let mut current = Some(post);
    while let Some(post) = current {
        if post.text.to_lowercase().contains(q) {
            return true;
        }
        current = post.quote.as_deref();
    }
    false
}
pub(super) fn metadata(position: usize, m: &PostMedia) -> api::XMedia {
    api::XMedia {
        position,
        kind: match m.kind() {
            PostMediaKind::Image => "image",
            PostMediaKind::Video => "video",
            PostMediaKind::Unsupported => "unsupported",
        },
        width: m.width,
        height: m.height,
        duration: m.duration,
    }
}
pub(super) fn summary(entry: ExternalPost) -> api::ShortPostSummary {
    let reposters = reposters(&entry);
    let post = entry.archived.post;
    let mut count = api::MediaCount {
        images: 0,
        videos: 0,
        unsupported: 0,
    };
    for m in &post.media {
        match m.kind() {
            PostMediaKind::Image => count.images += 1,
            PostMediaKind::Video => count.videos += 1,
            PostMediaKind::Unsupported => count.unsupported += 1,
        }
    }
    api::ShortPostSummary {
        id: post.id,
        source_url: query::source_url(&post.url),
        author: query::author(&post.author),
        published_ms: post.published_ms,
        published: query::timestamp(post.published_ms),
        favorite: entry.archived.favorite,
        text: post.text.chars().take(500).collect(),
        text_truncated: post.text.chars().count() > 500,
        has_quote: post.quote.is_some(),
        quote_author: post.quote.as_ref().map(|p| query::author(&p.author)),
        reposters,
        media_count: count,
        metrics: query::metrics(&post.metrics),
        collected_replies_count: entry.collected_count,
    }
}
pub(super) fn detail(data: &Path, entry: ExternalPost) -> api::ShortPostDetail {
    let reposters = reposters(&entry);
    let post = entry.archived.post;
    let media = post
        .media
        .iter()
        .enumerate()
        .map(|(position, m)| api::ShortPostMedia {
            media: metadata(position, m),
            available: media::source(&media::archive_record(m), false)
                .is_some_and(|source| entry.local.available(data, &post.id, &source)),
        })
        .collect();
    let mut quotes = Vec::new();
    let mut current = post.quote.as_deref();
    while let Some(p) = current {
        quotes.push(api::QuotedPost {
            id: p.id.clone(),
            source_url: query::source_url(&p.url),
            author: query::author(&p.author),
            published_ms: p.published_ms,
            published: query::timestamp(p.published_ms),
            text: p.text.clone(),
            media: p
                .media
                .iter()
                .enumerate()
                .map(|(i, m)| metadata(i, m))
                .collect(),
        });
        current = p.quote.as_deref();
    }
    api::ShortPostDetail {
        id: post.id,
        source_url: query::source_url(&post.url),
        author: query::author(&post.author),
        published_ms: post.published_ms,
        published: query::timestamp(post.published_ms),
        favorite: entry.archived.favorite,
        reposters,
        replying_to: post.replying_to.map(|r| api::XReplyTarget {
            handle: r.handle.map(|h| query::handle(&h)),
            post_id: r.post_id,
            url: r.url.map(|u| query::source_url(&u)),
        }),
        text: post.text,
        quotes,
        media,
        metrics: query::metrics(&post.metrics),
        metrics_observed_ms: entry.observed_ms,
        replies: api::ShortPostReplies {
            collected_count: entry.collected_count,
            scan: entry.scan,
        },
    }
}
