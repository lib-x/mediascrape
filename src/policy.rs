//! Per-scraper retention, duplicate request coalescing, and provider pacing.

use crate::{MediaMetadata, Query, Result};
use std::collections::{BTreeMap, HashMap};
use std::future::{Future, pending};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{Mutex as AsyncMutex, OnceCell, Semaphore, SemaphorePermit};
use tokio::time::{Instant, sleep_until};

/// Retain completed provider lookups in a bounded least-recently-used cache.
///
/// Each provider registration and complete [`Query`] form one cache key. Cache settings
/// apply to a single scraper. Entries are counted, and their size depends on provider output.
/// Build a new scraper when a provider's credentials or data scope changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachePolicy {
    capacity: NonZeroUsize,
    hit_ttl: Duration,
    miss_ttl: Duration,
}

impl CachePolicy {
    /// Retain up to `capacity` completed hits for `hit_ttl` after each lookup finishes.
    ///
    /// Zero duration disables hit retention. Simultaneous lookups of the same key
    /// still share the successful result while the lookup is in progress.
    #[must_use]
    pub fn new(capacity: NonZeroUsize, hit_ttl: Duration) -> Self {
        Self {
            capacity,
            hit_ttl,
            miss_ttl: Duration::ZERO,
        }
    }

    /// Retain completed lookups that found no match for the given duration.
    ///
    /// Miss retention defaults to zero. Provider errors are returned to the caller
    /// and remain eligible for retry.
    #[must_use]
    pub fn negative_ttl(mut self, duration: Duration) -> Self {
        self.miss_ttl = duration;
        self
    }
}

/// Optional per-scraper budgets for starting and running provider calls.
///
/// A provider may perform several HTTP requests to resolve a lookup. The limits
/// count provider method invocations, including candidate searches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestLimits {
    max_in_flight: Option<NonZeroUsize>,
    intervals: HashMap<String, Duration>,
}

impl RequestLimits {
    /// Create a configuration with no concurrency bound or pacing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Limit total running provider calls across the scraper.
    ///
    /// Values above the asynchronous semaphore's maximum are clamped to that maximum.
    #[must_use]
    pub fn max_in_flight(mut self, max: NonZeroUsize) -> Self {
        self.max_in_flight = Some(max);
        self
    }

    /// Set the shortest interval between starts for one provider name.
    ///
    /// Repeated configuration for a name replaces its old interval. Zero removes pacing.
    #[must_use]
    pub fn min_interval(mut self, provider: &str, interval: Duration) -> Self {
        if interval.is_zero() {
            self.intervals.remove(provider);
        } else {
            self.intervals.insert(provider.to_owned(), interval);
        }
        self
    }
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Key {
    provider: usize,
    query: Query,
}

type Metadata = Arc<Option<MediaMetadata>>;
type Flight = OnceCell<Metadata>;

struct Entry {
    value: Metadata,
    completed: Instant,
    ttl: Duration,
    used: u128,
}

#[derive(Default)]
struct CacheState {
    entries: HashMap<Arc<Key>, Entry>,
    recency: BTreeMap<u128, Arc<Key>>,
    active: HashMap<Arc<Key>, Weak<Flight>>,
    sequence: u128,
}

impl CacheState {
    fn hit(&mut self, key: &Key) -> Option<Metadata> {
        let entry = self.entries.get_mut(key)?;
        let stored = self
            .recency
            .remove(&entry.used)
            .expect("entry has a recency index");
        if entry.completed.elapsed() >= entry.ttl {
            self.entries.remove(key);
            return None;
        }
        self.sequence += 1;
        entry.used = self.sequence;
        self.recency.insert(entry.used, stored);
        Some(Arc::clone(&entry.value))
    }

    fn store(&mut self, key: Arc<Key>, value: Metadata, ttl: Duration, capacity: NonZeroUsize) {
        while self.entries.len() >= capacity.get() {
            let (_, oldest) = self.recency.pop_first().expect("the cache has entries");
            self.entries.remove(&oldest);
        }
        self.sequence += 1;
        self.recency.insert(self.sequence, Arc::clone(&key));
        self.entries.insert(
            key,
            Entry {
                completed: Instant::now(),
                ttl,
                value,
                used: self.sequence,
            },
        );
    }
}

struct Cache {
    policy: CachePolicy,
    state: Mutex<CacheState>,
}

struct Subscription<'a> {
    state: &'a Mutex<CacheState>,
    key: Arc<Key>,
    flight: Option<Arc<Flight>>,
}

impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        let mut state = self.state.lock().expect("metadata cache lock is poisoned");
        // Release this subscription under the same lock used by new subscribers.
        // Only the last subscriber removes the weak entry, even during cancellation.
        drop(self.flight.take());
        if state
            .active
            .get(&self.key)
            .is_some_and(|flight| flight.strong_count() == 0)
        {
            state.active.remove(&self.key);
        }
    }
}

impl Cache {
    async fn fetch(
        &self,
        key: Key,
        fetch: impl Future<Output = Result<Option<MediaMetadata>>>,
    ) -> Result<Option<MediaMetadata>> {
        let subscription = {
            let mut state = self.state.lock().expect("metadata cache lock is poisoned");
            if let Some(value) = state.hit(&key) {
                drop(state);
                return Ok(value.as_ref().clone());
            }
            let (key, flight) = match state
                .active
                .get_key_value(&key)
                .and_then(|(key, flight)| Some((Arc::clone(key), flight.upgrade()?)))
            {
                Some(active) => active,
                None => {
                    let key = Arc::new(key);
                    let flight = Arc::new(OnceCell::new());
                    state
                        .active
                        .insert(Arc::clone(&key), Arc::downgrade(&flight));
                    (key, flight)
                }
            };
            Subscription {
                state: &self.state,
                key,
                flight: Some(flight),
            }
        };
        let flight = subscription
            .flight
            .as_ref()
            .expect("subscription owns a flight");
        let result = flight
            .get_or_try_init(|| async {
                let value = Arc::new(fetch.await?);
                let ttl = if value.is_some() {
                    self.policy.hit_ttl
                } else {
                    self.policy.miss_ttl
                };
                let mut state = self.state.lock().expect("metadata cache lock is poisoned");
                if !ttl.is_zero() {
                    state.store(
                        Arc::clone(&subscription.key),
                        Arc::clone(&value),
                        ttl,
                        self.policy.capacity,
                    );
                }
                // Existing subscribers retain their flight. Later callers must check TTL
                // or start a new lookup, even if an older subscriber has not resumed yet.
                state.active.remove(&subscription.key);
                Ok::<_, crate::Error>(value)
            })
            .await?;
        Ok(result.as_ref().clone())
    }
}

struct Pacer {
    interval: Duration,
    last_start: AsyncMutex<Option<Instant>>,
}

pub(crate) struct Policies {
    cache: Option<Cache>,
    in_flight: Option<Semaphore>,
    pacers: HashMap<String, Pacer>,
}

impl Policies {
    pub(crate) fn new(cache: Option<CachePolicy>, limits: RequestLimits) -> Self {
        Self {
            cache: cache.map(|policy| Cache {
                policy,
                state: Mutex::default(),
            }),
            in_flight: limits
                .max_in_flight
                .map(|max| Semaphore::new(max.get().min(Semaphore::MAX_PERMITS))),
            pacers: limits
                .intervals
                .into_iter()
                .map(|(name, interval)| {
                    (
                        name,
                        Pacer {
                            interval,
                            last_start: AsyncMutex::new(None),
                        },
                    )
                })
                .collect(),
        }
    }

    async fn permit(&self) -> Option<SemaphorePermit<'_>> {
        match &self.in_flight {
            Some(semaphore) => Some(
                semaphore
                    .acquire()
                    .await
                    .expect("scraper does not close its semaphore"),
            ),
            None => None,
        }
    }

    async fn reserve(&self, provider: &str) -> Option<SemaphorePermit<'_>> {
        let Some(pacer) = self.pacers.get(provider) else {
            return self.permit().await;
        };
        let mut start = pacer.last_start.lock().await;
        if let Some(last) = *start {
            match last.checked_add(pacer.interval) {
                Some(next) => sleep_until(next).await,
                None => pending().await,
            }
        }
        // A timed-out/cancelled waiter abandons its place without spending a slot or
        // reserving a future start. Pacing delays never consume the global budget.
        let permit = self.permit().await;
        *start = Some(Instant::now());
        permit
    }

    pub(crate) async fn search<T>(
        &self,
        provider_name: &'static str,
        fetch: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let _permit = self.reserve(provider_name).await;
        fetch.await
    }

    pub(crate) async fn fetch(
        &self,
        provider: usize,
        provider_name: &'static str,
        query: &Query,
        fetch: impl Future<Output = Result<Option<MediaMetadata>>>,
    ) -> Result<Option<MediaMetadata>> {
        let fetch = self.search(provider_name, fetch);
        match &self.cache {
            Some(cache) => {
                cache
                    .fetch(
                        Key {
                            provider,
                            query: query.clone(),
                        },
                        fetch,
                    )
                    .await
            }
            None => fetch.await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::oneshot;
    use tokio::time::{advance, sleep};

    const ONE_SECOND: Duration = Duration::from_secs(1);

    fn capacity(count: usize) -> NonZeroUsize {
        NonZeroUsize::new(count).expect("test capacity is nonzero")
    }

    fn metadata(title: &str) -> MediaMetadata {
        MediaMetadata {
            title: title.into(),
            ..MediaMetadata::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn hits_and_misses_expire_independently() {
        let policies = Policies::new(
            Some(CachePolicy::new(capacity(4), ONE_SECOND * 5).negative_ttl(ONE_SECOND)),
            RequestLimits::new(),
        );
        let movie = Query::movie("Movie");
        let absent = Query::movie("Absent");
        let title = metadata("Found");
        let hit = policies.fetch(0, "source", &movie, async { Ok(Some(title.clone())) });
        assert_eq!(hit.await.unwrap(), Some(title.clone()));
        assert!(
            policies
                .fetch(0, "source", &absent, async { Ok(None) })
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            policies
                .fetch(0, "source", &absent, async {
                    panic!("miss should be retained")
                })
                .await
                .unwrap()
                .is_none()
        );
        advance(ONE_SECOND).await;
        assert_eq!(
            policies
                .fetch(0, "source", &absent, async { Ok(Some(title.clone())) })
                .await
                .unwrap(),
            Some(title.clone())
        );
        assert_eq!(
            policies
                .fetch(0, "source", &movie, async {
                    panic!("hit should still be retained")
                })
                .await
                .unwrap(),
            Some(title)
        );
        advance(ONE_SECOND * 4).await;
        assert!(
            policies
                .fetch(0, "source", &movie, async { Ok(None) })
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn lru_uses_full_query_and_provider_registration() {
        let policies = Policies::new(
            Some(CachePolicy::new(capacity(2), ONE_SECOND * 5)),
            RequestLimits::new(),
        );
        let first = Query::movie("Film").language("en");
        let second = first.clone().language("zh-CN");
        let first_title = metadata("Film");
        let second_title = metadata("电影");
        let third_title = metadata("First in another provider");
        for (provider, query, value) in [(0, &first, &first_title), (0, &second, &second_title)] {
            let outcome = policies
                .fetch(provider, "shared-name", query, async {
                    Ok(Some(value.clone()))
                })
                .await
                .unwrap();
            assert_eq!(outcome.as_ref(), Some(value));
        }
        assert_eq!(
            policies
                .fetch(0, "shared-name", &first, async {
                    panic!("English result is cached")
                })
                .await
                .unwrap(),
            Some(first_title.clone())
        );
        assert_eq!(
            policies
                .fetch(1, "shared-name", &first, async {
                    Ok(Some(third_title.clone()))
                })
                .await
                .unwrap(),
            Some(third_title)
        );
        assert_eq!(
            policies
                .fetch(0, "shared-name", &first, async {
                    panic!("the touched entry must remain")
                })
                .await
                .unwrap(),
            Some(first_title)
        );
        assert!(
            policies
                .fetch(0, "shared-name", &second, async { Ok(None) })
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn concurrent_lookup_shares_a_miss_without_retaining_it() {
        let policies = Policies::new(
            Some(CachePolicy::new(capacity(2), ONE_SECOND)),
            RequestLimits::new(),
        );
        let request = Query::movie("Film");
        let (release, ready) = oneshot::channel();
        let leader = policies.fetch(0, "source", &request, async {
            ready.await.unwrap();
            Ok(None)
        });
        let mut follower = std::pin::pin!(policies.fetch(0, "source", &request, async {
            panic!("simultaneous requests should share this miss")
        }));
        let (first, second) = futures::join!(leader, async {
            assert!(futures::poll!(follower.as_mut()).is_pending());
            release.send(()).unwrap();
            follower.await
        });
        assert!(first.unwrap().is_none());
        assert!(second.unwrap().is_none());
        let result = policies
            .fetch(0, "source", &request, async {
                Ok(Some(metadata("Now found")))
            })
            .await
            .unwrap();
        assert_eq!(result.unwrap().title, "Now found");
    }

    #[tokio::test]
    async fn provider_errors_and_cancelled_leaders_release_waiters() {
        let policies = Policies::new(
            Some(CachePolicy::new(capacity(2), ONE_SECOND)),
            RequestLimits::new(),
        );
        let request = Query::movie("Film");
        let (release, ready) = oneshot::channel();
        let first = policies.fetch(0, "source", &request, async {
            ready.await.unwrap();
            Err(Error::Status(503))
        });
        let mut retry = std::pin::pin!(policies.fetch(0, "source", &request, async {
            Ok(Some(metadata("Retried")))
        }));
        let (error, retried) = futures::join!(first, async {
            assert!(futures::poll!(retry.as_mut()).is_pending());
            release.send(()).unwrap();
            retry.await
        });
        assert!(matches!(error, Err(Error::Status(503))));
        assert_eq!(retried.unwrap().unwrap().title, "Retried");

        let request = Query::movie("Cancelled");
        let mut leader = Box::pin(policies.fetch(0, "source", &request, pending()));
        assert!(futures::poll!(leader.as_mut()).is_pending());
        let mut follower = std::pin::pin!(policies.fetch(0, "source", &request, async {
            Ok(Some(metadata("Recovered")))
        }));
        assert!(futures::poll!(follower.as_mut()).is_pending());
        drop(leader);
        assert_eq!(follower.await.unwrap().unwrap().title, "Recovered");
        let cache = policies.cache.as_ref().unwrap().state.lock().unwrap();
        assert!(cache.active.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn pacing_and_global_limit_leave_other_provider_unblocked() {
        let policies = Policies::new(
            None,
            RequestLimits::new()
                .max_in_flight(capacity(1))
                .min_interval("slow", ONE_SECOND * 3),
        );
        let start = Instant::now();
        let live = AtomicUsize::new(0);
        let slow = policies.search("slow", async {
            assert_eq!(live.fetch_add(1, Ordering::SeqCst), 0);
            sleep(ONE_SECOND).await;
            assert_eq!(live.fetch_sub(1, Ordering::SeqCst), 1);
            Ok(())
        });
        let queued = policies.search("slow", async {
            assert_eq!(live.fetch_add(1, Ordering::SeqCst), 0);
            assert!(start.elapsed() >= ONE_SECOND * 3);
            live.fetch_sub(1, Ordering::SeqCst);
            Ok(())
        });
        let independent = policies.search("other", async {
            assert_eq!(live.fetch_add(1, Ordering::SeqCst), 0);
            assert_eq!(start.elapsed(), ONE_SECOND);
            live.fetch_sub(1, Ordering::SeqCst);
            Ok(())
        });
        let (slow, queued, independent) = futures::join!(slow, queued, independent);
        slow.unwrap();
        queued.unwrap();
        independent.unwrap();
    }

    #[tokio::test]
    async fn cached_results_bypass_limits_and_cancelled_calls_release_permits() {
        let policies = Policies::new(
            Some(CachePolicy::new(capacity(2), ONE_SECOND * 30)),
            RequestLimits::new().max_in_flight(capacity(1)),
        );
        let request = Query::movie("Cached");
        policies
            .fetch(0, "source", &request, async {
                Ok(Some(metadata("Cached")))
            })
            .await
            .unwrap();
        let mut running = Box::pin(policies.search("other", pending::<Result<()>>()));
        assert!(futures::poll!(running.as_mut()).is_pending());
        let cached = policies.fetch(0, "source", &request, async {
            panic!("cache hit cannot call the provider")
        });
        let mut cached = std::pin::pin!(cached);
        assert!(futures::poll!(cached.as_mut()).is_ready());
        let mut queued = std::pin::pin!(policies.search("next", async { Ok(()) }));
        assert!(futures::poll!(queued.as_mut()).is_pending());
        drop(running);
        queued.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_a_paced_waiter_does_not_reserve_a_future_start() {
        let policies = Policies::new(None, RequestLimits::new().min_interval("paced", ONE_SECOND));
        policies.search("paced", async { Ok(()) }).await.unwrap();
        let mut waiter = Box::pin(policies.search("paced", pending::<Result<()>>()));
        assert!(futures::poll!(waiter.as_mut()).is_pending());
        drop(waiter);
        let start = Instant::now();
        policies.search("paced", async { Ok(()) }).await.unwrap();
        assert_eq!(start.elapsed(), ONE_SECOND);
    }
}
