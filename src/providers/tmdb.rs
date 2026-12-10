//! TMDB v3 REST。认证使用 “API Read Access Token (v4)” 作为 Bearer。
use crate::{
    ApiEndpoint, CandidateHit, Error, ExternalIds, MediaKind, MediaMetadata, MetadataProvider,
    Person, Query, Result, endpoint::legacy_request,
};
use async_trait::async_trait;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::fmt;

const API: &str = "https://api.themoviedb.org/3";

/// Metadata provider for TMDB movies, series and individual episodes.
#[derive(Clone)]
pub struct Tmdb {
    http: reqwest::Client,
    token: String,
    base: String,
    endpoint: Option<ApiEndpoint>,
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
            base: API.into(),
            endpoint: None,
            image_base: "https://image.tmdb.org/t/p".into(),
        }
    }

    /// Set an exact replacement for the TMDB API base, including its version path.
    ///
    /// URLs on other origins do not receive the TMDB token or the provider client’s headers.
    /// Use [`Self::with_endpoint`] to configure a destination with its own client.
    #[must_use]
    pub fn base_url(mut self, base: impl Into<String>) -> Self {
        self.base = base.into().trim_end_matches('/').into();
        self.endpoint = None;
        self
    }

    /// Apply a custom destination to TMDB API requests. The TMDB token is withheld.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: ApiEndpoint) -> Self {
        self.endpoint = Some(endpoint);
        self
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        params: &[(&str, String)],
    ) -> Result<Option<T>> {
        let mut logical =
            reqwest::Url::parse(&format!("{API}{path}")).expect("valid TMDB API path");
        logical.query_pairs_mut().extend_pairs(params);
        let method = reqwest::Method::GET;
        let request = match &self.endpoint {
            Some(endpoint) => endpoint.request(method, &logical)?,
            None => {
                let (request, official) = legacy_request(
                    &self.http,
                    method,
                    &logical,
                    &format!("{}{path}", self.base),
                )?;
                if official {
                    request.bearer_auth(&self.token)
                } else {
                    request
                }
            }
        };
        super::json(request).await
    }

    async fn search_titles(&self, q: &Query) -> Result<Vec<Hit>> {
        if q.title.trim().is_empty() {
            return Ok(Vec::new());
        }
        let (endpoint, year_key) = if q.kind == MediaKind::Movie {
            ("/search/movie", "year")
        } else {
            ("/search/tv", "first_air_date_year")
        };
        let mut params = vec![("query", q.title.clone()), ("language", q.language.clone())];
        if let Some(year) = q.year {
            params.push((year_key, year.to_string()));
        }
        Ok(self
            .get::<SearchResp>(endpoint, &params)
            .await?
            .map_or_else(Vec::new, |response| response.results))
    }

    async fn resolve_id(&self, q: &Query) -> Result<Option<u64>> {
        if let Some(id) = q.ids.tmdb {
            return if id == 0 {
                Err(Error::InvalidQuery("invalid TMDB ID".into()))
            } else {
                Ok(Some(id))
            };
        }
        if let Some(id) = q.ids.imdb.as_ref() {
            if !crate::model::valid_imdb_id(id) {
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
            return Ok(found.and_then(|result| match q.kind {
                MediaKind::Movie => single_id(result.movie_results.into_iter().map(|hit| hit.id)),
                MediaKind::Series => single_id(result.tv_results.into_iter().map(|hit| hit.id)),
                MediaKind::Episode if result.tv_episode_results.is_empty() => {
                    single_id(result.tv_results.into_iter().map(|hit| hit.id))
                }
                MediaKind::Episode => single_id(
                    result
                        .tv_episode_results
                        .into_iter()
                        .filter(|hit| {
                            Some(hit.season_number) == q.season
                                && Some(hit.episode_number) == q.episode
                        })
                        .map(|hit| hit.show_id),
                ),
            }));
        }
        let normalized = super::norm(&q.title);
        if normalized.is_empty() {
            return Ok(None);
        }
        let hits = self.search_titles(q).await?.into_iter().filter(|hit| {
            let title_matches = [hit.title.as_deref(), hit.original_title.as_deref()]
                .into_iter()
                .flatten()
                .any(|title| super::norm(title) == normalized);
            title_matches && q.year.is_none_or(|year| Some(year) == year_of(&hit.date))
        });
        Ok(single_id(hits.map(|hit| hit.id)))
    }

    fn img(&self, size: &str, path: Option<String>) -> Option<String> {
        path.filter(|p| !p.is_empty())
            .map(|p| format!("{}/{}{}", self.image_base, size, p))
    }

    async fn movie(&self, q: &Query) -> Result<Option<MediaMetadata>> {
        let Some(id) = self.resolve_id(q).await? else {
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
        Ok(Some(self.to_meta(d, MediaKind::Movie, id)?))
    }

    async fn series(&self, q: &Query) -> Result<Option<MediaMetadata>> {
        let Some(id) = self.resolve_id(q).await? else {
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
        Ok(Some(self.to_meta(d, MediaKind::Series, id)?))
    }

    async fn episode(&self, q: &Query) -> Result<Option<MediaMetadata>> {
        let (Some(s), Some(e)) = (q.season, q.episode) else {
            return Err(Error::InvalidQuery(
                "episode query needs season and episode".into(),
            ));
        };
        let Some(id) = self.resolve_id(q).await? else {
            return Ok(None);
        };
        let series_path = format!("/tv/{id}");
        let episode_path = format!("/tv/{id}/season/{s}/episode/{e}");
        let series_params = [("language", q.language.clone())];
        let episode_params = [
            ("language", q.language.clone()),
            ("append_to_response", "external_ids".into()),
        ];
        let (series, episode) = futures::try_join!(
            self.get::<Details>(&series_path, &series_params),
            self.get::<EpisodeDetails>(&episode_path, &episode_params),
        )?;
        let (Some(series), Some(ep)) = (series, episode) else {
            return Ok(None);
        };
        if series.id != id
            || ep.id == 0
            || ep.season_number.is_some_and(|number| number != s)
            || ep.episode_number.is_some_and(|number| number != e)
        {
            return Err(Error::InvalidResponse(
                "TMDB response did not match the requested episode",
            ));
        }
        let ext = ep.external_ids.unwrap_or_default();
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
            directors: directors(ep.crew),
            cast: self.cast(ep.guest_stars),
            season: Some(s),
            episode: Some(e),
            ids: ExternalIds {
                tmdb: Some(ep.id),
                imdb: ext.imdb_id,
                tvdb: ext.tvdb_id,
                ..Default::default()
            },
            ..Default::default()
        }))
    }

    fn cast(&self, credits: Vec<Cast>) -> Vec<Person> {
        credits
            .into_iter()
            .filter(|person| !person.name.trim().is_empty())
            .take(20)
            .map(|person| Person {
                name: person.name,
                role: person.character.filter(|role| !role.is_empty()),
                photo: self.img("w185", person.profile_path),
            })
            .collect()
    }

    fn to_meta(&self, d: Details, kind: MediaKind, id: u64) -> Result<MediaMetadata> {
        if d.id != id {
            return Err(Error::InvalidResponse(
                "TMDB subject ID did not match the request",
            ));
        }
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
        Ok(MediaMetadata {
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
            directors: directors(credits.crew),
            cast: self.cast(credits.cast),
            poster: self.img("w500", d.poster_path),
            backdrop: self.img("original", d.backdrop_path),
            ids: ExternalIds {
                tmdb: Some(d.id),
                imdb: d.imdb_id.or(ext.imdb_id),
                tvdb: ext.tvdb_id,
                ..Default::default()
            },
            ..Default::default()
        })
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
    async fn candidates(&self, query: &Query) -> Result<Vec<CandidateHit>> {
        let kind = if query.kind == MediaKind::Movie {
            MediaKind::Movie
        } else {
            MediaKind::Series
        };
        Ok(self
            .search_titles(query)
            .await?
            .into_iter()
            .filter_map(|hit| {
                let title = hit.title.or_else(|| hit.original_title.clone())?;
                Some(CandidateHit {
                    provider: self.name(),
                    id: hit.id.to_string(),
                    kind,
                    title,
                    alternate_title: hit.original_title,
                    year: year_of(&hit.date),
                    poster: self.img("w342", hit.poster_path),
                })
            })
            .collect())
    }

    #[cfg(feature = "linked-ids")]
    fn accepts_linked_ids(&self, ids: &ExternalIds) -> bool {
        ids.tmdb.is_some() || ids.imdb.is_some()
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
    poster_path: Option<String>,
}

#[derive(Deserialize)]
struct FindResp {
    #[serde(default)]
    movie_results: Vec<Hit>,
    #[serde(default)]
    tv_results: Vec<Hit>,
    #[serde(default)]
    tv_episode_results: Vec<EpisodeHit>,
}

#[derive(Deserialize)]
struct EpisodeHit {
    show_id: u64,
    season_number: u32,
    episode_number: u32,
}

fn single_id(ids: impl Iterator<Item = u64>) -> Option<u64> {
    let mut ids = ids.filter(|&id| id > 0);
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
fn directors(crew: Vec<Crew>) -> Vec<String> {
    crew.into_iter()
        .filter(|person| {
            person.job.as_deref() == Some("Director") && !person.name.trim().is_empty()
        })
        .map(|person| person.name)
        .collect()
}

#[derive(Deserialize, Default)]
struct ExtIds {
    imdb_id: Option<String>,
    tvdb_id: Option<u64>,
}

#[derive(Deserialize)]
struct EpisodeDetails {
    id: u64,
    season_number: Option<u32>,
    episode_number: Option<u32>,
    external_ids: Option<ExtIds>,
    #[serde(default)]
    crew: Vec<Crew>,
    #[serde(default)]
    guest_stars: Vec<Cast>,
    name: Option<String>,
    overview: Option<String>,
    air_date: Option<String>,
    runtime: Option<u32>,
    vote_average: Option<f32>,
    vote_count: Option<u32>,
    still_path: Option<String>,
}
