//! Public-provider contract tests using a local HTTP fixture.
#![cfg(any(feature = "bangumi", feature = "douban", feature = "tmdb"))]

#[cfg(any(
    all(feature = "bangumi", feature = "douban"),
    all(feature = "douban", feature = "tmdb", feature = "linked-ids")
))]
use mediascrape::Scraper;
#[cfg(feature = "bangumi")]
use mediascrape::providers::bangumi::Bangumi;
#[cfg(feature = "douban")]
use mediascrape::providers::douban::Douban;
#[cfg(feature = "tmdb")]
use mediascrape::providers::tmdb::Tmdb;
use mediascrape::{ApiEndpoint, ExternalIds, MetadataProvider, Query};
#[cfg(all(feature = "bangumi", feature = "douban"))]
use mediascrape::{Error, Field};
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

#[cfg(feature = "douban")]
fn client() -> Client {
    Client::builder().no_proxy().build().unwrap()
}

#[cfg(feature = "douban")]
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
        (200, json!({"id":"17","title":"月球","original_title":"Moon","year":2009,"pubdate":["2009-06-12(美国)"],"durations":["97分钟"],"intro":"A lunar outpost.","directors":[{"name":"Duncan Jones"}],"actors":[{"name":" Sam Rockwell ","role":"Sam Bell"}],"pic":{"normal":"https://img.example/moon.jpg"},"rating":{"value":8.5,"count":123}}))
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
    assert_eq!(film.runtime_minutes, Some(97));
    assert_eq!(film.directors, ["Duncan Jones"]);
    assert_eq!(film.cast[0].name, "Sam Rockwell");
    assert_eq!(film.cast[0].role.as_deref(), Some("Sam Bell"));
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

#[cfg(feature = "tmdb")]
#[tokio::test]
async fn tmdb_ignores_fuzzy_hits_and_fetches_the_exact_episode() {
    let server = Server::run(|request| {
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        assert!(!request.to_ascii_lowercase().contains("private-cookie"));
        if request.starts_with("GET /configured/3/find/tt0123456?") {
            return (200, json!({"tv_episode_results":[{"show_id": 3, "season_number": 1, "episode_number": 3}]}));
        }
        if request.starts_with("GET /configured/3/search/tv?query=Treme") {
            return (
                200,
                json!({ "results": [
                {"id":99,"name":"Treme Returns","first_air_date":"2010-01-01"},
                {"id": 3,"name":"Treme","first_air_date":"2010-04-11"}
            ] }),
            );
        }
        if request.starts_with("GET /configured/3/tv/3?") {
            return (
                200,
                json!({"id":3,"name":"Treme","poster_path":"/treme.jpg"}),
            );
        }
        assert!(request.starts_with("GET /configured/3/tv/3/season/1/episode/3?"));
        (
            200,
            json!({"id":33,"name":"Right Place, Wrong Time","air_date":"2010-04-25","season_number":1,"episode_number":3,"external_ids":{"imdb_id":"tt0123456"},"crew":[{"name":"Agnieszka Holland","job":"Director"}]}),
        )
    })
    .await;
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::COOKIE,
        "private-cookie=value".parse().unwrap(),
    );
    let direct = Client::builder()
        .default_headers(headers)
        .no_proxy()
        .build()
        .unwrap();
    let endpoint = ApiEndpoint::base_url(&format!("{}/configured", server.url)).unwrap();
    let provider = Tmdb::with_client(direct, "test-token").with_endpoint(endpoint);
    assert!(!format!("{provider:?}").contains("test-token"));
    let query = Query::episode("Treme", 1, 3).year(2010);
    let result = provider.fetch(&query).await.unwrap().unwrap();
    assert_eq!(result.title, "Right Place, Wrong Time");
    assert_eq!(result.series_title.as_deref(), Some("Treme"));
    assert_eq!(result.ids.tmdb, Some(33));
    assert_eq!(result.ids.imdb.as_deref(), Some("tt0123456"));
    assert_eq!(result.directors, ["Agnieszka Holland"]);
    assert_eq!(result.episode, Some(3));
    let explicit = ExternalIds {
        imdb: Some("tt0123456".into()),
        ..ExternalIds::default()
    };
    assert!(
        provider
            .fetch(&Query::episode("ignored", 1, 3).ids(explicit.clone()))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        provider
            .fetch(&Query::episode("ignored", 1, 4).ids(explicit))
            .await
            .unwrap()
            .is_none()
    );
}

#[cfg(all(feature = "bangumi", feature = "douban"))]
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

#[cfg(feature = "douban")]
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

#[cfg(feature = "douban")]
#[tokio::test]
async fn douban_can_route_suggestions_and_details_to_distinct_destinations() {
    let suggestions = Server::run(|request| {
        assert!(request.starts_with("GET /titles/j/subject_suggest?q=Moon "));
        (
            200,
            json!([{ "id": "17", "title": "月球", "sub_title": "Moon", "type": "movie" }]),
        )
    })
    .await;
    let details = Server::run(|request| {
        let path = request.split_ascii_whitespace().nth(1).unwrap();
        let url = reqwest::Url::parse(&format!("https://localhost{path}")).unwrap();
        assert_eq!(url.path(), "/lookup");
        assert_eq!(
            url.query_pairs().next().unwrap(),
            (
                "target".into(),
                "https://m.douban.com/rexxar/api/v2/movie/17".into()
            )
        );
        (200, json!({"title": "月球", "year": "2009"}))
    })
    .await;
    let first = ApiEndpoint::base_url(&format!("{}/titles", suggestions.url)).unwrap();
    let second = ApiEndpoint::via_query(&format!("{}/lookup", details.url), "target").unwrap();
    let provider = Douban::new().with_endpoints(first, second);
    let film = provider
        .fetch(&Query::movie("Moon"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(film.ids.douban.as_deref(), Some("17"));
}

#[cfg(feature = "bangumi")]
#[tokio::test]
async fn bangumi_preserves_custom_endpoint_paths_and_uses_its_dedicated_client() {
    let server = Server::run(|request| {
        assert!(request.starts_with("GET /gateway/v0/subjects/12 "));
        assert!(request.contains("x-fixture: endpoint-client"));
        assert!(!request.contains("x-private-default"));
        (200, json!({ "id": 12, "name": "中文作品" }))
    })
    .await;
    let mut official_headers = reqwest::header::HeaderMap::new();
    official_headers.insert("x-private-default", "official".parse().unwrap());
    let direct = Client::builder()
        .default_headers(official_headers)
        .no_proxy()
        .build()
        .unwrap();
    let mut gateway_headers = reqwest::header::HeaderMap::new();
    gateway_headers.insert("x-fixture", "endpoint-client".parse().unwrap());
    let gateway = Client::builder()
        .default_headers(gateway_headers)
        .no_proxy()
        .build()
        .unwrap();
    let endpoint = ApiEndpoint::base_url(&format!("{}/gateway", server.url))
        .unwrap()
        .with_client(gateway);
    let provider = Bangumi::with_client(direct, "mediascrape-test").with_endpoint(endpoint);
    let ids = ExternalIds {
        bangumi: Some(12),
        ..ExternalIds::default()
    };
    let metadata = provider
        .fetch(&Query::series("ignored").ids(ids))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(metadata.ids.bangumi, Some(12));
}

#[cfg(all(feature = "douban", feature = "tmdb", feature = "linked-ids"))]
#[tokio::test]
async fn tmdb_imdb_id_can_resolve_a_douban_title_that_missed() {
    let server = Server::run(|request| {
        if request.starts_with("GET /db/j/subject_suggest?q=Moon ") {
            return (200, json!([]));
        }
        if request.starts_with("GET /tmdb/3/search/movie?query=Moon") {
            return (
                200,
                json!({"results":[{"id":19,"title":"Moon","release_date":"2009-06-12"}]}),
            );
        }
        if request.starts_with("GET /tmdb/3/movie/19?") {
            return (
                200,
                json!({"id":19,"title":"Moon","release_date":"2009-06-12","imdb_id":"tt1182345"}),
            );
        }
        if request.starts_with("GET /external/api/v2/movie/imdb/tt1182345 ") {
            assert!(request.contains("x-fixture: imdb-lookup"));
            assert!(!request.to_ascii_lowercase().contains("authorization:"));
            return (200, json!({"id":"17","type":"movie"}));
        }
        assert!(request.starts_with("GET /db/rexxar/api/v2/movie/17 "));
        (200, json!({"id":"17","title":"月球","year":"2009"}))
    })
    .await;
    let db = ApiEndpoint::base_url(&format!("{}/db", server.url)).unwrap();
    let tmdb = ApiEndpoint::base_url(&format!("{}/tmdb", server.url)).unwrap();
    let mut gateway_headers = reqwest::header::HeaderMap::new();
    gateway_headers.insert("x-fixture", "imdb-lookup".parse().unwrap());
    let gateway_client = Client::builder()
        .default_headers(gateway_headers)
        .no_proxy()
        .build()
        .unwrap();
    let gateway = ApiEndpoint::base_url(&format!("{}/external", server.url))
        .unwrap()
        .with_client(gateway_client);
    let builder = || {
        Scraper::builder()
            .provider(
                Douban::new()
                    .with_endpoint(db.clone())
                    .with_imdb_endpoint(gateway.clone()),
            )
            .provider(Tmdb::new("test-token").with_endpoint(tmdb.clone()))
    };
    let query = Query::movie("Moon").year(2009);
    let one_pass = builder().build().scrape(&query).await;
    assert!(one_pass.errors.is_empty());
    assert_eq!(one_pass.metadata.unwrap().ids.douban, None);
    let linked = builder().linked_ids().build().scrape(&query).await;
    assert!(linked.errors.is_empty());
    let metadata = linked.metadata.unwrap();
    assert_eq!(metadata.title, "月球");
    assert_eq!(metadata.ids.tmdb, Some(19));
    assert_eq!(metadata.ids.imdb.as_deref(), Some("tt1182345"));
    assert_eq!(metadata.ids.douban.as_deref(), Some("17"));
    assert_eq!(metadata.sources, ["douban", "tmdb"]);
}
