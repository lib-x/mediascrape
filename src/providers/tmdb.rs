//! TMDB v3 REST。认证使用 “API Read Access Token (v4)” 作为 Bearer。
use crate::{
    Error, ExternalIds, MediaKind, MediaMetadata, MetadataProvider, Person, Query, Result,
};
use async_trait::async_trait;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::fmt;

/// Metadata provider for TMDB movies, series and individual episodes.
#[derive(Clone)]
pub struct Tmdb {
    http: reqwest::Client,
    token: String,
    base: String,
    image_base: String,
}

impl fmt::Debug for Tmdb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tmdb").finish_non_exhaustive()
    }
}

impl Tmdb {
    /// Authenticate using a TMDB API Read Access Token.
    pub fn new(token: impl Into<String>) -> Self {
        Self::with_client(reqwest::Client::new(), token)
    }

    /// Use the supplied HTTP client for authenticated requests.
    pub fn with_client(http: reqwest::Client, token: impl Into<String>) -> Self {
        Self {
            http,
            token: token.into(),
            base: "https://api.themoviedb.org/3".into(),
            image_base: "https://image.tmdb.org/t/p".into(),
        }
    }

    /// 自建反代 / 测试时替换。
    pub fn base_url(mut self, base: impl Into<String>) -> Self {
        self.base = base.into().trim_end_matches('/').into();
        self
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        params: &[(&str, String)],
    ) -> Result<Option<T>> {
        super::json(
            self.http
                .get(format!("{}{path}", self.base))
                .bearer_auth(&self.token)
                .query(params),
        )
        .await
    }

    async fn resolve_id(
        &self,
        q: &Query,
        endpoint: &str,
        year_key: &'static str,
    ) -> Result<Option<u64>> {
        if let Some(id) = q.ids.tmdb {
            return if id == 0 {
                Err(Error::InvalidQuery("invalid TMDB ID".into()))
            } else {
                Ok(Some(id))
            };
        }
        if let Some(id) = q.ids.imdb.as_ref() {
            if !id.strip_prefix("tt").is_some_and(|suffix| {
                (5..=16).contains(&suffix.len()) && suffix.bytes().all(|byte| byte.is_ascii_digit())
            }) {
                return Err(Error::InvalidQuery("invalid IMDb ID".into()));
            }
            let found: Option<FindResp> = self
                .get(
                    &format!("/find/{id}"),
                    &[
                        ("external_source", "imdb_id".into()),
                        ("language", q.language.clone()),
                    ],
                )
                .await?;
            return Ok(found.and_then(|result| {
                let hits = if q.kind == MediaKind::Movie {
                    result.movie_results
                } else {
                    result.tv_results
                };
                single_id(hits.into_iter())
            }));
        }
        let normalized = super::norm(&q.title);
        if normalized.is_empty() {
            return Ok(None);
        }
        let mut params = vec![("query", q.title.clone()), ("language", q.language.clone())];
        if let Some(year) = q.year {
            params.push((year_key, year.to_string()));
        }
        let Some(found) = self.get::<SearchResp>(endpoint, &params).await? else {
            return Ok(None);
        };
        let hits = found.results.into_iter().filter(|hit| {
            let title_matches = [hit.title.as_deref(), hit.original_title.as_deref()]
                .into_iter()
                .flatten()
                .any(|title| super::norm(title) == normalized);
            title_matches && q.year.is_none_or(|year| Some(year) == year_of(&hit.date))
        });
        Ok(single_id(hits))
    }

    fn img(&self, size: &str, path: Option<String>) -> Option<String> {
        path.filter(|p| !p.is_empty())
            .map(|p| format!("{}/{}{}", self.image_base, size, p))
    }

    async fn movie(&self, q: &Query) -> Result<Option<MediaMetadata>> {
        let Some(id) = self.resolve_id(q, "/search/movie", "year").await? else {
            return Ok(None);
        };
        let Some(d) = self
            .get::<Details>(
                &format!("/movie/{id}"),
                &[
                    ("language", q.language.clone()),
                    ("append_to_response", "credits".into()),
                ],
            )
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(self.to_meta(d, MediaKind::Movie)))
    }

    async fn series(&self, q: &Query) -> Result<Option<MediaMetadata>> {
        let Some(id) = self
            .resolve_id(q, "/search/tv", "first_air_date_year")
            .await?
        else {
            return Ok(None);
        };
        let Some(d) = self
            .get::<Details>(
                &format!("/tv/{id}"),
                &[
                    ("language", q.language.clone()),
                    ("append_to_response", "credits,external_ids".into()),
                ],
            )
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(self.to_meta(d, MediaKind::Series)))
    }

    async fn episode(&self, q: &Query) -> Result<Option<MediaMetadata>> {
        let (Some(s), Some(e)) = (q.season, q.episode) else {
            return Err(Error::InvalidQuery(
                "episode query needs season and episode".into(),
            ));
        };
        let Some(id) = self
            .resolve_id(q, "/search/tv", "first_air_date_year")
            .await?
        else {
            return Ok(None);
        };
        let lang = ("language", q.language.clone());
        let Some(series) = self
            .get::<Details>(
                &format!("/tv/{id}"),
                &[lang.clone(), ("append_to_response", "external_ids".into())],
            )
            .await?
        else {
            return Ok(None);
        };
        let Some(ep) = self
            .get::<EpisodeDetails>(&format!("/tv/{id}/season/{s}/episode/{e}"), &[lang])
            .await?
        else {
            return Ok(None);
        };
        let ext = series.external_ids.unwrap_or_default();
        Ok(Some(MediaMetadata {
            kind: MediaKind::Episode,
            title: ep.name.unwrap_or_default(),
            series_title: series.title,
            overview: ep.overview.unwrap_or_default(),
            year: year_of(&ep.air_date),
            release_date: ep.air_date.filter(|d| !d.is_empty()),
            runtime_minutes: ep.runtime.filter(|r| *r > 0),
            rating: ep.vote_average.filter(|r| *r > 0.0),
            votes: ep.vote_count,
            poster: self.img("w500", series.poster_path),
            backdrop: self.img("original", ep.still_path),
            season: Some(s),
            episode: Some(e),
            ids: ExternalIds {
                tmdb: Some(id),
                imdb: ext.imdb_id,
                tvdb: ext.tvdb_id,
                ..Default::default()
            },
            ..Default::default()
        }))
    }

    fn to_meta(&self, d: Details, kind: MediaKind) -> MediaMetadata {
        let date = d
            .release_date
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| d.first_air_date.clone().filter(|s| !s.is_empty()));
        let credits = d.credits.unwrap_or_default();
        let ext = d.external_ids.unwrap_or_default();
        let countries: Vec<String> = if d.production_countries.is_empty() {
            d.origin_country
        } else {
            d.production_countries.into_iter().map(|c| c.name).collect()
        };
        MediaMetadata {
            kind,
            title: d.title.unwrap_or_default(),
            original_title: d.original_title.unwrap_or_default(),
            overview: d.overview.unwrap_or_default(),
            tagline: d.tagline.unwrap_or_default(),
            year: year_of(&date),
            release_date: date,
            runtime_minutes: d
                .runtime
                .or_else(|| d.episode_run_time.as_ref().and_then(|v| v.first().copied()))
                .filter(|r| *r > 0),
            rating: d.vote_average.filter(|r| *r > 0.0),
            votes: d.vote_count,
            genres: d.genres.into_iter().map(|g| g.name).collect(),
            studios: d.production_companies.into_iter().map(|c| c.name).collect(),
            countries,
            directors: credits
                .crew
                .iter()
                .filter(|c| c.job.as_deref() == Some("Director"))
                .map(|c| c.name.clone())
                .collect(),
            cast: credits
                .cast
                .into_iter()
                .take(20)
                .map(|c| Person {
                    name: c.name,
                    role: c.character.filter(|s| !s.is_empty()),
                    photo: self.img("w185", c.profile_path),
                })
                .collect(),
            poster: self.img("w500", d.poster_path),
            backdrop: self.img("original", d.backdrop_path),
            ids: ExternalIds {
                tmdb: Some(d.id),
                imdb: d.imdb_id.or(ext.imdb_id),
                tvdb: ext.tvdb_id,
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

#[async_trait]
impl MetadataProvider for Tmdb {
    fn name(&self) -> &'static str {
        "tmdb"
    }
    fn supports(&self, _kind: MediaKind) -> bool {
        true
    }
    async fn fetch(&self, q: &Query) -> Result<Option<MediaMetadata>> {
        match q.kind {
            MediaKind::Movie => self.movie(q).await,
            MediaKind::Series => self.series(q).await,
            MediaKind::Episode => self.episode(q).await,
        }
    }
}

fn year_of(date: &Option<String>) -> Option<u16> {
    date.as_deref()
        .and_then(|d| d.get(0..4))
        .and_then(|y| y.parse().ok())
}

#[derive(Deserialize)]
struct SearchResp {
    results: Vec<Hit>,
}
#[derive(Deserialize)]
struct Hit {
    id: u64,
    #[serde(alias = "name")]
    title: Option<String>,
    #[serde(alias = "original_name")]
    original_title: Option<String>,
    #[serde(alias = "release_date", alias = "first_air_date")]
    date: Option<String>,
}

#[derive(Deserialize)]
struct FindResp {
    #[serde(default)]
    movie_results: Vec<Hit>,
    #[serde(default)]
    tv_results: Vec<Hit>,
}

fn single_id(hits: impl Iterator<Item = Hit>) -> Option<u64> {
    let mut ids = hits.map(|hit| hit.id).filter(|&id| id > 0);
    let first = ids.next()?;
    ids.all(|id| id == first).then_some(first)
}

#[derive(Deserialize, Default)]
struct Named {
    #[serde(default)]
    name: String,
}

// 电影与剧集字段名不同，用 alias 合并到同一个结构。
#[derive(Deserialize, Default)]
struct Details {
    id: u64,
    #[serde(alias = "name")]
    title: Option<String>,
    #[serde(alias = "original_name")]
    original_title: Option<String>,
    overview: Option<String>,
    tagline: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    runtime: Option<u32>,
    episode_run_time: Option<Vec<u32>>,
    vote_average: Option<f32>,
    vote_count: Option<u32>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    imdb_id: Option<String>,
    #[serde(default)]
    genres: Vec<Named>,
    #[serde(default)]
    production_companies: Vec<Named>,
    #[serde(default)]
    production_countries: Vec<Named>,
    #[serde(default)]
    origin_country: Vec<String>,
    credits: Option<Credits>,
    external_ids: Option<ExtIds>,
}

#[derive(Deserialize, Default)]
struct Credits {
    #[serde(default)]
    cast: Vec<Cast>,
    #[serde(default)]
    crew: Vec<Crew>,
}
#[derive(Deserialize)]
struct Cast {
    name: String,
    character: Option<String>,
    profile_path: Option<String>,
}
#[derive(Deserialize)]
struct Crew {
    name: String,
    job: Option<String>,
}
#[derive(Deserialize, Default)]
struct ExtIds {
    imdb_id: Option<String>,
    tvdb_id: Option<u64>,
}

#[derive(Deserialize)]
struct EpisodeDetails {
    name: Option<String>,
    overview: Option<String>,
    air_date: Option<String>,
    runtime: Option<u32>,
    vote_average: Option<f32>,
    vote_count: Option<u32>,
    still_path: Option<String>,
}
