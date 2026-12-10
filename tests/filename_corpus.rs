//! Neutral fixtures exercise naming patterns observed in upstream filename parsers.
#![cfg(feature = "filename")]

use mediascrape::{MediaKind, ParsedFilename, SimpleParser};

fn parse(path: &str) -> ParsedFilename {
    SimpleParser
        .parse_filename(path)
        .unwrap_or_else(|| panic!("could not parse {path:?}"))
}

#[test]
fn consecutive_episode_markers_and_ranges() {
    // Sonarr MultiEpisodeParserFixture.cs, commit 5c6c271, tests compact, repeated and range forms.
    // https://github.com/Sonarr/Sonarr/blob/5c6c271fdabaf3f6dda17511672f1f2ad7596ec5/src/NzbDrone.Core.Test/ParserTests/MultiEpisodeParserFixture.cs
    for (path, title, season, episodes) in [
        (
            "Review.Series.S07E22E23.720p.HDTV.x264.mkv",
            "Review Series",
            7,
            &[22, 23][..],
        ),
        (
            "Castle.Show.S03E01.S03E02.720p.HDTV.mkv",
            "Castle Show",
            3,
            &[1, 2][..],
        ),
        (
            "Reel.House.2x04.2x05.720p.BluRay.mkv",
            "Reel House",
            2,
            &[4, 5][..],
        ),
        (
            "Evening.Workshop.S02E03-04-05.720p.BluRay.mkv",
            "Evening Workshop",
            2,
            &[3, 4, 5][..],
        ),
        (
            "River.Guide.S01E05-E08.1080p.WEB-DL.mkv",
            "River Guide",
            1,
            &[5, 6, 7, 8][..],
        ),
    ] {
        let parsed = parse(path);
        assert_eq!(parsed.query.title, title, "{path}");
        assert_eq!(parsed.query.kind, MediaKind::Episode, "{path}");
        assert_eq!(parsed.query.season, Some(season), "{path}");
        assert_eq!(parsed.query.episode, episodes.first().copied(), "{path}");
        assert_eq!(parsed.episodes, episodes, "{path}");
    }
}

#[test]
fn broadcast_dates_and_numeric_titles() {
    // Sonarr DailyEpisodeParserFixture.cs, commit 5c6c271, accepts dates separated by dots,
    // spaces and hyphens, without removing a year at the start of the series title.
    // https://github.com/Sonarr/Sonarr/blob/5c6c271fdabaf3f6dda17511672f1f2ad7596ec5/src/NzbDrone.Core.Test/ParserTests/DailyEpisodeParserFixture.cs
    for (path, title) in [
        (
            "2020.Review.Series.2024.02.29.HDTV.mkv",
            "2020 Review Series",
        ),
        (
            "Review Series - 2024-02-29 - Issue [720p].mp4",
            "Review Series",
        ),
    ] {
        let parsed = parse(path);
        assert_eq!(parsed.query.title, title, "{path}");
        assert_eq!(parsed.air_date.as_deref(), Some("2024-02-29"), "{path}");
        assert!(parsed.episodes.is_empty(), "{path}");
    }
    for path in [
        "Review.Series.2023.02.29.HDTV.mkv",
        "Review.Series.2024.04.31.HDTV.mkv",
        "Review.Series.2024.13.01.HDTV.mkv",
    ] {
        assert_eq!(parse(path).air_date, None, "{path}");
    }
    let film = parse("1917.2019.2160p.BluRay.mkv");
    assert_eq!(film.query.title, "1917");
    assert_eq!(film.query.year, Some(2019));
    assert_eq!(film.query.kind, MediaKind::Movie);
}

#[test]
fn structural_parent_supplies_series_title() {
    // Radarr ParseMoviePath and Jellyfin's SeasonPathParser show how to recover path context.
    // https://github.com/Radarr/Radarr/blob/141086f34765a68170cf1a5b3c6cbdb236431f93/src/NzbDrone.Core/Parser/Parser.cs#L153
    // https://github.com/jellyfin/jellyfin/blob/8cee3f045c1e67744674b7b650be0aab0a410012/Emby.Naming/TV/SeasonPathParser.cs
    let season = parse("Research Show (2022)/Season 02/04.mkv");
    assert_eq!(season.query.title, "Research Show");
    assert_eq!(season.query.year, Some(2022));
    assert_eq!(season.query.season, Some(2));
    assert_eq!(season.query.episode, Some(4));

    let special = parse("Research Show (2022)/Specials/01 - Commentary.mkv");
    assert_eq!(special.query.title, "Research Show");
    assert_eq!(special.query.season, Some(0));
    assert_eq!(special.query.episode, Some(1));
    assert_eq!(special.query.kind, MediaKind::Episode);
}

#[test]
fn ordinary_words_and_language_names_can_belong_to_titles() {
    // The TypeScript parser guards ambiguous title boundaries using position and context.
    // https://github.com/scttcper/video-filename-parser/blob/919931fc83a7f228b58a7ab919457752b5ddcdbe/src/title/boundaries.ts
    for (path, title, year) in [
        ("The.Web.2019.1080p.WEB-DL.mkv", "The Web", 2019),
        ("The.Screener.2018.1080p.WEB-DL.mkv", "The Screener", 2018),
        (
            "A.Guide.To.The.Greek.2010.1080p.mkv",
            "A Guide To The Greek",
            2010,
        ),
    ] {
        let parsed = parse(path);
        assert_eq!(parsed.query.title, title, "{path}");
        assert_eq!(parsed.query.year, Some(year), "{path}");
        assert_eq!(parsed.resolution.as_deref(), Some("1080p"), "{path}");
    }
}

#[test]
fn anime_preserves_japanese_counters_and_fractional_numbers() {
    // anitopy keeps 07.5 in its fixture instead of looking up regular episode 7.
    // https://github.com/igorcmoura/anitopy/blob/1a151905087c99e60bc6915fcd86c2e7fdd247e0/tests/fixtures/table.py#L1412
    let numbered = parse("[Archive] 海の物語 第07話 [1080p].mkv");
    assert_eq!(numbered.query.title, "海の物語");
    assert_eq!(numbered.query.episode, Some(7));
    assert_eq!(numbered.release_group.as_deref(), Some("Archive"));

    let absolute = parse("[Archive] Garden Voyage - 012v2 [1080p].mkv");
    assert_eq!(absolute.query.title, "Garden Voyage");
    assert_eq!(absolute.absolute_episode, Some(12));
    assert_eq!(absolute.fractional_episode, None);

    let fractional = parse("[Archive] Garden Voyage - 07.5 - Bonus [1080p].mkv");
    assert_eq!(fractional.query.title, "Garden Voyage");
    assert_eq!(fractional.fractional_episode.as_deref(), Some("07.5"));
    assert_eq!(fractional.absolute_episode, None);
    assert_eq!(fractional.query.episode, None);
}
