//! Stable, field-level priorities for combining provider results.
use crate::{ExternalIds, MediaMetadata};
use std::collections::HashMap;

/// 可单独配置来源优先级的字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// Display title.
    Title,
    /// Synopsis.
    Overview,
    /// Audience rating and its vote count.
    Rating,
    /// Poster URL.
    Poster,
    /// Backdrop URL.
    Backdrop,
    /// Genre labels.
    Genres,
    /// Cast credits.
    Cast,
}

/// 字段级优先级。未配置的字段按 provider 注册顺序。
#[derive(Debug, Clone, Default)]
pub struct FieldPolicy {
    map: HashMap<Field, Vec<String>>,
}

impl FieldPolicy {
    /// Use provider registration order for every field.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    /// 例：`prefer(Field::Overview, &["bangumi", "tmdb"])`
    #[must_use]
    pub fn prefer(mut self, field: Field, order: &[&str]) -> Self {
        self.map
            .insert(field, order.iter().map(|s| s.to_string()).collect());
        self
    }
    fn get(&self, f: Field) -> Option<&[String]> {
        self.map.get(&f).map(Vec::as_slice)
    }
}

fn order<'a>(
    items: &'a [MediaMetadata],
    policy: &FieldPolicy,
    f: Option<Field>,
) -> Vec<&'a MediaMetadata> {
    let mut v: Vec<&MediaMetadata> = items.iter().collect();
    if let Some(pref) = f.and_then(|f| policy.get(f)) {
        // sort_by_key 是稳定排序：不在优先列表里的保持原有顺序，排在后面
        v.sort_by_key(|m| {
            m.sources
                .first()
                .and_then(|s| pref.iter().position(|p| p == s))
                .unwrap_or(usize::MAX)
        });
    }
    v
}

fn first_str(v: &[&MediaMetadata], get: impl Fn(&MediaMetadata) -> &str) -> String {
    v.iter()
        .map(|m| get(m))
        .find(|s| !s.trim().is_empty())
        .unwrap_or("")
        .to_string()
}

fn first_opt<T>(v: &[&MediaMetadata], get: impl Fn(&MediaMetadata) -> Option<T>) -> Option<T> {
    v.iter().find_map(|m| get(m))
}

fn first_vec<T: Clone>(v: &[&MediaMetadata], get: impl Fn(&MediaMetadata) -> &[T]) -> Vec<T> {
    v.iter()
        .map(|m| get(m))
        .find(|x| !x.is_empty())
        .map(Vec::from)
        .unwrap_or_default()
}

/// 合并多个来源的结果：每个字段取优先级最高且非空的值。
/// `items` 的顺序就是默认优先级（先注册的先）。
#[must_use]
pub fn merge(items: Vec<MediaMetadata>, policy: &FieldPolicy) -> Option<MediaMetadata> {
    if items.is_empty() {
        return None;
    }
    let def = order(&items, policy, None);
    let title = order(&items, policy, Some(Field::Title));
    let overview = order(&items, policy, Some(Field::Overview));
    let rating = order(&items, policy, Some(Field::Rating));
    let poster = order(&items, policy, Some(Field::Poster));
    let backdrop = order(&items, policy, Some(Field::Backdrop));
    let genres = order(&items, policy, Some(Field::Genres));
    let cast = order(&items, policy, Some(Field::Cast));

    let mut out = MediaMetadata {
        kind: items[0].kind,
        ..Default::default()
    };
    out.title = first_str(&title, |m| &m.title);
    out.original_title = first_str(&def, |m| &m.original_title);
    out.series_title = first_opt(&def, |m| m.series_title.clone());
    out.overview = first_str(&overview, |m| &m.overview);
    out.tagline = first_str(&def, |m| &m.tagline);
    out.year = first_opt(&def, |m| m.year);
    out.release_date = first_opt(&def, |m| m.release_date.clone());
    out.runtime_minutes = first_opt(&def, |m| m.runtime_minutes);
    // 评分和票数必须来自同一个源，否则数字没有意义
    if let Some(m) = rating.iter().find(|m| m.rating.is_some()) {
        out.rating = m.rating;
        out.votes = m.votes;
    }
    out.genres = first_vec(&genres, |m| &m.genres);
    out.studios = first_vec(&def, |m| &m.studios);
    out.countries = first_vec(&def, |m| &m.countries);
    out.directors = first_vec(&def, |m| &m.directors);
    out.cast = first_vec(&cast, |m| &m.cast);
    out.poster = first_opt(&poster, |m| m.poster.clone());
    out.backdrop = first_opt(&backdrop, |m| m.backdrop.clone());
    out.season = first_opt(&def, |m| m.season);
    out.episode = first_opt(&def, |m| m.episode);
    out.ids = ExternalIds {
        tmdb: first_opt(&def, |m| m.ids.tmdb),
        imdb: first_opt(&def, |m| m.ids.imdb.clone()),
        tvdb: first_opt(&def, |m| m.ids.tvdb),
        bangumi: first_opt(&def, |m| m.ids.bangumi),
        douban: first_opt(&def, |m| m.ids.douban.clone()),
    };
    for m in &items {
        for s in &m.sources {
            if !out.sources.contains(s) {
                out.sources.push(s.clone());
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(src: &str, overview: &str, rating: Option<f32>) -> MediaMetadata {
        MediaMetadata {
            title: format!("title-{src}"),
            overview: overview.into(),
            rating,
            votes: rating.map(|_| 10),
            sources: vec![src.into()],
            ..Default::default()
        }
    }

    #[test]
    fn empty_fields_fall_through() {
        let m = merge(
            vec![item("tmdb", "", Some(8.0)), item("bangumi", "简介", None)],
            &FieldPolicy::new(),
        )
        .unwrap();
        assert_eq!(m.title, "title-tmdb");
        assert_eq!(m.overview, "简介");
        assert_eq!(m.rating, Some(8.0));
        assert_eq!(m.sources, vec!["tmdb", "bangumi"]);
    }

    #[test]
    fn per_field_preference() {
        let policy = FieldPolicy::new().prefer(Field::Overview, &["bangumi", "tmdb"]);
        let m = merge(
            vec![
                item("tmdb", "en text", None),
                item("bangumi", "中文简介", None),
            ],
            &policy,
        )
        .unwrap();
        assert_eq!(m.overview, "中文简介");
        assert_eq!(m.title, "title-tmdb");
    }
}
