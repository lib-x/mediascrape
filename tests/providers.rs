//! Public-provider contract tests using a local HTTP fixture.
use mediascrape::providers::{bangumi::Bangumi, douban::Douban, tmdb::Tmdb};
use mediascrape::{Error, ExternalIds, Field, MetadataProvider, Query, Scraper};
use reqwest::Client;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

struct Server {
    url: String,
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn run(reply: impl Fn(&str) -> (u16, Value) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = Vec::new();
                let mut buffer = [0; 512];
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let size = stream.read(&mut buffer).await.unwrap();
                    if size == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..size]);
                }
                let (status, body) = reply(std::str::from_utf8(&request).unwrap());
                let body = body.to_string();
                let response = format!(
                    "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        Self { url, task }
    }
}

fn client() -> Client {
    Client::builder().no_proxy().build().unwrap()
}

#[tokio::test]
async fn douban_matches_aliases_and_reports_ambiguity() {
    let server = Server::run(|request| {
        if request.starts_with("GET /suggest?q=Moon ") {
            return (200, json!([
                {"id":"17","title":"月球","sub_title":"Moon","type":"movie","year":"2009"},
                {"id":"21","title":"Moon","type":"movie","year":"2020"},
            ]));
        }
        assert!(request.starts_with("GET /api/movie/17 "));
        (200, json!({"title":"月球","original_title":"Moon","year":2009,"pubdate":["2009-06-12(美国)"],"intro":"A lunar outpost.","pic":{"normal":"https://img.example/moon.jpg"},"rating":{"value":8.5,"count":123}}))
    }).await;
    let provider = Douban::with_client(client()).endpoints(
        &format!("{}/suggest", server.url),
        &format!("{}/api/", server.url),
    );
    assert!(
        provider
            .fetch(&Query::movie("Moon"))
            .await
            .unwrap()
            .is_none()
    );
    let film = provider
        .fetch(&Query::movie("Moon").year(2009))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(film.title, "月球");
    assert_eq!(film.year, Some(2009));
    assert_eq!(film.release_date.as_deref(), Some("2009-06-12"));
    assert_eq!(film.votes, Some(123));
    assert_eq!(film.ids.douban.as_deref(), Some("17"));
    let explicit = ExternalIds {
        douban: Some("17".into()),
        ..ExternalIds::default()
    };
    assert!(
        provider
            .fetch(&Query::movie("ignored").ids(explicit))
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn tmdb_ignores_fuzzy_hits_and_fetches_the_exact_episode() {
    let server = Server::run(|request| {
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer test-token")
        );
        if request.starts_with("GET /search/tv?query=Treme") {
            return (
                200,
                json!({ "results": [
                {"id":99,"name":"Treme Returns","first_air_date":"2010-01-01"},
                {"id": 3,"name":"Treme","first_air_date":"2010-04-11"}
            ] }),
            );
        }
        if request.starts_with("GET /tv/3?") {
            return (
                200,
                json!({"id":3,"name":"Treme","poster_path":"/treme.jpg"}),
            );
        }
        assert!(request.starts_with("GET /tv/3/season/1/episode/3?"));
        (
            200,
            json!({"name":"Right Place, Wrong Time","air_date":"2010-04-25"}),
        )
    })
    .await;
    let provider = Tmdb::with_client(client(), "test-token").base_url(&server.url);
    assert!(!format!("{provider:?}").contains("test-token"));
    let query = Query::episode("Treme", 1, 3).year(2010);
    let result = provider.fetch(&query).await.unwrap().unwrap();
    assert_eq!(result.title, "Right Place, Wrong Time");
    assert_eq!(result.series_title.as_deref(), Some("Treme"));
    assert_eq!(result.ids.tmdb, Some(3));
    assert_eq!(result.episode, Some(3));
}

#[tokio::test]
async fn scrape_keeps_successful_provider_results_when_a_provider_fails() {
    let server = Server::run(|request| {
        if request.starts_with("GET /v0/subjects/12 ") {
            assert!(request.contains("user-agent: mediascrape-test"));
            return (
                200,
                json!({ "id":12,"name":"作品","name_cn":"中文作品","date":"2020-01-01" }),
            );
        }
        (429, json!({}))
    })
    .await;
    let scraper = Scraper::builder()
        .provider(
            Douban::with_client(client())
                .endpoints(&format!("{}/suggest", server.url), &server.url),
        )
        .provider(Bangumi::with_client(client(), "mediascrape-test").base_url(&server.url))
        .prefer(Field::Title, &["bangumi", "douban"])
        .build();
    let explicit = ExternalIds {
        bangumi: Some(12),
        ..ExternalIds::default()
    };
    let report = scraper.scrape(&Query::series("作品").ids(explicit)).await;
    assert_eq!(report.metadata.unwrap().title, "中文作品");
    assert!(matches!(
        &report.errors[..],
        [("douban", Error::Status(429))]
    ));
}

#[tokio::test]
async fn default_douban_client_identifies_itself_on_public_requests() {
    let server = Server::run(|request| {
        assert!(
            request
                .to_ascii_lowercase()
                .contains("user-agent: lib-x/mediascrape/")
        );
        assert!(request.starts_with("GET /suggest?q=Moon "));
        (200, json!([]))
    })
    .await;
    let provider = Douban::new().endpoints(&format!("{}/suggest", server.url), &server.url);
    assert!(
        provider
            .fetch(&Query::movie("Moon"))
            .await
            .unwrap()
            .is_none()
    );
}
