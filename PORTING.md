# Porting notes

The supplied project was already Rust. The areas compared with implementations in other languages are mapped below. No upstream code was copied.

| Reference behavior | Rust API | Regression coverage |
| --- | --- | --- |
| GuessIt-style filename title, year, and episode extraction | `FilenameParser::parse`, `SimpleParser` | `movie`, `episode`, `group_prefix_and_year_in_parens`, `localized_and_numeric_names` |
| MoviePilot-style source lookup and title disambiguation | `MetadataProvider::fetch`, the `douban` candidate helpers, `Scraper::scrape` | `exact_alias_requires_a_unique_title_and_year`, HTTP provider fixtures |
| movie-scraper-style Kodi metadata output | `nfo::to_nfo` | `escapes_and_root` |
| The supplied draft's registration order and per-field preference | `FieldPolicy`, `ScraperBuilder::prefer` | `empty_fields_fall_through`, `per_field_preference` |

The parser preserves numeric titles such as `1917` and does not infer episodes from unmarked trailing numbers. Douban and Bangumi supply series-level data. TMDB supplies individual episodes. Catalogue title lookup resolves unique matching records. Callers can supply an explicit provider ID for titles that remain ambiguous. The API returns XML and artwork URLs for the caller to store.

Verify the standalone package with `cargo build --locked`, `cargo test --locked`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, and `cargo doc --locked --no-deps`.
