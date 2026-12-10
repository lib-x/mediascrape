//! Kodi 风格 NFO 输出，Jellyfin / Emby / Kodi 都能读取。
use crate::{MediaKind, MediaMetadata};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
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
    if let Some(r) = m.rating {
        s.push_str(&format!(
            "  <ratings>\n    <rating name=\"{}\" max=\"10\" default=\"true\">\n      <value>{r:.1}</value>\n      <votes>{}</votes>\n    </rating>\n  </ratings>\n",
            esc(m.sources.first().map(String::as_str).unwrap_or("default")),
            m.votes.unwrap_or(0),
        ));
    }
    for (kind, id) in [
        ("tmdb", m.ids.tmdb.map(|v| v.to_string())),
        ("imdb", m.ids.imdb.clone()),
        ("tvdb", m.ids.tvdb.map(|v| v.to_string())),
        ("bangumi", m.ids.bangumi.map(|v| v.to_string())),
        ("douban", m.ids.douban.clone()),
    ] {
        if let Some(id) = id {
            s.push_str(&format!(
                "  <uniqueid type=\"{kind}\">{}</uniqueid>\n",
                esc(&id)
            ));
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
}
