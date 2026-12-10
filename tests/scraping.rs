//! Orchestration contract tests with in-process metadata providers.
#[cfg(feature = "linked-ids")]
use mediascrape::ExternalIds;
use mediascrape::{
    CandidateHit, Error, MediaKind, MediaMetadata, MetadataProvider, Query, Result, Scraper,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

struct Provider {
    name: &'static str,
    calls: Arc<AtomicUsize>,
    lookup: fn(&Query) -> Result<Option<MediaMetadata>>,
    #[cfg(feature = "linked-ids")]
    can_resolve_imdb: bool,
}

impl Provider {
    fn new(name: &'static str, lookup: fn(&Query) -> Result<Option<MediaMetadata>>) -> Self {
        Self {
            name,
            lookup,
            calls: Arc::new(AtomicUsize::new(0)),
            #[cfg(feature = "linked-ids")]
            can_resolve_imdb: false,
        }
    }
}

#[async_trait::async_trait]
impl MetadataProvider for Provider {
    fn name(&self) -> &'static str {
        self.name
    }
    fn supports(&self, kind: MediaKind) -> bool {
        kind == MediaKind::Movie
    }
    async fn fetch(&self, query: &Query) -> Result<Option<MediaMetadata>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        (self.lookup)(query)
    }
    async fn candidates(&self, _query: &Query) -> Result<Vec<CandidateHit>> {
        if self.name == "unavailable" {
            return Err(Error::Status(503));
        }
        Ok(vec![
            CandidateHit::new(self.name, "77", MediaKind::Movie, "First title"),
            CandidateHit::new(self.name, "77", MediaKind::Movie, "Duplicate title"),
            CandidateHit::new(self.name, "79", MediaKind::Movie, "Next title"),
        ])
    }

    #[cfg(feature = "linked-ids")]
    fn accepts_linked_ids(&self, ids: &ExternalIds) -> bool {
        self.can_resolve_imdb && ids.imdb.is_some()
    }
}

#[tokio::test]
async fn search_deduplicates_only_matching_provider_and_id_pairs() {
    let scraper = Scraper::builder()
        .provider(Provider::new("alpha", |_| Ok(None)))
        .provider(Provider::new("unavailable", |_| Ok(None)))
        .provider(Provider::new("beta", |_| Ok(None)))
        .build();
    let report = scraper.search(&Query::movie("Title")).await;
    let ids: Vec<_> = report
        .candidates
        .iter()
        .map(|hit| (hit.provider, hit.id.as_str()))
        .collect();
    assert_eq!(
        ids,
        [
            ("alpha", "77"),
            ("alpha", "79"),
            ("beta", "77"),
            ("beta", "79")
        ]
    );
    assert_eq!(report.candidates[0].title, "First title");
    assert!(matches!(
        report.errors.as_slice(),
        [("unavailable", Error::Status(503))]
    ));
}

#[cfg(feature = "linked-ids")]
fn film(imdb: &str) -> MediaMetadata {
    MediaMetadata {
        title: "Title".into(),
        ids: ExternalIds {
            imdb: Some(imdb.into()),
            ..ExternalIds::default()
        },
        ..MediaMetadata::default()
    }
}

#[cfg(feature = "linked-ids")]
#[tokio::test]
async fn conflicting_links_do_not_retry_and_explicit_ids_are_unchanged() {
    let target = Provider {
        can_resolve_imdb: true,
        ..Provider::new("target", |query| {
            assert!(matches!(
                query.ids.imdb.as_deref(),
                None | Some("tt3333333")
            ));
            Ok(None)
        })
    };
    let calls = target.calls.clone();
    let scraper = Scraper::builder()
        .linked_ids()
        .provider(Provider::new("first", |_| Ok(Some(film("tt1111111")))))
        .provider(Provider::new("second", |_| Ok(Some(film("tt2222222")))))
        .provider(target)
        .build();
    let query = Query::movie("Title");
    assert!(scraper.scrape(&query).await.metadata.is_some());
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let explicit = query.ids(ExternalIds {
        imdb: Some("tt3333333".into()),
        ..ExternalIds::default()
    });
    assert!(scraper.scrape(&explicit).await.metadata.is_some());
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[cfg(feature = "linked-ids")]
#[tokio::test]
async fn a_provider_error_already_reported_is_not_an_id_lookup_miss() {
    let target = Provider {
        can_resolve_imdb: true,
        ..Provider::new("target", |_| Err(Error::Status(503)))
    };
    let calls = target.calls.clone();
    let scraper = Scraper::builder()
        .linked_ids()
        .provider(Provider::new("first", |_| Ok(Some(film("tt1111111")))))
        .provider(target)
        .build();
    let report = scraper.scrape(&Query::movie("Title")).await;
    assert!(report.metadata.is_some());
    assert!(matches!(
        report.errors.as_slice(),
        [("target", Error::Status(503))]
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[cfg(feature = "linked-ids")]
#[tokio::test]
async fn disagreement_on_release_year_prevents_inference_for_an_unqualified_title() {
    let target = Provider {
        can_resolve_imdb: true,
        ..Provider::new("target", |query| {
            assert!(query.ids.imdb.is_none());
            Ok(None)
        })
    };
    let calls = target.calls.clone();
    let scraper = Scraper::builder()
        .linked_ids()
        .provider(Provider::new("first", |_| {
            Ok(Some(MediaMetadata {
                year: Some(1999),
                ..film("tt1111111")
            }))
        }))
        .provider(Provider::new("second", |_| {
            Ok(Some(MediaMetadata {
                year: Some(2020),
                ..film("tt1111111")
            }))
        }))
        .provider(target)
        .build();
    assert!(
        scraper
            .scrape(&Query::movie("Title"))
            .await
            .metadata
            .is_some()
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}
