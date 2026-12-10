//! mediascrape: 影片元数据刮削工具箱。
//!
//! 流程：文件名解析 -> 多数据源并发查询 -> 按字段优先级合并 -> 输出 NFO。

pub mod error;
pub mod merge;
pub mod model;
pub mod nfo;
pub mod parse;
pub mod provider;
pub mod providers;
pub mod scraper;

pub use error::{Error, Result};
pub use merge::{Field, FieldPolicy};
pub use model::{ExternalIds, MediaKind, MediaMetadata, Person, Query};
pub use parse::{FilenameParser, SimpleParser};
pub use provider::MetadataProvider;
pub use scraper::{ScrapeReport, Scraper, ScraperBuilder};
