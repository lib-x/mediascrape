//! Filename parsing for standalone movies, series and episodes.
use crate::{MediaKind, Query};
use regex::Regex;
use std::sync::LazyLock;

/// 文件名 -> 查询条件。想要更强的解析可以实现这个 trait 接入 `hunch` 等库。
pub trait FilenameParser: Send + Sync {
    /// Parse a video path or title, returning `None` when no title or ID is found.
    fn parse(&self, path: &str) -> Option<Query>;
}

static SE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[ ._\[(\-])(?:S(\d{1,2})[ ._\-]?E(\d{1,3})|(\d{1,2})x(\d{1,3}))(?:[^0-9]|$)",
    )
    .expect("season and episode pattern")
});
static CHINESE_EPISODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"第([0-9零〇一二两三四五六七八九十]{1,4})季(?:[ ._\-]*第([0-9零〇一二两三四五六七八九十]{1,4})[集话])?")
        .expect("Chinese season and episode pattern")
});
static ANIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s+-\s+(\d{1,3})(?:v\d+)?(?:\s|\[|$)").expect("anime episode pattern")
});
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:18[89]|19\d|20\d)\d").expect("release year pattern"));
static JUNK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[._ \[(\-](?:\d{3,4}[pi]|4k|uhd|blu[._ -]?ray|bd[._ -]?rip|web[._ -]?(?:dl|rip)|hdtv|dvdrip|x26[45]|h[._ -]?26[45]|hevc|remux|hdr|dolby[._ -]?vision)\b")
        .expect("release qualifier pattern")
});
static GROUP_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\[[^\]]+\]\s*").expect("release group pattern"));
static ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\[{(](tmdb|imdb|tvdb|bangumi|douban)(?:id)?[\s:=-]+(tt[0-9]{5,16}|[1-9][0-9]{0,15})[\]})]")
        .expect("external ID pattern")
});

fn chinese_number(value: &str) -> Option<u32> {
    fn digit(c: char) -> Option<u32> {
        Some(match c {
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
            _ => return None,
        })
    }
    if let Ok(number) = value.parse() {
        return Some(number);
    }
    if let Some((tens, ones)) = value.split_once('十') {
        let tens = if tens.is_empty() {
            1
        } else {
            digit(tens.chars().next()?)?
        };
        let ones = if ones.is_empty() {
            0
        } else {
            digit(ones.chars().next()?)?
        };
        return Some(tens * 10 + ones);
    }
    digit(value.chars().next()?)
}

const VIDEO_EXT: &[&str] = &[
    "mkv", "mp4", "avi", "ts", "m2ts", "wmv", "mov", "flv", "rmvb", "iso", "webm",
];

/// 基于正则的简易解析器，覆盖 `Title.Year.1080p...` 与 `Title.SxxEyy...` 两类常见命名。
#[derive(Debug, Default, Clone, Copy)]
pub struct SimpleParser;

impl FilenameParser for SimpleParser {
    fn parse(&self, path: &str) -> Option<Query> {
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let name = match file.rsplit_once('.') {
            Some((stem, ext)) if VIDEO_EXT.contains(&ext.to_ascii_lowercase().as_str()) => stem,
            _ => file,
        };
        let group = GROUP_PREFIX.find(name);
        let name = group
            .filter(|m| !name[m.end()..].trim().is_empty())
            .map_or(name, |m| &name[m.end()..]);
        let mut ids = crate::ExternalIds::default();
        let mut cut = JUNK.find(name).map_or(name.len(), |m| m.start());
        for captures in ID.captures_iter(name) {
            let [provider, id] = captures.extract().1;
            match provider.to_ascii_lowercase().as_str() {
                "tmdb" => ids.tmdb = id.parse().ok(),
                "tvdb" => ids.tvdb = id.parse().ok(),
                "bangumi" => ids.bangumi = id.parse().ok(),
                "douban" if id.as_bytes()[0].is_ascii_digit() => ids.douban = Some(id.into()),
                "imdb" if id.starts_with("tt") => ids.imdb = Some(id.into()),
                _ => continue,
            }
            cut = cut.min(captures.get(0)?.start());
        }
        let mut season = None;
        let mut episode = None;
        if let Some(c) = SE.captures(name) {
            season = c.get(1).or_else(|| c.get(3))?.as_str().parse().ok();
            episode = c.get(2).or_else(|| c.get(4))?.as_str().parse().ok();
            cut = cut.min(c.get(0)?.start());
        } else if let Some(c) = CHINESE_EPISODE.captures(name) {
            season = chinese_number(c.get(1)?.as_str());
            episode = c.get(2).and_then(|m| chinese_number(m.as_str()));
            cut = cut.min(c.get(0)?.start());
        } else if group.is_some()
            && let Some(c) = ANIME.captures(name)
        {
            season = Some(1);
            episode = c.get(1)?.as_str().parse().ok();
            cut = cut.min(c.get(0)?.start());
        }
        let year = YEAR
            .find_iter(&name[..cut])
            .filter(|m| {
                let before = &name[..m.start()];
                before.chars().any(char::is_alphanumeric)
                    && !before.ends_with(|c: char| c.is_ascii_alphanumeric())
                    && !name[m.end()..].starts_with(|c: char| c.is_ascii_alphanumeric())
            })
            .last();
        if let Some(year) = year {
            cut = year.start();
        }
        let title = name[..cut]
            .trim_matches(|c: char| c.is_whitespace() || "._-([{（【)]}）】".contains(c))
            .replace(['.', '_'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if title.is_empty() && ids == crate::ExternalIds::default() {
            return None;
        }
        let kind = match (season, episode) {
            (Some(_), Some(_)) => MediaKind::Episode,
            (Some(_), None) => MediaKind::Series,
            _ => MediaKind::Movie,
        };
        let mut q = Query::new(kind, title);
        q.year = year.and_then(|m| m.as_str().parse().ok());
        q.season = season;
        q.episode = episode;
        q.ids = ids;
        Some(q)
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
