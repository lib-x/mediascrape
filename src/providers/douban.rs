//! Douban subject suggestions and details for movies and series.
use super::norm;
use crate::{Error, ExternalIds, MediaKind, MediaMetadata, MetadataProvider, Query, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

const SUGGESTIONS: &str = "https://movie.douban.com/j/subject_suggest";
const DETAILS: &str = "https://m.douban.com/rexxar/api/v2";
const USER_AGENT: &str = concat!(
    "lib-x/mediascrape/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/lib-x/mediascrape)"
);

/// Build the public Douban suggestion URL for a title.
///
/// Callers with their own authentication or routing can fetch this URL and pass the
/// parsed JSON to [`suggestions`].
#[must_use]
pub fn suggestion_url(title: &str) -> reqwest::Url {
    let mut url = reqwest::Url::parse(SUGGESTIONS).expect("valid static Douban suggestion URL");
    url.query_pairs_mut().append_pair("q", title);
    url
}

/// A movie or series suggested by Douban.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Candidate {
    /// Numeric Douban subject ID.
    pub id: String,
    /// Localized title.
    pub title: String,
    /// Alternative title returned by the search endpoint.
    pub alias: String,
    /// Release year, if present.
    pub year: String,
    /// Douban route name (`movie` or `tv`).
    pub kind: String,
    /// Suggested poster URL, if present.
    pub image: String,
}

/// Validate a numeric Douban subject ID before adding it to an endpoint path.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 16
        && !id.starts_with('0')
        && id.bytes().all(|b| b.is_ascii_digit())
}

fn text(value: &Value, cap: usize) -> String {
    match value {
        Value::String(s) => s.trim().chars().take(cap).collect(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Decode Douban suggestions, removing people, malformed entries and duplicate IDs.
///
/// # Errors
/// Returns an error for malformed response envelopes.
pub fn suggestions(body: &Value) -> Result<Vec<Candidate>> {
    let rows = body
        .as_array()
        .filter(|rows| rows.len() <= 32)
        .ok_or(Error::InvalidResponse(
            "expected up to 32 Douban suggestions",
        ))?;
    let mut hits: Vec<Candidate> = Vec::new();
    for row in rows {
        let kind = row["type"]
            .as_str()
            .filter(|kind| !kind.trim().is_empty())
            .ok_or(Error::InvalidResponse("Douban suggestion has no type"))?;
        let id = text(&row["id"], 17);
        let title = text(&row["title"], 160);
        if !matches!(kind, "movie" | "tv")
            || !valid_id(&id)
            || title.is_empty()
            || hits.iter().any(|hit| hit.id == id)
        {
            continue;
        }
        hits.push(Candidate {
            id,
            title,
            kind: kind.into(),
            alias: text(&row["sub_title"], 160),
            year: text(&row["year"], 8),
            image: text(&row["img"], 1024),
        });
    }
    Ok(hits)
}

/// Pick a unique title or alias match, with optional year and route constraints.
#[must_use]
pub fn exact_candidate<'a>(
    title: &str,
    year: Option<&str>,
    kind: Option<&str>,
    hits: &'a [Candidate],
) -> Option<&'a Candidate> {
    let title = norm(title);
    if title.is_empty() {
        return None;
    }
    let mut matches = hits.iter().filter(|hit| {
        (norm(&hit.title) == title || norm(&hit.alias) == title)
            && year.is_none_or(|year| hit.year == year)
            && kind.is_none_or(|kind| hit.kind == kind)
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Metadata provider for Douban movie and TV subjects.
#[derive(Clone)]
pub struct Douban {
    http: reqwest::Client,
    suggestions_url: String,
    details_url: String,
    user_agent: Option<&'static str>,
}

impl fmt::Debug for Douban {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Douban").finish_non_exhaustive()
    }
}

impl Default for Douban {
    fn default() -> Self {
        Self::new()
    }
}

impl Douban {
    /// Use the public Douban endpoints with a default HTTP client.
    #[must_use]
    pub fn new() -> Self {
        Self {
            user_agent: Some(USER_AGENT),
            ..Self::with_client(reqwest::Client::new())
        }
    }

    /// Supply a client configured by the caller, for example with a trusted proxy.
    #[must_use]
    pub fn with_client(http: reqwest::Client) -> Self {
        Self {
            http,
            suggestions_url: SUGGESTIONS.into(),
            details_url: DETAILS.into(),
            user_agent: None,
        }
    }

    /// Configure the suggestion endpoint and details base URL for a compatible service.
    #[must_use]
    pub fn endpoints(mut self, suggestions: &str, details: &str) -> Self {
        self.suggestions_url = suggestions.into();
        self.details_url = details.trim_end_matches('/').into();
        self
    }

    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        params: &[(&str, &str)],
        referer: &str,
    ) -> Result<Option<T>> {
        let mut request = self
            .http
            .get(url)
            .query(params)
            .header(reqwest::header::REFERER, referer);
        if let Some(user_agent) = self.user_agent {
            request = request.header(reqwest::header::USER_AGENT, user_agent);
        }
        super::json(request).await
    }
}

#[derive(Deserialize)]
struct Details {
    #[serde(default)]
    title: String,
    #[serde(default)]
    original_title: String,
    year: Option<Value>,
    pubdate: Option<Vec<String>>,
    intro: Option<String>,
    genres: Option<Vec<String>>,
    countries: Option<Vec<String>>,
    pic: Option<Art>,
    rating: Option<Rating>,
}

#[derive(Deserialize)]
struct Art {
    large: Option<String>,
    normal: Option<String>,
}
#[derive(Deserialize)]
struct Rating {
    value: Option<f32>,
    count: Option<u32>,
}

#[async_trait]
impl MetadataProvider for Douban {
    fn name(&self) -> &'static str {
        "douban"
    }

    fn supports(&self, kind: MediaKind) -> bool {
        kind != MediaKind::Episode
    }

    async fn fetch(&self, query: &Query) -> Result<Option<MediaMetadata>> {
        if !self.supports(query.kind) {
            return Ok(None);
        }
        let kind = if query.kind == MediaKind::Movie {
            "movie"
        } else {
            "tv"
        };
        let id = match &query.ids.douban {
            Some(id) if valid_id(id) => id.clone(),
            Some(_) => return Err(Error::InvalidQuery("invalid Douban subject ID".into())),
            None if query.title.trim().is_empty() => return Ok(None),
            None => {
                let Some(raw) = self
                    .get::<Value>(
                        &self.suggestions_url,
                        &[("q", &query.title)],
                        "https://movie.douban.com/",
                    )
                    .await?
                else {
                    return Ok(None);
                };
                let hits = suggestions(&raw)?;
                let year = query.year.map(|year| year.to_string());
                let Some(hit) = exact_candidate(&query.title, year.as_deref(), Some(kind), &hits)
                else {
                    return Ok(None);
                };
                hit.id.clone()
            }
        };
        let url = format!("{}/{kind}/{id}", self.details_url);
        let Some(details) = self
            .get::<Details>(&url, &[], "https://m.douban.com/")
            .await?
        else {
            return Ok(None);
        };
        if details.title.trim().is_empty() {
            return Err(Error::InvalidResponse("Douban subject has no title"));
        }
        Ok(Some(MediaMetadata {
            kind: query.kind,
            title: details.title,
            original_title: details.original_title,
            year: details.year.and_then(|year| text(&year, 8).parse().ok()),
            release_date: details
                .pubdate
                .unwrap_or_default()
                .into_iter()
                .find_map(|date| {
                    let day = date.get(..10)?;
                    let bytes = day.as_bytes();
                    (bytes[4] == b'-'
                        && bytes[7] == b'-'
                        && bytes
                            .iter()
                            .enumerate()
                            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit()))
                    .then(|| day.to_owned())
                }),
            overview: details.intro.unwrap_or_default(),
            genres: details.genres.unwrap_or_default(),
            countries: details.countries.unwrap_or_default(),
            poster: details.pic.and_then(|art| art.large.or(art.normal)),
            rating: details.rating.as_ref().and_then(|rating| rating.value),
            votes: details.rating.and_then(|rating| rating.count),
            ids: ExternalIds {
                douban: Some(id),
                ..Default::default()
            },
            ..Default::default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_alias_requires_a_unique_title_and_year() {
        let hits = suggestions(&json!([
            {"id":"17","type":"movie","title":"月球","sub_title":"Moon","year":"2009","img":"https://img.example/moon.jpg"},
            {"id":"17","type":"movie","title":"月球","year":"2009"},
            {"id":"21","type":"movie","title":"Moon","year":2020},
            {"id":"22","type":"celebrity","title":"Moon","year":"2009"},
            {"id":"3/../../x","type":"movie","title":"Moon","year":"2009"}
        ])).unwrap();
        assert_eq!(hits.len(), 2);
        let hit = exact_candidate("Moon", Some("2009"), Some("movie"), &hits).unwrap();
        assert_eq!(hit.id, "17");
        assert!(hit.image.ends_with("moon.jpg"));
        assert!(exact_candidate("Moon", None, None, &hits).is_none());
        assert!(exact_candidate("Moon", Some("2009"), Some("tv"), &hits).is_none());
    }
}
