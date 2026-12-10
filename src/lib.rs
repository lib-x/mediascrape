//! mediascrape: 影片元数据刮削工具箱。
//!
//! 流程：文件名解析 -> 多数据源并发查询 -> 按字段优先级合并 -> 输出 NFO。

#[cfg(any(feature = "bangumi", feature = "douban", feature = "tmdb"))]
mod endpoint;
pub mod error;
pub mod merge;
pub mod model;
#[cfg(feature = "nfo")]
pub mod nfo;
#[cfg(feature = "filename")]
pub mod parse;
#[cfg(feature = "request-policy")]
mod policy;
pub mod provider;
#[cfg(any(feature = "bangumi", feature = "douban", feature = "tmdb"))]
pub mod providers;
pub mod scraper;

#[cfg(any(feature = "bangumi", feature = "douban", feature = "tmdb"))]
pub use endpoint::ApiEndpoint;
pub use error::{Error, Result};
pub use merge::{Field, FieldPolicy};
pub use model::{CandidateHit, ExternalIds, MediaKind, MediaMetadata, Person, Query};
#[cfg(feature = "filename")]
pub use parse::{FilenameParser, ParsedFilename, ReleaseHints, SimpleParser};
#[cfg(feature = "request-policy")]
pub use policy::{CachePolicy, RequestLimits};
pub use provider::MetadataProvider;
pub use scraper::{CandidateReport, ScrapeReport, Scraper, ScraperBuilder};
