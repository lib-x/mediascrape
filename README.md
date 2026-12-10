# mediascrape

[![Crates.io](https://img.shields.io/crates/v/mediascrape.svg)](https://crates.io/crates/mediascrape)
[![Docs.rs](https://docs.rs/mediascrape/badge.svg)](https://docs.rs/mediascrape)

A Rust library for turning media filenames into catalogue queries, fetching metadata concurrently, and generating Kodi NFO XML.

```sh
cargo add mediascrape
cargo add tokio --features macros,rt-multi-thread
```

```rust
use mediascrape::{Field, Scraper, nfo, providers::douban::Douban};

#[tokio::main]
async fn main() {
    let scraper = Scraper::builder()
        .provider(Douban::new())
        .prefer(Field::Poster, &["douban"])
        .build();
    let report = scraper.scrape_path("流浪地球2（2023）.2160p.mkv").await;
    if let Some(movie) = report.metadata {
        println!("{}", nfo::to_nfo(&movie));
    }
    for (provider, error) in report.errors {
        eprintln!("{provider}: {error}");
    }
}
```

Run the example with `cargo run --example basic -- 'The.Matrix.1999.1080p.mkv'`. The example uses Douban and Bangumi by default and adds TMDB when `TMDB_TOKEN` is set.

| Provider | Media and identity | Setup |
| --- | --- | --- |
| Douban | Movie and series, exact title or alias, Douban ID | Public endpoints, or supply an HTTP client or compatible endpoints |
| TMDB | Movie, series and episode, exact localized or original title, TMDB and IMDb IDs | TMDB API Read Access Token |
| Bangumi | Animation movie and series, exact original or Chinese name, Bangumi subject ID | Identifying User-Agent |

`SimpleParser::parse_filename` exposes titles, years, external IDs, season and episode markers, multi-episode ranges, broadcast dates, anime release details, and technical release hints. Its `query` field can be passed to a provider. Implement `FilenameParser` for other conventions. Explicit IDs take precedence for providers that support them. Ambiguous title matches return no match, and provider failures appear in `ScrapeReport::errors` without clearing successful results. Providers are queried concurrently with per-provider deadlines. Registration order supplies the default field priority, and `FieldPolicy` can override individual fields.

For existing Douban gateways, use `providers::douban::suggestion_url`, `suggestions` and `exact_candidate` with the application's own authenticated transport. Alternative transports, authentication and artwork downloads belong to the application. The library returns artwork URLs and NFO XML without writing to the media directory.

## Cargo features

All features below are enabled by default. The core query, metadata, provider trait, merge, and `Scraper::search` and `Scraper::scrape` APIs are always available.

| Feature | Capability |
| --- | --- |
| `filename` | Filename parsing, custom parsers, and `Scraper::scrape_path` |
| `douban`, `tmdb`, `bangumi` | Selectable built-in HTTP providers |
| `nfo` | Kodi-compatible XML serialization |
| `linked-ids` | Opt-in cross-provider ID linking |
| `request-policy` | Opt-in result caching, concurrent duplicate coalescing, and provider request limits |

```toml
mediascrape = { version = "0.1.2", default-features = false, features = ["filename", "douban"] }
```

## Search, matching, and request controls

`Scraper::search(&query)` returns manual candidates and provider errors. It keeps the first result for each `(provider, ID)` pair, in provider registration and response order. To resolve a chosen candidate, set its explicit ID on the query and call `scrape` or `MetadataProvider::fetch`.

`ScraperBuilder::linked_ids()` permits one retry of providers that reported no match when successful providers agree on a supported external ID. Explicit IDs take precedence. Results with conflicting inferred IDs remain independent. TMDB supports IMDb lookup. Use `Douban::with_imdb_endpoint` to enable IMDb-to-Douban lookup against a compatible caller-configured endpoint. A public Douban suggestion or details request by itself does not provide that mapping.

`ScraperBuilder::cache` takes a bounded `CachePolicy`. Completed hits can have a TTL, and definitive empty results have a separate opt-in TTL. Failed requests stay eligible for retry. `ScraperBuilder::request_limits` accepts a global concurrency bound and provider-specific minimum start intervals. The provider deadline includes time waiting for these limits. Each scraper instance owns its cache and limits. Use separate instances for different access scopes.

## Custom API base URLs

Pass an `ApiEndpoint` to `Tmdb::with_endpoint`, `Bangumi::with_endpoint`, or `Douban::with_endpoint`. `ApiEndpoint::base_url` preserves the original API path and query and prepends any path on the configured base. `Douban::with_endpoints` accepts separate destinations for suggestions and details.

```rust
use mediascrape::{ApiEndpoint, Result, providers::douban::Douban};

fn douban_catalogue() -> Result<Douban> {
    let suggestions = ApiEndpoint::base_url("https://catalogue.example/suggestions")?;
    let details = ApiEndpoint::base_url("https://catalogue.example/details")?;
    Ok(Douban::new().with_endpoints(suggestions, details))
}
```

For an API that accepts a full upstream URL as a query parameter, use `ApiEndpoint::via_query`. The built-in providers use an independent HTTP client for configured destinations. They do not forward official provider tokens, cookies, or other headers from the official client. Use `ApiEndpoint::with_client` if your own destination requires separate credentials. The caller chooses all custom endpoints.

MSRV is Rust 1.88. The async scraper runs on Tokio. This project is MIT licensed. Provider data and artwork follow the terms of their respective services.
