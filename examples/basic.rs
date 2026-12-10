//! Scrape a media filename with the built-in providers.
use mediascrape::providers::{bangumi::Bangumi, douban::Douban, tmdb::Tmdb};
use mediascrape::{Field, Scraper, nfo};

#[tokio::main]
async fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "The.Matrix.1999.1080p.BluRay.x264-GRP.mkv".into());
    let mut builder = Scraper::builder().language("zh-CN");
    if let Ok(token) = std::env::var("TMDB_TOKEN") {
        builder = builder.provider(Tmdb::new(token));
    }
    let scraper = builder
        .provider(Douban::new())
        .provider(Bangumi::new(
            "lib-x/mediascrape (https://github.com/lib-x/mediascrape)",
        ))
        .prefer(Field::Overview, &["douban", "bangumi", "tmdb"])
        .build();
    let report = scraper.scrape_path(&path).await;
    for (name, err) in &report.errors {
        eprintln!("[{name}] failed: {err}");
    }
    match report.metadata {
        Some(m) => println!("{}", nfo::to_nfo(&m)),
        None => eprintln!("no matching title"),
    }
}
