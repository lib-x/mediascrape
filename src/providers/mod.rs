//! Built-in clients and response parsing for supported metadata providers.
#[cfg(feature = "bangumi")]
pub mod bangumi;
#[cfg(feature = "douban")]
pub mod douban;
#[cfg(feature = "tmdb")]
pub mod tmdb;

/// 标题归一化：小写并只保留字母数字（CJK 也算字母），用于宽松比较。
pub(crate) fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

async fn json<T: serde::de::DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> crate::Result<Option<T>> {
    let mut response = request
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(crate::Error::Status(status.as_u16()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
            return Err(crate::Error::InvalidResponse("response exceeded 1 MiB"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(serde_json::from_slice(&body)?))
}
