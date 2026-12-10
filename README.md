# mediascrape

[![Crates.io](https://img.shields.io/crates/v/mediascrape.svg)](https://crates.io/crates/mediascrape)
[![Docs.rs](https://docs.rs/mediascrape/badge.svg)](https://docs.rs/mediascrape)

A Rust library for turning media filenames into catalogue queries, fetching metadata concurrently, and generating Kodi NFO XML.

```sh
cargo add mediascrape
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

`SimpleParser` recognizes common movie years, release tags, `S01E02` and `1x02` episodes, Chinese season and episode notation, selected anime release names, and bracketed external IDs. Implement `FilenameParser` for other conventions. Explicit IDs take precedence for providers that support them. Ambiguous title matches return no match, and provider failures appear in `ScrapeReport::errors` without clearing successful results. Providers are queried concurrently with per-provider deadlines. Registration order supplies the default field priority, and `FieldPolicy` can override individual fields.

For existing Douban gateways, use `providers::douban::suggestion_url`, `suggestions` and `exact_candidate` with the application's own authenticated transport. Alternative transports, authentication and artwork downloads belong to the application. The library returns artwork URLs and NFO XML without writing to the media directory.

MSRV is Rust 1.88. The async scraper runs on Tokio. This project is MIT licensed. Provider data and artwork follow the terms of their respective services.
