//! Queries and provider-neutral media metadata.
use serde::{Deserialize, Serialize};

/// The catalogue entity requested or returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MediaKind {
    /// A feature or other standalone work.
    #[default]
    Movie,
    /// A television series as a whole.
    Series,
    /// A specific episode belonging to a series.
    Episode,
}

/// 各站点的外部 ID，用于跨源关联和精确匹配（填了就跳过搜索）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExternalIds {
    /// TMDB record ID. Episode queries accept the series ID here.
    pub tmdb: Option<u64>,
    /// IMDb title identifier, including the `tt` prefix.
    pub imdb: Option<String>,
    /// TheTVDB series ID.
    pub tvdb: Option<u64>,
    /// Bangumi subject ID.
    pub bangumi: Option<u64>,
    /// Douban subject ID.
    pub douban: Option<String>,
}

/// 查询条件。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Query {
    /// Movie, series, or individual episode.
    pub kind: MediaKind,
    /// Display or lookup title.
    pub title: String,
    /// Year of release or first broadcast, when known.
    pub year: Option<u16>,
    /// Season number for an episode, including zero for specials.
    pub season: Option<u32>,
    /// Episode number within the season.
    pub episode: Option<u32>,
    /// BCP-47，如 "zh-CN"、"en-US"
    pub language: String,
    /// Provider-specific IDs available for this work.
    pub ids: ExternalIds,
}

impl Query {
    /// Construct a query using the default `zh-CN` language.
    #[must_use]
    pub fn new(kind: MediaKind, title: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            year: None,
            season: None,
            episode: None,
            language: "zh-CN".into(),
            ids: ExternalIds::default(),
        }
    }
    /// Construct a movie query.
    #[must_use]
    pub fn movie(title: impl Into<String>) -> Self {
        Self::new(MediaKind::Movie, title)
    }
    /// Construct a series query.
    #[must_use]
    pub fn series(title: impl Into<String>) -> Self {
        Self::new(MediaKind::Series, title)
    }
    /// Construct an episode query using the title of its series.
    #[must_use]
    pub fn episode(title: impl Into<String>, season: u32, episode: u32) -> Self {
        let mut q = Self::new(MediaKind::Episode, title);
        q.season = Some(season);
        q.episode = Some(episode);
        q
    }
    /// Constrain title search to the specified release year.
    #[must_use]
    pub fn year(mut self, y: u16) -> Self {
        self.year = Some(y);
        self
    }
    /// Request localized catalogue data where available.
    #[must_use]
    pub fn language(mut self, l: impl Into<String>) -> Self {
        self.language = l.into();
        self
    }
    /// Prefer these explicit IDs over title matching where supported.
    #[must_use]
    pub fn ids(mut self, ids: ExternalIds) -> Self {
        self.ids = ids;
        self
    }
}

/// A credited person associated with the work.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    /// The person’s credited name.
    pub name: String,
    /// 角色名（演员）或职位
    pub role: Option<String>,
    /// Portrait URL supplied by the provider.
    pub photo: Option<String>,
}

/// 统一的元数据结构。字符串为空 / Option 为 None / Vec 为空 都表示“该源没有这项”，合并时会被下一个源补上。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaMetadata {
    /// Movie, series, or individual episode.
    pub kind: MediaKind,
    /// Display or lookup title.
    pub title: String,
    /// Original-language title.
    pub original_title: String,
    /// 仅 Episode：所属剧集名
    pub series_title: Option<String>,
    /// Plot or programme synopsis.
    pub overview: String,
    /// Short promotional text.
    pub tagline: String,
    /// Year of release or first broadcast, when known.
    pub year: Option<u16>,
    /// ISO 日期 "YYYY-MM-DD"
    pub release_date: Option<String>,
    /// Runtime in minutes.
    pub runtime_minutes: Option<u32>,
    /// Average audience score on a scale of ten.
    pub rating: Option<f32>,
    /// Number of votes used for the associated rating.
    pub votes: Option<u32>,
    /// Genre names supplied by the provider.
    pub genres: Vec<String>,
    /// Production studio names.
    pub studios: Vec<String>,
    /// Production country names or codes.
    pub countries: Vec<String>,
    /// Credited directors.
    pub directors: Vec<String>,
    /// Credited performers and their roles.
    pub cast: Vec<Person>,
    /// Poster image URL.
    pub poster: Option<String>,
    /// Backdrop or episode still URL.
    pub backdrop: Option<String>,
    /// Season number for an episode, including zero for specials.
    pub season: Option<u32>,
    /// Episode number within the season.
    pub episode: Option<u32>,
    /// Provider-specific IDs available for this work.
    pub ids: ExternalIds,
    /// 贡献了数据的 provider 名，按优先级排序
    pub sources: Vec<String>,
}

/// A catalogue candidate that the caller can display or select for a later lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CandidateHit {
    /// Stable provider name used in search reports and field priorities.
    pub provider: &'static str,
    /// ID in the provider's own catalogue.
    pub id: String,
    /// Kind of the catalogue entry. A series result can identify the parent of an episode.
    pub kind: MediaKind,
    /// Main display title.
    pub title: String,
    /// Alternative or original-language title where available.
    pub alternate_title: Option<String>,
    /// Release year or first-air year where available.
    pub year: Option<u16>,
    /// Poster image URL.
    pub poster: Option<String>,
}

impl CandidateHit {
    /// Create a candidate with the fields required to identify it in its catalogue.
    #[must_use]
    pub fn new(
        provider: &'static str,
        id: impl Into<String>,
        kind: MediaKind,
        title: impl Into<String>,
    ) -> Self {
        Self {
            provider,
            id: id.into(),
            kind,
            title: title.into(),
            alternate_title: None,
            year: None,
            poster: None,
        }
    }
}

#[cfg(any(feature = "linked-ids", feature = "tmdb", feature = "douban"))]
pub(crate) fn valid_imdb_id(id: &str) -> bool {
    id.strip_prefix("tt").is_some_and(|suffix| {
        (5..=16).contains(&suffix.len()) && suffix.bytes().all(|byte| byte.is_ascii_digit())
    })
}

#[cfg(any(feature = "linked-ids", feature = "douban"))]
pub(crate) fn valid_douban_id(id: &str) -> bool {
    (1..=16).contains(&id.len())
        && !id.starts_with('0')
        && id.bytes().all(|byte| byte.is_ascii_digit())
}
