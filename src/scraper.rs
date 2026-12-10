//! Concurrent provider lookup and result collection.
use crate::merge::{Field, FieldPolicy, merge};
#[cfg(feature = "filename")]
use crate::parse::{FilenameParser, SimpleParser};
#[cfg(feature = "request-policy")]
use crate::policy::Policies;
#[cfg(feature = "request-policy")]
use crate::{CachePolicy, RequestLimits};
use crate::{CandidateHit, Error, MediaMetadata, MetadataProvider, Query, Result};
#[cfg(feature = "linked-ids")]
use crate::{ExternalIds, MediaKind, model};
use std::collections::HashSet;
use std::fmt;
use std::time::Duration;

/// 一次刮削的结果。`errors` 记录了哪些源失败了，方便判断是“没找到”还是“源挂了”。
#[derive(Debug, Default)]
pub struct ScrapeReport {
    /// Metadata assembled from all the successful providers, if any.
    pub metadata: Option<MediaMetadata>,
    /// Provider-specific failures in registration order.
    pub errors: Vec<(&'static str, Error)>,
}

/// Candidate lists and failures from a concurrent title search.
#[derive(Debug, Default)]
pub struct CandidateReport {
    /// Unique `(provider, ID)` hits in provider registration and response order.
    pub candidates: Vec<CandidateHit>,
    /// Provider-specific failures in registration order.
    pub errors: Vec<(&'static str, Error)>,
}

#[cfg(feature = "linked-ids")]
type FetchOutcome = (usize, Result<Option<MediaMetadata>>);

/// Resolve media metadata using an ordered roster of providers.
pub struct Scraper {
    providers: Vec<Box<dyn MetadataProvider>>,
    policy: FieldPolicy,
    #[cfg(feature = "filename")]
    parser: Box<dyn FilenameParser>,
    #[cfg(feature = "filename")]
    language: String,
    timeout: Duration,
    #[cfg(feature = "request-policy")]
    policies: Policies,
    #[cfg(feature = "linked-ids")]
    linked_ids: bool,
}

impl fmt::Debug for Scraper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Scraper");
        debug
            .field("provider_count", &self.providers.len())
            .field("timeout", &self.timeout);
        #[cfg(feature = "filename")]
        debug.field("language", &self.language);
        debug.finish_non_exhaustive()
    }
}

impl Scraper {
    /// Start with no providers and a 15-second deadline for each provider.
    #[must_use]
    pub fn builder() -> ScraperBuilder {
        ScraperBuilder {
            providers: Vec::new(),
            policy: FieldPolicy::new(),
            #[cfg(feature = "filename")]
            parser: Box::new(SimpleParser),
            #[cfg(feature = "filename")]
            language: "zh-CN".into(),
            timeout: Duration::from_secs(15),
            #[cfg(feature = "request-policy")]
            cache: None,
            #[cfg(feature = "request-policy")]
            limits: RequestLimits::default(),
            #[cfg(feature = "linked-ids")]
            linked_ids: false,
        }
    }

    /// 解析文件名后刮削。
    #[cfg(feature = "filename")]
    pub async fn scrape_path(&self, path: &str) -> ScrapeReport {
        match self.parser.parse(path) {
            Some(mut q) => {
                q.language = self.language.clone();
                self.scrape(&q).await
            }
            None => ScrapeReport::default(),
        }
    }

    /// Look up and merge the supported providers concurrently, retaining individual failures.
    pub async fn scrape(&self, q: &Query) -> ScrapeReport {
        let calls = self
            .providers
            .iter()
            .enumerate()
            .filter(|(_, provider)| provider.supports(q.kind))
            .map(|(slot, _)| async move { (slot, self.fetch(slot, q).await) });
        let outcomes = futures::future::join_all(calls).await;
        #[cfg(feature = "linked-ids")]
        let outcomes = self.follow_linked(q, outcomes).await;

        let mut found = Vec::new();
        let mut errors = Vec::new();
        for (slot, result) in outcomes {
            let name = self.providers[slot].name();
            match result {
                Ok(Some(mut metadata)) => {
                    if metadata.sources.is_empty() {
                        metadata.sources.push(name.to_string());
                    }
                    found.push(metadata);
                }
                Ok(None) => {}
                Err(error) => errors.push((name, error)),
            }
        }
        ScrapeReport {
            metadata: merge(found, &self.policy),
            errors,
        }
    }

    /// Search all supported providers for candidates the caller can review manually.
    /// Duplicate IDs within a provider are suppressed. Failure of one provider leaves
    /// the other providers' candidates available.
    pub async fn search(&self, query: &Query) -> CandidateReport {
        let calls = self
            .providers
            .iter()
            .filter(|provider| provider.supports(query.kind))
            .map(|provider| async move {
                let name = provider.name();
                let future = provider.candidates(query);
                #[cfg(feature = "request-policy")]
                let future = self.policies.search(name, future);
                let result = tokio::time::timeout(self.timeout, future)
                    .await
                    .unwrap_or(Err(Error::Timeout));
                (name, result)
            });
        let mut report = CandidateReport::default();
        let mut seen = HashSet::new();
        for (name, result) in futures::future::join_all(calls).await {
            match result {
                Ok(candidates) => {
                    for mut hit in candidates {
                        if !hit.id.trim().is_empty()
                            && !hit.title.trim().is_empty()
                            && seen.insert((name, hit.id.clone()))
                        {
                            hit.provider = name;
                            report.candidates.push(hit);
                        }
                    }
                }
                Err(error) => report.errors.push((name, error)),
            }
        }
        report
    }

    async fn fetch(&self, slot: usize, query: &Query) -> Result<Option<MediaMetadata>> {
        let provider = &self.providers[slot];
        let future = provider.fetch(query);
        #[cfg(feature = "request-policy")]
        let future = self.policies.fetch(slot, provider.name(), query, future);
        tokio::time::timeout(self.timeout, future)
            .await
            .map_err(|_| Error::Timeout)?
    }

    #[cfg(feature = "linked-ids")]
    async fn follow_linked(&self, q: &Query, mut outcomes: Vec<FetchOutcome>) -> Vec<FetchOutcome> {
        if !self.linked_ids {
            return outcomes;
        }
        let matches: Vec<&MediaMetadata> = outcomes
            .iter()
            .filter_map(|(_, outcome)| {
                outcome
                    .as_ref()
                    .ok()?
                    .as_ref()
                    .filter(|metadata| metadata.kind == q.kind)
            })
            .collect();
        if q.year.is_none() {
            let mut years = matches.iter().filter_map(|metadata| metadata.year);
            if years
                .next()
                .is_some_and(|year| years.any(|other| year != other))
            {
                return outcomes;
            }
        }
        let matches: Vec<&ExternalIds> =
            matches.into_iter().map(|metadata| &metadata.ids).collect();
        let episode = q.kind == MediaKind::Episode;
        let ids = ExternalIds {
            tmdb: if episode {
                None
            } else {
                inference(
                    q.ids.tmdb,
                    matches
                        .iter()
                        .filter_map(|ids| ids.tmdb.filter(|&id| id > 0)),
                )
            },
            imdb: inference(
                q.ids.imdb.as_deref(),
                matches
                    .iter()
                    .filter_map(|ids| ids.imdb.as_deref().filter(|id| model::valid_imdb_id(id))),
            )
            .map(str::to_owned),
            tvdb: if episode {
                None
            } else {
                inference(
                    q.ids.tvdb,
                    matches
                        .iter()
                        .filter_map(|ids| ids.tvdb.filter(|&id| id > 0)),
                )
            },
            bangumi: inference(
                q.ids.bangumi,
                matches
                    .iter()
                    .filter_map(|ids| ids.bangumi.filter(|&id| id > 0)),
            ),
            douban: inference(
                q.ids.douban.as_deref(),
                matches.iter().filter_map(|ids| {
                    ids.douban
                        .as_deref()
                        .filter(|id| model::valid_douban_id(id))
                }),
            )
            .map(str::to_owned),
        };
        if ids == ExternalIds::default() {
            return outcomes;
        }
        let mut linked = q.clone();
        linked.ids = ExternalIds {
            tmdb: q.ids.tmdb.or(ids.tmdb),
            imdb: q.ids.imdb.clone().or_else(|| ids.imdb.clone()),
            tvdb: q.ids.tvdb.or(ids.tvdb),
            bangumi: q.ids.bangumi.or(ids.bangumi),
            douban: q.ids.douban.clone().or_else(|| ids.douban.clone()),
        };
        let calls = outcomes
            .iter()
            .enumerate()
            .filter_map(|(position, (slot, outcome))| {
                let provider = &self.providers[*slot];
                (matches!(outcome, Ok(None))
                    && !provider.accepts_linked_ids(&q.ids)
                    && provider.accepts_linked_ids(&ids))
                .then_some((position, *slot))
            })
            .map(|(position, slot)| {
                let linked = &linked;
                async move { (position, self.fetch(slot, linked).await) }
            });
        for (position, result) in futures::future::join_all(calls).await {
            outcomes[position].1 = result;
        }
        outcomes
    }
}

#[cfg(feature = "linked-ids")]
fn inference<T: PartialEq>(explicit: Option<T>, mut values: impl Iterator<Item = T>) -> Option<T> {
    if explicit.is_some() {
        return None;
    }
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

/// Configure a scraper’s providers, parser and field priorities.
pub struct ScraperBuilder {
    providers: Vec<Box<dyn MetadataProvider>>,
    policy: FieldPolicy,
    #[cfg(feature = "filename")]
    parser: Box<dyn FilenameParser>,
    #[cfg(feature = "filename")]
    language: String,
    timeout: Duration,
    #[cfg(feature = "request-policy")]
    cache: Option<CachePolicy>,
    #[cfg(feature = "request-policy")]
    limits: RequestLimits,
    #[cfg(feature = "linked-ids")]
    linked_ids: bool,
}

impl fmt::Debug for ScraperBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("ScraperBuilder");
        debug
            .field("provider_count", &self.providers.len())
            .field("timeout", &self.timeout);
        #[cfg(feature = "filename")]
        debug.field("language", &self.language);
        debug.finish_non_exhaustive()
    }
}

impl ScraperBuilder {
    /// 注册顺序 = 默认优先级
    #[must_use]
    pub fn provider(mut self, p: impl MetadataProvider + 'static) -> Self {
        self.providers.push(Box::new(p));
        self
    }
    /// Override provider registration priority for a field.
    #[must_use]
    pub fn prefer(mut self, field: Field, order: &[&str]) -> Self {
        self.policy = self.policy.prefer(field, order);
        self
    }
    /// Set the preferred language for filename-based queries.
    #[must_use]
    #[cfg(feature = "filename")]
    pub fn language(mut self, l: impl Into<String>) -> Self {
        self.language = l.into();
        self
    }
    /// Supply a parser for the filename conventions used by your library.
    #[must_use]
    #[cfg(feature = "filename")]
    pub fn parser(mut self, p: impl FilenameParser + 'static) -> Self {
        self.parser = Box::new(p);
        self
    }
    /// Cache fetched metadata and optionally short-lived definitive misses.
    #[must_use]
    #[cfg(feature = "request-policy")]
    pub fn cache(mut self, policy: CachePolicy) -> Self {
        self.cache = Some(policy);
        self
    }

    /// Configure concurrency and per-provider request spacing for this scraper.
    #[must_use]
    #[cfg(feature = "request-policy")]
    pub fn request_limits(mut self, limits: RequestLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Retry providers that missed when the first pass agrees on a supported external ID.
    /// At most one additional pass runs. Explicit IDs always take priority.
    /// Disagreement on a known release year suppresses inference when no year was supplied.
    #[cfg(feature = "linked-ids")]
    #[must_use]
    pub fn linked_ids(mut self) -> Self {
        self.linked_ids = true;
        self
    }

    /// Limit the total time spent waiting for each provider.
    #[must_use]
    pub fn timeout(mut self, d: Duration) -> Self {
        self.timeout = d;
        self
    }
    /// Build a scraper without making network requests.
    #[must_use]
    pub fn build(self) -> Scraper {
        Scraper {
            providers: self.providers,
            policy: self.policy,
            #[cfg(feature = "filename")]
            parser: self.parser,
            #[cfg(feature = "filename")]
            language: self.language,
            timeout: self.timeout,
            #[cfg(feature = "request-policy")]
            policies: Policies::new(self.cache, self.limits),
            #[cfg(feature = "linked-ids")]
            linked_ids: self.linked_ids,
        }
    }
}
