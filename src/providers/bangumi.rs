//! Bangumi（番组计划）API v0，动漫中文信息最好的来源之一。
//! 注意：Bangumi 要求自定义 User-Agent；返回字段随 API 版本可能有出入，字段都按可选处理。
use super::norm;
use crate::{
    ApiEndpoint, CandidateHit, Error, ExternalIds, MediaKind, MediaMetadata, MetadataProvider,
    Query, Result, endpoint::legacy_request,
};
use async_trait::async_trait;
use serde::Deserialize;

const API: &str = "https://api.bgm.tv";

/// Metadata provider for Bangumi animation titles.
#[derive(Clone)]
pub struct Bangumi {
    http: reqwest::Client,
    base: String,
    endpoint: Option<ApiEndpoint>,
    user_agent: String,
}

impl std::fmt::Debug for Bangumi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bangumi").finish_non_exhaustive()
    }
}

impl Bangumi {
    /// `user_agent` 建议写成 "作者/项目 (主页)"，例如 `lib-x/mediascrape (https://github.com/lib-x)`
    pub fn new(user_agent: impl Into<String>) -> Self {
        Self::with_client(reqwest::Client::new(), user_agent)
    }

    /// Supply a client with the transport configuration used by the caller.
    pub fn with_client(http: reqwest::Client, user_agent: impl Into<String>) -> Self {
        Self {
            http,
            base: API.into(),
            endpoint: None,
            user_agent: user_agent.into(),
        }
    }

    /// Point requests to a compatible API base URL.
    ///
    /// On another origin, requests use an independent client without provider credentials.
    #[must_use]
    pub fn base_url(mut self, base: impl Into<String>) -> Self {
        self.base = base.into().trim_end_matches('/').into();
        self.endpoint = None;
        self
    }

    /// Apply a custom destination to Bangumi API requests.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: ApiEndpoint) -> Self {
        self.endpoint = Some(endpoint);
        self
    }

    fn request(&self, method: reqwest::Method, path: &str) -> Result<reqwest::RequestBuilder> {
        let logical = reqwest::Url::parse(&format!("{API}{path}")).expect("valid Bangumi API path");
        let request = match &self.endpoint {
            Some(endpoint) => endpoint.request(method, &logical)?,
            None => {
                legacy_request(
                    &self.http,
                    method,
                    &logical,
                    &format!("{}{path}", self.base),
                )?
                .0
            }
        };
        Ok(request.header(reqwest::header::USER_AGENT, &self.user_agent))
    }

    async fn search_titles(&self, q: &Query) -> Result<Vec<Subject>> {
        if q.title.trim().is_empty() {
            return Ok(Vec::new());
        }
        let body = serde_json::json!({ "keyword": q.title, "filter": { "type": [2] } });
        let request = self
            .request(reqwest::Method::POST, "/v0/search/subjects")?
            .json(&body);
        Ok(super::json::<SearchResp>(request)
            .await?
            .map_or_else(Vec::new, |response| response.data))
    }

    async fn subject(&self, q: &Query) -> Result<Option<Subject>> {
        if let Some(id) = q.ids.bangumi {
            if id == 0 {
                return Err(Error::InvalidQuery("invalid Bangumi subject ID".into()));
            }
            return super::json(self.request(reqwest::Method::GET, &format!("/v0/subjects/{id}"))?)
                .await;
        }
        let title = norm(&q.title);
        if title.is_empty() {
            return Ok(None);
        }
        let mut matches = self.search_titles(q).await?.into_iter().filter(|s| {
            let title_matches = norm(&s.name) == title
                || s.name_cn.as_deref().is_some_and(|name| norm(name) == title);
            title_matches
                && q.year
                    .is_none_or(|year| Some(year) == year_of(s.date.as_deref()))
        });
        Ok(matches
            .next()
            .filter(|first| matches.all(|hit| first.id == hit.id)))
    }
}

#[async_trait]
impl MetadataProvider for Bangumi {
    fn name(&self) -> &'static str {
        "bangumi"
    }

    fn supports(&self, kind: MediaKind) -> bool {
        matches!(kind, MediaKind::Movie | MediaKind::Series)
    }

    async fn candidates(&self, query: &Query) -> Result<Vec<CandidateHit>> {
        Ok(self
            .search_titles(query)
            .await?
            .into_iter()
            .map(|subject| CandidateHit {
                provider: self.name(),
                id: subject.id.to_string(),
                kind: query.kind,
                title: subject
                    .name_cn
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| subject.name.clone()),
                alternate_title: Some(subject.name),
                year: year_of(subject.date.as_deref()),
                poster: subject
                    .image
                    .or_else(|| subject.images.and_then(Images::poster)),
            })
            .collect())
    }

    #[cfg(feature = "linked-ids")]
    fn accepts_linked_ids(&self, ids: &ExternalIds) -> bool {
        ids.bangumi.is_some()
    }

    async fn fetch(&self, q: &Query) -> Result<Option<MediaMetadata>> {
        if !self.supports(q.kind) {
            return Ok(None);
        }
        let Some(s) = self.subject(q).await? else {
            return Ok(None);
        };
        let title = s
            .name_cn
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| s.name.clone());
        let score = s
            .score
            .or(s.rating.as_ref().and_then(|r| r.score))
            .filter(|v| *v > 0.0);
        let votes = s.rating.and_then(|r| r.total);
        let poster = s
            .image
            .filter(|url| !url.is_empty())
            .or_else(|| s.images.and_then(Images::poster));
        let date = s.date.filter(|d| !d.is_empty());

        Ok(Some(MediaMetadata {
            kind: q.kind,
            title,
            original_title: s.name,
            overview: s.summary.unwrap_or_default(),
            year: year_of(date.as_deref()),
            release_date: date,
            rating: score,
            votes,
            poster,
            ids: ExternalIds {
                bangumi: Some(s.id),
                ..Default::default()
            },
            ..Default::default()
        }))
    }
}

fn year_of(d: Option<&str>) -> Option<u16> {
    d.and_then(|d| d.get(0..4)).and_then(|y| y.parse().ok())
}

#[derive(Deserialize)]
struct SearchResp {
    #[serde(default)]
    data: Vec<Subject>,
}

#[derive(Deserialize)]
struct Subject {
    id: u64,
    name: String,
    name_cn: Option<String>,
    summary: Option<String>,
    date: Option<String>,
    image: Option<String>,
    images: Option<Images>,
    score: Option<f32>,
    rating: Option<Rating>,
}

#[derive(Deserialize)]
struct Images {
    large: Option<String>,
    common: Option<String>,
}

impl Images {
    fn poster(self) -> Option<String> {
        self.large
            .filter(|url| !url.is_empty())
            .or_else(|| self.common.filter(|url| !url.is_empty()))
    }
}

#[derive(Deserialize)]
struct Rating {
    score: Option<f32>,
    total: Option<u32>,
}
