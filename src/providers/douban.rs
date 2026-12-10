//! Douban subject suggestions and details for movies and series.
use super::norm;
use crate::{
    ApiEndpoint, CandidateHit, Error, ExternalIds, MediaKind, MediaMetadata, MetadataProvider,
    Person, Query, Result, endpoint::legacy_request,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

const SUGGESTIONS: &str = "https://movie.douban.com/j/subject_suggest";
const DETAILS: &str = "https://m.douban.com/rexxar/api/v2";
const IMDB_LOOKUP: &str = "https://frodo.douban.com/api/v2/movie/imdb";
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
    crate::model::valid_douban_id(id)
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
    suggestion_endpoint: Option<ApiEndpoint>,
    details_endpoint: Option<ApiEndpoint>,
    imdb_endpoint: Option<ApiEndpoint>,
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
            suggestion_endpoint: None,
            details_endpoint: None,
            imdb_endpoint: None,
            user_agent: None,
        }
    }

    /// Set the exact suggestion URL and the replacement details base, including its API path.
    ///
    /// URLs on other origins use an independent client without provider credentials.
    #[must_use]
    pub fn endpoints(mut self, suggestions: &str, details: &str) -> Self {
        self.suggestions_url = suggestions.into();
        self.details_url = details.trim_end_matches('/').into();
        self.suggestion_endpoint = None;
        self.details_endpoint = None;
        self
    }

    /// Apply one custom destination to both Douban APIs.
    #[must_use]
    pub fn with_endpoint(self, endpoint: ApiEndpoint) -> Self {
        self.with_endpoints(endpoint.clone(), endpoint)
    }

    /// Configure separate destinations for suggestions and subject details.
    #[must_use]
    pub fn with_endpoints(mut self, suggestions: ApiEndpoint, details: ApiEndpoint) -> Self {
        self.suggestion_endpoint = Some(suggestions);
        self.details_endpoint = Some(details);
        self
    }

    /// Enable IMDb-to-Douban lookup through a caller-configured API endpoint.
    ///
    /// The destination must implement the Douban IMDb lookup route, including any required
    /// authentication. The response must include a numeric Douban `id`. `type` is checked
    /// when supplied. Without this configuration the client uses Douban IDs and title search.
    #[must_use]
    pub fn with_imdb_endpoint(mut self, endpoint: ApiEndpoint) -> Self {
        self.imdb_endpoint = Some(endpoint);
        self
    }

    async fn lookup_imdb(
        &self,
        imdb: &str,
        kind: &str,
        endpoint: &ApiEndpoint,
    ) -> Result<Option<String>> {
        if !crate::model::valid_imdb_id(imdb) {
            return Err(Error::InvalidQuery("invalid IMDb ID".into()));
        }
        let logical =
            reqwest::Url::parse(&format!("{IMDB_LOOKUP}/{imdb}")).expect("valid IMDb lookup URL");
        let result: Option<Value> = self
            .get(logical, "", Some(endpoint), "https://m.douban.com/")
            .await?;
        Ok(result.and_then(|data| {
            let id = text(&data["id"], 17);
            (valid_id(&id) && data["type"].as_str().is_none_or(|found| found == kind)).then_some(id)
        }))
    }

    /// Fetch Douban title suggestions for manual review using the configured transport.
    ///
    /// # Errors
    /// Returns an error when Douban rejects the request or returns malformed suggestions.
    pub async fn suggest(&self, title: &str) -> Result<Vec<Candidate>> {
        if title.trim().is_empty() {
            return Ok(Vec::new());
        }
        let raw: Option<Value> = self
            .get(
                suggestion_url(title),
                &self.suggestions_url,
                self.suggestion_endpoint.as_ref(),
                "https://movie.douban.com/",
            )
            .await?;
        raw.as_ref()
            .map(suggestions)
            .transpose()
            .map(Option::unwrap_or_default)
    }

    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        logical: reqwest::Url,
        configured: &str,
        endpoint: Option<&ApiEndpoint>,
        referer: &str,
    ) -> Result<Option<T>> {
        let method = reqwest::Method::GET;
        let mut request = match endpoint {
            Some(endpoint) => endpoint.request(method, &logical)?,
            None => legacy_request(&self.http, method, &logical, configured)?.0,
        }
        .header(reqwest::header::REFERER, referer);
        if let Some(user_agent) = self.user_agent {
            request = request.header(reqwest::header::USER_AGENT, user_agent);
        }
        super::json(request).await
    }
}

#[derive(Deserialize)]
struct Details {
    id: Option<Value>,
    title: Option<String>,
    original_title: Option<String>,
    imdb_id: Option<String>,
    year: Option<Value>,
    pubdate: Option<Vec<String>>,
    durations: Option<Vec<String>>,
    actors: Option<Vec<Credit>>,
    directors: Option<Vec<Credit>>,
    cover_url: Option<String>,
    intro: Option<String>,
    genres: Option<Vec<String>>,
    countries: Option<Vec<String>>,
    pic: Option<Art>,
    rating: Option<Rating>,
}

#[derive(Deserialize)]
struct Credit {
    name: Option<String>,
    role: Option<String>,
    avatar: Option<Art>,
}

impl Credit {
    fn person(self) -> Option<Person> {
        let name = nonempty(self.name)?;
        Some(Person {
            name,
            role: nonempty(self.role),
            photo: self.avatar.and_then(Art::image),
        })
    }
}

fn nonempty(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

#[derive(Deserialize)]
struct Art {
    large: Option<String>,
    normal: Option<String>,
}
impl Art {
    fn image(self) -> Option<String> {
        nonempty(self.large).or_else(|| nonempty(self.normal))
    }
}

fn release_date(value: &str) -> Option<&str> {
    let day = value.trim().get(..10)?;
    let (year, rest) = day.split_once('-')?;
    let (month, day_of_month) = rest.split_once('-')?;
    let valid = year.len() == 4
        && year.bytes().all(|byte| byte.is_ascii_digit())
        && month.len() == 2
        && month
            .parse::<u8>()
            .is_ok_and(|value| (1..=12).contains(&value))
        && day_of_month.len() == 2
        && day_of_month
            .parse::<u8>()
            .is_ok_and(|value| (1..=31).contains(&value));
    valid.then_some(day)
}

fn runtime(value: &str) -> Option<u32> {
    let value = value.trim();
    let suffix = value.trim_start_matches(|character: char| character.is_ascii_digit());
    if !suffix.is_empty()
        && !suffix.trim_start().starts_with('分')
        && !suffix.trim_start().starts_with("min")
    {
        return None;
    }
    value[..value.len() - suffix.len()]
        .parse()
        .ok()
        .filter(|&minutes| minutes > 0)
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

    async fn candidates(&self, query: &Query) -> Result<Vec<CandidateHit>> {
        let kind = if query.kind == MediaKind::Movie {
            "movie"
        } else {
            "tv"
        };
        Ok(self
            .suggest(&query.title)
            .await?
            .into_iter()
            .filter(|entry| entry.kind == kind)
            .map(|entry| CandidateHit {
                provider: self.name(),
                id: entry.id,
                title: entry.title,
                alternate_title: nonempty(Some(entry.alias)),
                kind: query.kind,
                year: entry.year.parse().ok(),
                poster: nonempty(Some(entry.image)),
            })
            .collect())
    }

    #[cfg(feature = "linked-ids")]
    fn accepts_linked_ids(&self, ids: &ExternalIds) -> bool {
        ids.douban.is_some() || (self.imdb_endpoint.is_some() && ids.imdb.is_some())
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
        let mut matched_imdb = None;
        let mapped_id = match (&query.ids.douban, &query.ids.imdb, &self.imdb_endpoint) {
            (Some(id), _, _) if valid_id(id) => Some(id.clone()),
            (Some(_), _, _) => return Err(Error::InvalidQuery("invalid Douban subject ID".into())),
            (None, Some(imdb), Some(endpoint)) => {
                let id = self.lookup_imdb(imdb, kind, endpoint).await?;
                if id.is_some() {
                    matched_imdb = Some(imdb.clone());
                }
                id
            }
            _ => None,
        };
        let id = match mapped_id {
            Some(id) => id,
            None if query.title.trim().is_empty() => return Ok(None),
            None => {
                let hits = self.suggest(&query.title).await?;
                let year = query.year.map(|year| year.to_string());
                let Some(hit) = exact_candidate(&query.title, year.as_deref(), Some(kind), &hits)
                else {
                    return Ok(None);
                };
                hit.id.clone()
            }
        };
        let logical = reqwest::Url::parse(&format!("{DETAILS}/{kind}/{id}"))
            .expect("valid details API path with a numeric subject ID");
        let url = format!("{}/{kind}/{id}", self.details_url);
        let Some(details) = self
            .get::<Details>(
                logical,
                &url,
                self.details_endpoint.as_ref(),
                "https://m.douban.com/",
            )
            .await?
        else {
            return Ok(None);
        };
        let title =
            nonempty(details.title).ok_or(Error::InvalidResponse("Douban subject has no title"))?;
        if details.id.is_some_and(|value| text(&value, 17) != id) {
            return Err(Error::InvalidResponse(
                "Douban subject ID did not match the request",
            ));
        }
        let date = details
            .pubdate
            .unwrap_or_default()
            .iter()
            .find_map(|date| release_date(date).map(str::to_owned));
        let year = details
            .year
            .and_then(|year| text(&year, 8).parse().ok())
            .or_else(|| {
                date.as_deref()
                    .and_then(|value| value.get(..4)?.parse().ok())
            });
        Ok(Some(MediaMetadata {
            kind: query.kind,
            title,
            original_title: nonempty(details.original_title).unwrap_or_default(),
            year,
            release_date: date,
            runtime_minutes: details
                .durations
                .unwrap_or_default()
                .iter()
                .find_map(|duration| runtime(duration)),
            overview: nonempty(details.intro).unwrap_or_default(),
            genres: details.genres.unwrap_or_default(),
            countries: details.countries.unwrap_or_default(),
            directors: details
                .directors
                .unwrap_or_default()
                .into_iter()
                .filter_map(|credit| nonempty(credit.name))
                .collect(),
            cast: details
                .actors
                .unwrap_or_default()
                .into_iter()
                .filter_map(Credit::person)
                .collect(),
            poster: details
                .pic
                .and_then(Art::image)
                .or_else(|| nonempty(details.cover_url)),
            rating: details
                .rating
                .as_ref()
                .and_then(|rating| rating.value)
                .filter(|score| (0.0..=10.0).contains(score)),
            votes: details.rating.and_then(|rating| rating.count),
            ids: ExternalIds {
                douban: Some(id),
                imdb: details
                    .imdb_id
                    .filter(|id| crate::model::valid_imdb_id(id))
                    .or(matched_imdb),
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
