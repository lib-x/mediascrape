//! Kodi 风格 NFO 输出，Jellyfin / Emby / Kodi 都能读取。
use crate::{MediaKind, MediaMetadata};

fn esc(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for symbol in value.chars() {
        match symbol {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\t'
            | '\r'
            | '\n'
            | '\u{20}'..='\u{d7ff}'
            | '\u{e000}'..='\u{fffd}'
            | '\u{10000}'..='\u{10ffff}' => escaped.push(symbol),
            _ => {}
        }
    }
    escaped
}

fn tag(out: &mut String, name: &str, val: &str) {
    if !val.trim().is_empty() {
        out.push_str(&format!("  <{name}>{}</{name}>\n", esc(val)));
    }
}

/// Format metadata as an XML document for Kodi-compatible media libraries.
#[must_use]
pub fn to_nfo(m: &MediaMetadata) -> String {
    let root = match m.kind {
        MediaKind::Movie => "movie",
        MediaKind::Series => "tvshow",
        MediaKind::Episode => "episodedetails",
    };
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    s.push_str(&format!("<{root}>\n"));

    tag(&mut s, "title", &m.title);
    tag(&mut s, "originaltitle", &m.original_title);
    if let Some(st) = &m.series_title {
        tag(&mut s, "showtitle", st);
    }
    if let Some(v) = m.season {
        tag(&mut s, "season", &v.to_string());
    }
    if let Some(v) = m.episode {
        tag(&mut s, "episode", &v.to_string());
    }
    if let Some(v) = m.year {
        tag(&mut s, "year", &v.to_string());
    }
    tag(&mut s, "plot", &m.overview);
    tag(&mut s, "tagline", &m.tagline);
    if let Some(v) = m.runtime_minutes {
        tag(&mut s, "runtime", &v.to_string());
    }
    if let Some(v) = &m.release_date {
        tag(
            &mut s,
            if m.kind == MediaKind::Episode {
                "aired"
            } else {
                "premiered"
            },
            v,
        );
    }
    if let Some(r) = m.rating.filter(|score| (0.0..=10.0).contains(score)) {
        let rating_name = match m.sources.as_slice() {
            [source] => source,
            _ => "default",
        };
        s.push_str(&format!(
            "  <ratings>\n    <rating name=\"{}\" max=\"10\" default=\"true\">\n      <value>{r:.1}</value>\n      <votes>{}</votes>\n    </rating>\n  </ratings>\n",
            esc(rating_name),
            m.votes.unwrap_or(0),
        ));
    }
    let mut first_id = true;
    for (kind, id) in [
        ("tmdb", m.ids.tmdb.map(|v| v.to_string())),
        ("imdb", m.ids.imdb.clone()),
        ("tvdb", m.ids.tvdb.map(|v| v.to_string())),
        ("bangumi", m.ids.bangumi.map(|v| v.to_string())),
        ("douban", m.ids.douban.clone()),
    ] {
        if let Some(id) = id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
            s.push_str(&format!(
                "  <uniqueid type=\"{kind}\" default=\"{first_id}\">{}</uniqueid>\n",
                esc(id)
            ));
            first_id = false;
        }
    }
    for g in &m.genres {
        tag(&mut s, "genre", g);
    }
    for v in &m.studios {
        tag(&mut s, "studio", v);
    }
    for v in &m.countries {
        tag(&mut s, "country", v);
    }
    for v in &m.directors {
        tag(&mut s, "director", v);
    }
    for (i, p) in m.cast.iter().enumerate() {
        s.push_str("  <actor>\n");
        s.push_str(&format!("    <name>{}</name>\n", esc(&p.name)));
        if let Some(r) = &p.role {
            s.push_str(&format!("    <role>{}</role>\n", esc(r)));
        }
        s.push_str(&format!("    <order>{i}</order>\n"));
        if let Some(t) = &p.photo {
            s.push_str(&format!("    <thumb>{}</thumb>\n", esc(t)));
        }
        s.push_str("  </actor>\n");
    }
    if let Some(p) = &m.poster {
        s.push_str(&format!("  <thumb aspect=\"poster\">{}</thumb>\n", esc(p)));
    }
    if let Some(b) = &m.backdrop {
        s.push_str(&format!(
            "  <fanart>\n    <thumb>{}</thumb>\n  </fanart>\n",
            esc(b)
        ));
    }
    s.push_str(&format!("</{root}>\n"));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_root() {
        let m = MediaMetadata {
            kind: MediaKind::Series,
            title: "A & B".into(),
            ..Default::default()
        };
        let x = to_nfo(&m);
        assert!(x.contains("<tvshow>"));
        assert!(x.contains("<title>A &amp; B</title>"));
    }

    #[test]
    fn writes_one_default_id_and_omits_invalid_xml_characters() {
        let work = MediaMetadata {
            title: "A\0 & <B>".into(),
            ids: crate::ExternalIds {
                tmdb: Some(7),
                imdb: Some("tt0123456".into()),
                ..Default::default()
            },
            sources: vec!["tmdb".into(), "douban".into()],
            rating: Some(8.0),
            ..Default::default()
        };
        let xml = to_nfo(&work);
        assert!(xml.contains("<title>A &amp; &lt;B&gt;</title>"));
        assert!(!xml.contains('\0'));
        assert!(xml.contains("<uniqueid type=\"tmdb\" default=\"true\">7</uniqueid>"));
        assert!(xml.contains("<uniqueid type=\"imdb\" default=\"false\">tt0123456</uniqueid>"));
        assert!(xml.contains("<rating name=\"default\""));
    }
}
