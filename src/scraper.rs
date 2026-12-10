//! Concurrent provider lookup and result collection.
use crate::merge::{Field, FieldPolicy, merge};
use crate::parse::{FilenameParser, SimpleParser};
use crate::{Error, MediaMetadata, MetadataProvider, Query};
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

/// Resolve media metadata using an ordered roster of providers.
pub struct Scraper {
    providers: Vec<Box<dyn MetadataProvider>>,
    policy: FieldPolicy,
    parser: Box<dyn FilenameParser>,
    language: String,
    timeout: Duration,
}

impl fmt::Debug for Scraper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scraper")
            .field("provider_count", &self.providers.len())
            .field("language", &self.language)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl Scraper {
    /// Start with no providers, a filename parser and a 15-second provider deadline.
    #[must_use]
    pub fn builder() -> ScraperBuilder {
        ScraperBuilder {
            providers: Vec::new(),
            policy: FieldPolicy::new(),
            parser: Box::new(SimpleParser),
            language: "zh-CN".into(),
            timeout: Duration::from_secs(15),
        }
    }

    /// 解析文件名后刮削。
    pub async fn scrape_path(&self, path: &str) -> ScrapeReport {
        match self.parser.parse(path) {
            Some(mut q) => {
                q.language = self.language.clone();
                self.scrape(&q).await
            }
            None => ScrapeReport::default(),
        }
    }

    /// 并发查询所有支持该类型的 provider，单个失败不影响其他，最后按字段合并。
    pub async fn scrape(&self, q: &Query) -> ScrapeReport {
        let timeout = self.timeout;
        let tasks = self
            .providers
            .iter()
            .filter(|p| p.supports(q.kind))
            .map(|p| async move {
                let r = match tokio::time::timeout(timeout, p.fetch(q)).await {
                    Ok(r) => r,
                    Err(_) => Err(Error::Timeout),
                };
                (p.name(), r)
            });
        // join_all 保持输入顺序 => 结果顺序即 provider 注册顺序（默认优先级）
        let outcomes = futures::future::join_all(tasks).await;

        let mut found = Vec::new();
        let mut errors = Vec::new();
        for (name, r) in outcomes {
            match r {
                Ok(Some(mut m)) => {
                    if m.sources.is_empty() {
                        m.sources.push(name.to_string());
                    }
                    found.push(m);
                }
                Ok(None) => {}
                Err(e) => errors.push((name, e)),
            }
        }
        ScrapeReport {
            metadata: merge(found, &self.policy),
            errors,
        }
    }
}

/// Configure a scraper’s providers, parser and field priorities.
pub struct ScraperBuilder {
    providers: Vec<Box<dyn MetadataProvider>>,
    policy: FieldPolicy,
    parser: Box<dyn FilenameParser>,
    language: String,
    timeout: Duration,
}

impl fmt::Debug for ScraperBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScraperBuilder")
            .field("provider_count", &self.providers.len())
            .field("language", &self.language)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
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
    pub fn language(mut self, l: impl Into<String>) -> Self {
        self.language = l.into();
        self
    }
    /// Supply a parser for the filename conventions used by your library.
    #[must_use]
    pub fn parser(mut self, p: impl FilenameParser + 'static) -> Self {
        self.parser = Box::new(p);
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
            parser: self.parser,
            language: self.language,
            timeout: self.timeout,
        }
    }
}
