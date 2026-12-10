//! Caller-configured API destinations for the built-in providers.
use crate::{Error, Result};
use reqwest::{Client, Method, RequestBuilder, Url};
use std::{fmt, sync::LazyLock};

static ANONYMOUS: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("build the default HTTP transport")
});

#[derive(Clone)]
enum Mapping {
    Base(Url),
    Query { gateway: Url, parameter: String },
}

/// A caller-configured destination for an official API request.
///
/// Custom destinations use an independent HTTP client and receive no provider token or
/// client credentials automatically. Configure a dedicated client if the destination
/// requires its own credentials.
#[derive(Clone)]
pub struct ApiEndpoint {
    mapping: Mapping,
    client: Option<Client>,
}

impl fmt::Debug for ApiEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiEndpoint").finish_non_exhaustive()
    }
}

impl ApiEndpoint {
    /// Replace the origin and prepend the base path to the original API path.
    ///
    /// `https://gateway.example/douban` maps `https://movie.douban.com/j/subject_suggest?q=Moon`
    /// to `https://gateway.example/douban/j/subject_suggest?q=Moon`.
    ///
    /// # Errors
    /// Returns an error unless the base is an absolute HTTP(S) URL without embedded
    /// credentials, a query, or a fragment.
    pub fn base_url(base: &str) -> Result<Self> {
        let url = configuration_url(base)?;
        Ok(Self {
            mapping: Mapping::Base(url),
            client: None,
        })
    }

    /// Send the complete original URL as a named query parameter at the supplied gateway.
    ///
    /// # Errors
    /// Returns an error for an invalid gateway URL or an empty or invalid parameter name.
    pub fn via_query(gateway: &str, parameter: &str) -> Result<Self> {
        let gateway = configuration_url(gateway)?;
        if parameter.trim().is_empty() || parameter.chars().any(char::is_control) {
            return Err(Error::InvalidQuery(
                "invalid destination query parameter".into(),
            ));
        }
        Ok(Self {
            mapping: Mapping::Query {
                gateway,
                parameter: parameter.into(),
            },
            client: None,
        })
    }

    /// Use a dedicated client for this destination, including its own headers or proxy.
    #[must_use]
    pub fn with_client(mut self, client: Client) -> Self {
        self.client = Some(client);
        self
    }

    /// Apply this configuration to a logical provider URL without making a request.
    ///
    /// # Errors
    /// Returns an error if the logical URL is not HTTP(S) or has embedded credentials
    /// or a fragment.
    pub fn route(&self, original: &Url) -> Result<Url> {
        check_url(original)?;
        match &self.mapping {
            Mapping::Base(base) => {
                let path = format!("{}{}", base.path().trim_end_matches('/'), original.path());
                let mut result = base.clone();
                result.set_path(&path);
                result.set_query(original.query());
                Ok(result)
            }
            Mapping::Query { gateway, parameter } => {
                let mut result = gateway.clone();
                result
                    .query_pairs_mut()
                    .append_pair(parameter, original.as_str());
                Ok(result)
            }
        }
    }

    pub(crate) fn request(&self, method: Method, logical: &Url) -> Result<RequestBuilder> {
        let client = self.client.as_ref().unwrap_or(&ANONYMOUS);
        Ok(client.request(method, self.route(logical)?))
    }
}

pub(crate) fn legacy_request(
    client: &Client,
    method: Method,
    original: &Url,
    configured: &str,
) -> Result<(RequestBuilder, bool)> {
    let mut destination = configuration_url(configured)?;
    destination.set_query(original.query());
    let official_origin = destination.origin() == original.origin();
    let client = if official_origin { client } else { &ANONYMOUS };
    Ok((client.request(method, destination), official_origin))
}

fn configuration_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw).map_err(|_| invalid_url())?;
    check_url(&url)?;
    if url.query().is_some() {
        return Err(invalid_url());
    }
    Ok(url)
}

fn check_url(url: &Url) -> Result<()> {
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid_url());
    }
    Ok(())
}

fn invalid_url() -> Error {
    Error::InvalidQuery("invalid API endpoint URL".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_path_and_query_escaping_are_preserved() {
        let origin = Url::parse("https://movie.douban.com/j/a%2Fb?q=a%26b&sort=new").unwrap();
        let base = ApiEndpoint::base_url("https://library.example:8443/douban/").unwrap();
        assert_eq!(
            base.route(&origin).unwrap().as_str(),
            "https://library.example:8443/douban/j/a%2Fb?q=a%26b&sort=new"
        );
        let query = ApiEndpoint::via_query("https://library.example/retrieve", "url").unwrap();
        let rewritten = query.route(&origin).unwrap();
        assert_eq!(rewritten.path(), "/retrieve");
        assert_eq!(rewritten.query_pairs().next().unwrap().1, origin.as_str());
    }

    #[test]
    fn unsafe_endpoint_forms_are_rejected_without_submitted_credentials_in_errors() {
        for url in [
            "file:///etc/hosts",
            "https://user:secret@example.com/",
            "https://example.com/?token=secret",
            "https://example.com/#secret",
            "/relative",
        ] {
            let error = ApiEndpoint::base_url(url).unwrap_err();
            assert!(!format!("{error:?}").contains("secret"));
        }
        assert!(ApiEndpoint::via_query("https://example.com/", "\n").is_err());
    }
}
