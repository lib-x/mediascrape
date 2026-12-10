//! Parse release names and show paths into provider queries and filename-derived details.
use crate::{ExternalIds, MediaKind, Query};
use regex::Regex;
use std::sync::LazyLock;

/// Extract the metadata query for a file or directory name.
pub trait FilenameParser: Send + Sync {
    /// Return `None` when the path has neither a usable title nor an external ID.
    fn parse(&self, path: &str) -> Option<Query>;
}

/// Filename information independent of upstream catalogue metadata.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ParsedFilename {
    /// Query for the work or the first episode in a multi-episode file.
    pub query: Query,
    /// All episode numbers explicitly given for the query's season.
    pub episodes: Vec<u32>,
    /// Absolute episode number from an anime-style name, when present.
    pub absolute_episode: Option<u32>,
    /// Fractional anime episode as written, for example `07.5`.
    pub fractional_episode: Option<String>,
    /// Release source, codecs and edition as advertised in the filename.
    pub release: ReleaseHints,
    /// Broadcast date from a date-based episode name, formatted as `YYYY-MM-DD`.
    pub air_date: Option<String>,
    /// Leading release-group label, when present.
    pub release_group: Option<String>,
    /// Declared release resolution, such as `1080p` or `2160p`.
    pub resolution: Option<String>,
}

/// Technical attributes advertised in the filename. Verify them before using them for playback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReleaseHints {
    /// Media container extension without the leading dot.
    pub container: Option<String>,
    /// Source marker such as `BluRay` or `WEB-DL`.
    pub source: Option<String>,
    /// Video codec marker such as `x265`.
    pub video_codec: Option<String>,
    /// Audio codec marker such as `TrueHD`.
    pub audio_codec: Option<String>,
    /// Dynamic range marker such as `HDR10+` or `Dolby Vision`.
    pub dynamic_range: Option<String>,
    /// Edition modifier such as `Extended Cut`.
    pub edition: Option<String>,
    /// Fansub release revision from an explicit `vN` episode suffix.
    pub version: Option<u16>,
}

static SE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[ ._\[(\-])(?:s(\d{1,2})[ ._\-]*e|(\d{1,2})x)(\d{1,3})(?:$|[^0-9a-z]|[ex]\d)",
    )
    .expect("season and episode pattern")
});
static EP_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[ ._]*(?P<range>-?[ ._]*)(?:(?:s(?P<s>\d{1,2})e|(?P<x>\d{1,2})x|[ex])(?P<explicit>\d{1,3})|(?P<bare>\d{1,3}))(?:$|[^0-9a-z]|[ex]\d)")
        .expect("episode suffix pattern")
});
static CHINESE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"第([0-9零〇一二两三四五六七八九十百千]{1,6})([季集话話])")
        .expect("Chinese season and episode pattern")
});
static BARE_EP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:ep(?:isode)?|e)[ ._\-]*)?\[?(\d{1,4})\]?(?:v\d+)?(?:$|[ ._\[\-])")
        .expect("episode-only pattern")
});
static SPECIALS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:specials?|extras|特别篇|特別篇|番外)(?:$|[ ._\-])")
        .expect("specials folder pattern")
});
static SPECIAL_EP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\[\-])(?:special|番外|特别篇|特別篇)[ ._\-]*(\d{1,3})(?:$|[^0-9a-z])")
        .expect("special episode pattern")
});
static SEASON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\[\-])(?:season[ ._\-]*|s)(\d{1,2})(?:$|[^0-9a-z])")
        .expect("standalone season pattern")
});
static ANIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s+(?:-\s+|#)(\d{1,4}(?:\.5)?)(?:v(\d{1,4}))?(?:\s|\[|$)")
        .expect("anime episode pattern")
});
static BRACKET_ANIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*\[(\d{1,4}(?:\.5)?)(?:v(\d{1,4}))?\](?:\s|\[|$)")
        .expect("bracket episode pattern")
});
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[ ._\[(\-])((?:19|20)\d{2})[ ._\-](\d{2})[ ._\-](\d{2})(?:$|[^0-9a-z])")
        .expect("broadcast date pattern")
});
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:18[89]|19\d|20\d)\d").expect("release year pattern"));
static JUNK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(r"(?i)(?:^|[._ \[(\-])(?:\d{3,4}[pi]|4k|uhd|blu[._ -]?ray|bd[._ -]?(?:rip|remux)|",
        r"web[._ -]?(?:dl|rip)|hdtv|dvd[._ -]?rip|x26[45]|h[._ -]?26[45]|av1|hevc|remux|hdr(?:10)?|",
        r"dolby[._ -]?vision|dts[._ -]?hd|truehd|ddp?[._ -]?[257]\.[01])(?:$|[^0-9a-z])"))
        .expect("release qualifier pattern")
});
static RESOLUTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[._ \[(\-])(4320p|2160p|1440p|1080[pi]|720p|576p|480p|4k|8k)(?:$|[^0-9a-z])",
    )
    .expect("resolution pattern")
});
static TECHNICAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(r"(?i)(?:^|[._ \[(\-])(?:",
        r"(?P<source>blu[._ -]?ray|bd[._ -]?(?:rip|remux)|web[._ -]?(?:dl|rip)|hdtv|dvd[._ -]?rip|remux)|",
        r"(?P<video>x26[45]|h[._ -]?26[45]|av1|hevc|xvid|divx|vp[89])|",
        r"(?P<audio>dts[._ -]?hd(?:[._ -]?ma)?|dts|truehd|atmos|ddp?[._ -]?[257]\.[01]|aac(?:2\.0)?|flac|opus|ac3|eac3)|",
        r"(?P<range>dolby[._ -]?vision|hdr10\+|hdr10|hdr|hlg)|",
        r"(?P<edition>director'?s[._ -]+cut|extended[._ -]+cut|theatrical[._ -]+cut|",
        r"final[._ -]+cut|criterion[._ -]+collection|unrated[._ -]+edition))(?:$|[^0-9a-z])"))
        .expect("technical release markers")
});
static GROUP_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-([A-Za-z][A-Za-z0-9]+)$").expect("technical release group suffix")
});
static GROUP_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\[([^\]]+)\]\s*").expect("release group pattern"));
static ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\[{(](tmdb|imdb|tvdb|bangumi|douban)(?:id)?[\s:._=-]+(tt[0-9]{5,16}|[1-9][0-9]{0,15})[\]})]")
        .expect("external ID pattern")
});
const VIDEO_EXT: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "ts", "mts", "m2ts", "wmv", "mov", "flv", "rmvb", "rm", "iso",
    "webm", "mpg", "mpeg", "ogv", "vob",
];

fn chinese_number(value: &str) -> Option<u32> {
    if let Ok(number) = value.parse() {
        return Some(number);
    }
    let mut digits = 0u32;
    let mut total = 0u32;
    let mut previous_unit = 10_000;
    for c in value.chars() {
        let digit = match c {
            '〇' | '零' => 0,
            '一' => 1,
            '二' | '两' => 2,
            '三' => 3,
            '四' => 4,
            '五' => 5,
            '六' => 6,
            '七' => 7,
            '八' => 8,
            '九' => 9,
            '十' | '百' | '千' => {
                let unit = match c {
                    '十' => 10,
                    '百' => 100,
                    _ => 1000,
                };
                if unit >= previous_unit {
                    return None;
                }
                total = total.checked_add(digits.max(1).checked_mul(unit)?)?;
                previous_unit = unit;
                digits = 0;
                continue;
            }
            _ => return None,
        };
        digits = digits.checked_mul(10)?.checked_add(digit)?;
    }
    total.checked_add(digits)
}

fn normalized_name(name: &str) -> String {
    name.chars()
        .map(|ch| match ch {
            '０'..='９' => char::from(b'0' + (u32::from(ch) - u32::from('０')) as u8),
            '：' => ':',
            '［' | '【' => '[',
            '］' | '】' => ']',
            '－' => '-',
            '．' => '.',
            '　' => ' ',
            _ => ch,
        })
        .collect()
}

fn year_and_title(name: &str, cut: usize) -> (Option<u16>, String) {
    let name = &name[..cut];
    let year = YEAR
        .find_iter(name)
        .filter(|m| {
            let before = &name[..m.start()];
            before.chars().any(char::is_alphanumeric)
            && !before.ends_with(|c: char| c.is_ascii_alphanumeric())
            && !name[m.end()..].starts_with(|c: char| c.is_ascii_alphanumeric())
            // Year ranges in discographies or collections aren't release years.
            && !name[m.end()..].strip_prefix('-').is_some_and(|after| {
                after.get(..4).is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
            })
            && !before.strip_suffix('-').is_some_and(|prefix| {
                prefix.as_bytes().iter().rev().take_while(|b| b.is_ascii_digit()).count() == 4
            })
        })
        .last();
    let stem = year.map_or(name, |year| &name[..year.start()]);
    let title = stem
        .trim_matches(|c: char| c.is_whitespace() || "._-([{（【)]}）】".contains(c))
        .replace(['.', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (year.and_then(|year| year.as_str().parse().ok()), title)
}

fn identifiers(name: &str, cut: &mut usize) -> ExternalIds {
    let mut keys: [Option<String>; 5] = std::array::from_fn(|_| None);
    let mut conflicting = [false; 5];
    for capture in ID.captures_iter(name) {
        let [provider, value] = capture.extract().1;
        let imdb = value.as_bytes()[0].is_ascii_alphabetic();
        let index = match provider.to_ascii_lowercase().as_str() {
            "tmdb" if !imdb => 0,
            "imdb" if imdb => 1,
            "tvdb" if !imdb => 2,
            "bangumi" if !imdb => 3,
            "douban" if !imdb => 4,
            _ => continue,
        };
        let id = value.to_ascii_lowercase();
        if keys[index].as_ref().is_some_and(|old| old != &id) {
            conflicting[index] = true;
        }
        keys[index] = Some(id);
        if let Some(marker) = capture.get(0) {
            *cut = (*cut).min(marker.start());
        }
    }
    for (key, conflict) in keys.iter_mut().zip(conflicting) {
        if conflict {
            *key = None;
        }
    }
    let [tmdb, imdb, tvdb, bangumi, douban] = keys;
    ExternalIds {
        tmdb: tmdb.and_then(|id| id.parse().ok()),
        imdb,
        tvdb: tvdb.and_then(|id| id.parse().ok()),
        bangumi: bangumi.and_then(|id| id.parse().ok()),
        douban,
    }
}

#[derive(Default)]
struct EpisodeInfo {
    season: Option<u32>,
    episodes: Vec<u32>,
    absolute: Option<u32>,
    fractional: Option<String>,
    version: Option<u16>,
    date: Option<String>,
}

fn numbered_episodes(name: &str, cut: &mut usize) -> Option<EpisodeInfo> {
    let c = SE.captures(name)?;
    let season = c.get(1).or_else(|| c.get(2))?.as_str().parse().ok()?;
    let first = c.get(3)?;
    let mut episodes = vec![first.as_str().parse().ok()?];
    let mut offset = first.end();
    while let Some(tail) = EP_SUFFIX.captures(&name[offset..]) {
        let is_range = tail["range"].contains('-');
        let next = tail
            .name("explicit")
            .or_else(|| is_range.then(|| tail.name("bare")).flatten());
        let Some(next) = next else { break };
        if tail
            .name("s")
            .or_else(|| tail.name("x"))
            .is_some_and(|value| value.as_str().parse::<u32>() != Ok(season))
        {
            break;
        }
        let end: u32 = next.as_str().parse().ok()?;
        let prior = episodes.last().copied()?;
        if is_range {
            if end <= prior || end - prior > 100 {
                break;
            }
            episodes.extend(prior + 1..=end);
        } else if !episodes.contains(&end) {
            episodes.push(end);
        }
        offset += next.end();
    }
    *cut = (*cut).min(c.get(0)?.start());
    Some(EpisodeInfo {
        season: Some(season),
        episodes,
        ..Default::default()
    })
}

fn chinese_episode(name: &str, cut: &mut usize) -> Option<EpisodeInfo> {
    let mut info = EpisodeInfo::default();
    let mut matched = false;
    for c in CHINESE.captures_iter(name) {
        let number = chinese_number(c.get(1)?.as_str())?;
        if &c[2] == "季" {
            info.season = Some(number);
        } else {
            info.episodes.push(number);
        }
        *cut = (*cut).min(c.get(0)?.start());
        matched = true;
    }
    matched.then_some(info)
}

fn date_episode(name: &str, cut: &mut usize) -> Option<EpisodeInfo> {
    let c = DATE.captures(name)?;
    let year: u32 = c[1].parse().ok()?;
    let month: usize = c[2].parse().ok()?;
    let day: u32 = c[3].parse().ok()?;
    let february =
        if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) {
            29
        } else {
            28
        };
    let days =
        *[31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31].get(month.checked_sub(1)?)?;
    if !(1..=days).contains(&day) {
        return None;
    }
    *cut = (*cut).min(c.get(0)?.start());
    Some(EpisodeInfo {
        date: Some(format!("{year:04}-{month:02}-{day:02}")),
        ..Default::default()
    })
}

fn group_part(name: &str) -> Option<regex::Captures<'_>> {
    let group = GROUP_PREFIX.captures(name)?;
    let label = group.get(1)?.as_str();
    let marker = group.get(0)?;
    (!name[marker.end()..].trim().is_empty()
        && !label.bytes().all(|b| b.is_ascii_digit())
        && !ID.is_match(marker.as_str())
        && !JUNK.is_match(marker.as_str()))
    .then_some(group)
}

fn unpack_season_folder(name: &str) -> Option<u32> {
    if SPECIALS.is_match(name) {
        return Some(0);
    }
    let mut cut = name.len();
    let season = chinese_episode(name, &mut cut)
        .filter(|info| info.episodes.is_empty())
        .and_then(|info| info.season);
    if cut == 0 && season.is_some() {
        return season;
    }
    let season = SEASON.captures(name)?;
    (season.get(0)?.start() == 0)
        .then(|| season[1].parse().ok())
        .flatten()
}

/// A rule-based parser for typical movie, TV, daily broadcast, and anime release names.
#[derive(Debug, Default, Clone, Copy)]
pub struct SimpleParser;

impl SimpleParser {
    /// Extract extended filename details and use parent folders for episode-only names.
    #[must_use]
    pub fn parse_filename(&self, path: &str) -> Option<ParsedFilename> {
        let mut parts = path
            .rsplit(['/', '\\'])
            .filter(|part| !part.trim().is_empty());
        let file = normalized_name(parts.next()?);
        let video = file.rsplit_once('.').filter(|(_, ext)| {
            VIDEO_EXT
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ext))
        });
        let (name, mut release) = match video {
            Some((stem, ext)) => (
                stem,
                ReleaseHints {
                    container: Some(ext.to_ascii_lowercase()),
                    ..Default::default()
                },
            ),
            None => (file.as_str(), ReleaseHints::default()),
        };
        let group = group_part(name);
        let name = group
            .as_ref()
            .and_then(|g| g.get(0))
            .map_or(name, |marker| &name[marker.end()..]);
        let mut release_group = group
            .as_ref()
            .and_then(|g| g.get(1))
            .map(|label| label.as_str().to_owned());
        let resolution = RESOLUTION
            .captures(name)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_ascii_lowercase());
        let mut cut = JUNK.find(name).map_or(name.len(), |m| m.start());
        let mut after = 0;
        while let Some(marker) = TECHNICAL.captures_at(name, after) {
            let found = marker.get(0)?;
            // Keep ordinary leading words such as “Remux” when no later context supports a release tag.
            if found.start() > 0 {
                for (key, value) in [
                    ("source", &mut release.source),
                    ("video", &mut release.video_codec),
                    ("audio", &mut release.audio_codec),
                    ("range", &mut release.dynamic_range),
                    ("edition", &mut release.edition),
                ] {
                    if value.is_none()
                        && let Some(tag) = marker.name(key)
                    {
                        *value = Some(tag.as_str().to_owned());
                        cut = cut.min(found.start());
                    }
                }
            }
            // Share the trailing delimiter with the next qualifier, e.g. WEB-DL.x265.TrueHD.
            after = found.end().saturating_sub(1).max(found.start() + 1);
            while !name.is_char_boundary(after) {
                after += 1;
            }
        }
        if release_group.is_none() && cut < name.len() {
            release_group = GROUP_SUFFIX
                .captures(&name[cut..])
                .and_then(|c| c.get(1))
                .filter(|m| !JUNK.is_match(&format!("-{}", m.as_str())))
                .map(|m| m.as_str().to_owned());
        }
        let mut ids = identifiers(name, &mut cut);
        let mut info = numbered_episodes(name, &mut cut)
            .or_else(|| chinese_episode(name, &mut cut))
            .or_else(|| date_episode(name, &mut cut))
            .unwrap_or_default();
        if info.season.is_none() && info.episodes.is_empty() && info.date.is_none() {
            if let Some(c) = SPECIAL_EP.captures(name) {
                info.season = Some(0);
                info.episodes.push(c[1].parse().ok()?);
                cut = cut.min(c.get(0)?.start());
            } else if let Some(c) = SEASON.captures(name) {
                info.season = c[1].parse().ok();
                cut = cut.min(c.get(0)?.start());
            } else if release_group.is_some()
                && let Some(c) = ANIME
                    .captures(name)
                    .or_else(|| BRACKET_ANIME.captures(name))
            {
                if c[1].contains('.') {
                    info.fractional = Some(c[1].to_owned());
                } else {
                    let number = c[1].parse().ok()?;
                    info.absolute = Some(number);
                    info.episodes.push(number);
                }
                info.version = c.get(2).and_then(|m| m.as_str().parse().ok());
                cut = cut.min(c.get(0)?.start());
            }
        }
        let (mut year, mut title) = year_and_title(name, cut);
        let parent = parts.next().map(normalized_name);
        let parent_season = parent.as_deref().and_then(unpack_season_folder);
        if let Some(marker) = BARE_EP.captures(name).and_then(|c| c.get(1))
            && let Ok(number) = marker.as_str().parse::<u32>()
            && (parent_season.is_some()
                || title.is_empty()
                || (parent.is_some()
                    && (name.starts_with(['e', 'E', '['])
                        || (marker.as_str().len() <= 3 && name.starts_with('0'))
                        || (name == marker.as_str() && marker.as_str().len() <= 2))))
            && info.episodes.is_empty()
            && info.date.is_none()
            && number < 1900
        {
            info.episodes.push(number);
            title.clear();
        }
        if title.is_empty()
            && (!info.episodes.is_empty()
                || info.date.is_some()
                || info.season.is_some()
                || info.fractional.is_some())
        {
            let show = if parent_season.is_some() {
                parts.next().map(normalized_name)
            } else {
                parent
            };
            if let Some(show) = show {
                let mut show_cut = show.len();
                let show_ids = identifiers(&show, &mut show_cut);
                if ids == ExternalIds::default() {
                    ids = show_ids;
                }
                let (show_year, show_title) = year_and_title(&show, show_cut);
                title = show_title;
                year = year.or(show_year);
            }
        }
        if title.is_empty() && ids == ExternalIds::default() {
            return None;
        }
        info.season = info
            .season
            .or(parent_season)
            .or_else(|| (!info.episodes.is_empty()).then_some(1));
        let kind = if info.episodes.is_empty() {
            if info.season.is_some() || info.date.is_some() || info.fractional.is_some() {
                MediaKind::Series
            } else {
                MediaKind::Movie
            }
        } else {
            MediaKind::Episode
        };
        let mut query = Query::new(kind, title);
        query.year = year;
        query.season = info.season;
        query.episode = info.episodes.first().copied();
        query.ids = ids;
        release.version = info.version;
        Some(ParsedFilename {
            query,
            episodes: info.episodes,
            absolute_episode: info.absolute,
            fractional_episode: info.fractional,
            release,
            air_date: info.date,
            release_group,
            resolution,
        })
    }
}

impl FilenameParser for SimpleParser {
    fn parse(&self, path: &str) -> Option<Query> {
        self.parse_filename(path).map(|parsed| parsed.query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localized_and_numeric_names() {
        for (file, title, year, season, episode) in [
            ("1917.2019.1080p.mkv", "1917", Some(2019), None, None),
            (
                "2001.A.Space.Odyssey.1968.BluRay.mkv",
                "2001 A Space Odyssey",
                Some(1968),
                None,
                None,
            ),
            (
                "流浪地球2（2023）.2160p.mp4",
                "流浪地球2",
                Some(2023),
                None,
                None,
            ),
            (
                "黑暗荣耀第二季第八集.mkv",
                "黑暗荣耀",
                None,
                Some(2),
                Some(8),
            ),
            ("Treme.1x03.HDTV.avi", "Treme", None, Some(1), Some(3)),
            (
                "[字幕组] 葬送的芙莉莲 - 07v2 [1080p].mkv",
                "葬送的芙莉莲",
                None,
                Some(1),
                Some(7),
            ),
        ] {
            let q = SimpleParser.parse(file).unwrap();
            assert_eq!(
                (q.title.as_str(), q.year, q.season, q.episode),
                (title, year, season, episode),
                "{file}"
            );
        }
        let q = SimpleParser.parse("月球 [douban-1292052].mp4").unwrap();
        assert_eq!(q.title, "月球");
        assert_eq!(q.ids.douban.as_deref(), Some("1292052"));
    }

    #[test]
    fn keeps_technical_hints_separate_from_lookup_title() {
        let parsed = SimpleParser
            .parse_filename(
                "Film.Name.2024.Extended.Cut.2160p.BluRay.x265.TrueHD.HDR10+-Studio.mkv",
            )
            .unwrap();
        assert_eq!(
            (parsed.query.title.as_str(), parsed.query.year),
            ("Film Name", Some(2024))
        );
        assert_eq!(parsed.release.container.as_deref(), Some("mkv"));
        assert_eq!(parsed.release.source.as_deref(), Some("BluRay"));
        assert_eq!(parsed.release.video_codec.as_deref(), Some("x265"));
        assert_eq!(parsed.release.audio_codec.as_deref(), Some("TrueHD"));
        assert_eq!(parsed.release.dynamic_range.as_deref(), Some("HDR10+"));
        assert_eq!(parsed.release.edition.as_deref(), Some("Extended.Cut"));
        assert_eq!(parsed.release_group.as_deref(), Some("Studio"));
    }

    #[test]
    fn conflicting_ids_do_not_erase_ids_from_other_sources() {
        let query = SimpleParser
            .parse("Moon [tmdb-123] [tmdb-456] [imdb-TT1182345] [douban-1292052].mkv")
            .unwrap();
        assert_eq!(query.title, "Moon");
        assert_eq!(query.ids.tmdb, None);
        assert_eq!(query.ids.imdb.as_deref(), Some("tt1182345"));
        assert_eq!(query.ids.douban.as_deref(), Some("1292052"));
    }

    #[test]
    fn movie() {
        let q = SimpleParser
            .parse("/media/The.Matrix.1999.1080p.BluRay.x264-GRP.mkv")
            .unwrap();
        assert_eq!(q.kind, MediaKind::Movie);
        assert_eq!(q.title, "The Matrix");
        assert_eq!(q.year, Some(1999));
    }

    #[test]
    fn episode() {
        let q = SimpleParser
            .parse("Breaking.Bad.S02E03.720p.HDTV.mkv")
            .unwrap();
        assert_eq!(q.kind, MediaKind::Episode);
        assert_eq!(q.title, "Breaking Bad");
        assert_eq!((q.season, q.episode), (Some(2), Some(3)));
    }

    #[test]
    fn group_prefix_and_year_in_parens() {
        let q = SimpleParser
            .parse("[Group] Spirited Away (2001) [1080p].mkv")
            .unwrap();
        assert_eq!(q.title, "Spirited Away");
        assert_eq!(q.year, Some(2001));
    }
}
