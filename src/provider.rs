//! The metadata provider interface.
use crate::{CandidateHit, MediaKind, MediaMetadata, Query, Result};
use async_trait::async_trait;

/// 一个元数据来源。实现它就能接入新站点（豆瓣、TheTVDB、Fanart……）。
#[async_trait]
pub trait MetadataProvider: Send + Sync {
    /// 稳定的小写名字，用于优先级配置和 `MediaMetadata::sources`
    fn name(&self) -> &'static str;

    /// 是否支持该类型；不支持的 provider 不会被调用
    fn supports(&self, kind: MediaKind) -> bool;

    /// Return display candidates for a title search in provider preference order.
    ///
    /// Providers that only support exact lookup can rely on the empty default.
    /// # Errors
    /// Returns a provider error when the search cannot be completed.
    async fn candidates(&self, _query: &Query) -> Result<Vec<CandidateHit>> {
        Ok(Vec::new())
    }

    /// Tell the scraper whether newly discovered IDs can enable an exact lookup.
    ///
    /// A provider that supports only title search can rely on the default.
    #[cfg(feature = "linked-ids")]
    fn accepts_linked_ids(&self, _ids: &crate::ExternalIds) -> bool {
        false
    }

    /// `Ok(None)` 表示没找到（正常情况），`Err` 表示请求失败（会被记入 report 并降级）
    async fn fetch(&self, q: &Query) -> Result<Option<MediaMetadata>>;
}
