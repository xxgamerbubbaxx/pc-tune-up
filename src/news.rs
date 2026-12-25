//! PC news and deals from public RSS feeds. Only headlines and links; the story opens in the browser.
use chrono::{DateTime, Local, Utc};
use std::{io::Read, sync::Arc, time::Duration};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Topic { Windows, Hardware, Games, Deals }

pub struct Feed { pub source: &'static str, pub topic: Topic, pub url: &'static str }

pub const FEEDS: [Feed; 6] = [
    Feed { source: "Windows Blog", topic: Topic::Windows, url: "https://blogs.windows.com/feed/" },
    Feed { source: "Windows Latest", topic: Topic::Windows, url: "https://www.windowslatest.com/feed/" },
    Feed { source: "Tom's Hardware", topic: Topic::Hardware, url: "https://www.tomshardware.com/feeds/all" },
    Feed { source: "PC Gamer", topic: Topic::Games, url: "https://www.pcgamer.com/rss/" },
    Feed { source: "Tom's Hardware deals", topic: Topic::Deals, url: "https://www.tomshardware.com/feeds/articletype/deals" },
    Feed { source: "PC Gamer deals", topic: Topic::Deals, url: "https://www.pcgamer.com/feeds/tag/deals" },
];

pub struct Story { pub title: String, pub link: String, pub source: &'static str, pub topic: Topic, pub when: DateTime<Utc> }

#[derive(Default)]
pub struct News { pub stories: Vec<Story>, pub failed: Vec<&'static str> }

/// Reads every feed at once. A feed that fails is named instead of hiding the rest.
pub fn load() -> News {
    let jobs: Vec<_> = FEEDS.iter().map(|f| std::thread::spawn(move || fetch(f).and_then(|x| parse(&x, f)))).collect();
    let mut news = News::default();
    for (feed, job) in FEEDS.iter().zip(jobs) {
        match job.join() {
            Ok(Ok(s)) => news.stories.extend(s),
            _ => news.failed.push(feed.source),
        }
    }
    news.stories.sort_by(|a, b| b.when.cmp(&a.when));
    // The main feeds carry deals too: list each story once, under Deals
    let deals: std::collections::HashSet<String> = news.stories.iter().filter(|s| s.topic == Topic::Deals).map(|s| s.link.clone()).collect();
    news.stories.retain(|s| s.topic == Topic::Deals || !deals.contains(&s.link));
    news
}

#[cfg(feature = "demo")]
fn fetch(f: &Feed) -> Result<String, String> {
    std::fs::read_to_string(format!("C:\\feeds\\{}.xml", f.source)).map_err(|e| e.to_string())
}

#[cfg(not(feature = "demo"))]
fn fetch(f: &Feed) -> Result<String, String> {
    let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new().tls_connector(Arc::new(tls)).https_only(true)
        .timeout(Duration::from_secs(25)).user_agent("PC-Tune-Up/2.1 (news reader)").build();
    let mut text = Vec::new();
    agent.get(f.url).call().map_err(|e| e.to_string())?.into_reader().take(16 << 20).read_to_end(&mut text).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

pub fn parse(xml: &str, f: &Feed) -> Result<Vec<Story>, String> {
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim_start()).map_err(|e| e.to_string())?;
    let mut out: Vec<Story> = Vec::new();
    for item in doc.descendants().filter(|n| n.has_tag_name("item")) {
        let get = |tag: &str| item.children().find(|n| n.tag_name().name() == tag && n.tag_name().namespace().is_none())
            .map(|n| n.descendants().filter_map(|d| if d.is_text() { d.text() } else { None }).collect::<String>().trim().to_string());
        let (Some(title), Some(link), Some(date)) = (get("title"), get("link"), get("pubDate")) else { continue };
        let Ok(when) = DateTime::parse_from_rfc2822(&date) else { continue };
        let when = when.with_timezone(&Utc);
        // An old deal is a dead deal
        if f.topic == Topic::Deals && (Utc::now() - when).num_days() > 14 { continue }
        if title.is_empty() || !safe_link(&link) { continue }
        out.push(Story { title: unescape(&title), link, source: f.source, topic: f.topic, when });
    }
    out.sort_by(|a, b| b.when.cmp(&a.when));
    out.truncate(if f.topic == Topic::Deals { 30 } else { 15 }); // so one busy site cannot push the others out
    Ok(out)
}

/// Feeds come from the internet, so only ordinary web addresses are ever opened
pub fn safe_link(s: &str) -> bool {
    s.starts_with("https://") && s.len() < 2000 && s.chars().all(|c| c.is_ascii_graphic() && !"\"'<>\\^`{|}".contains(c))
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.char_indices().take(10).find(|c| c.1 == ';').map(|c| c.0);
        let ch = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'), "quot" => Some('"'), "apos" => Some('\''), "lt" => Some('<'), "gt" => Some('>'), "nbsp" => Some(' '),
            n => n.strip_prefix("#x").map(|h| u32::from_str_radix(h, 16)).or_else(|| n.strip_prefix('#').map(|d| d.parse()))
                .and_then(|r| r.ok()).and_then(char::from_u32),
        });
        match (ch, end) {
            (Some(c), Some(e)) => { out.push(c); rest = &rest[e + 1..]; }
            _ => { out.push('&'); rest = &rest[1..]; }
        }
    }
    out + rest
}

pub fn ago(when: DateTime<Utc>) -> String {
    let m = (Utc::now() - when).num_minutes();
    match m {
        i64::MIN..=1 => "Just now".into(),
        2..=59 => format!("{m} minutes ago"),
        60..=119 => "1 hour ago".into(),
        120..=1439 => format!("{} hours ago", m / 60),
        _ => when.with_timezone(&Local).format("%b %-d, %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn feed(items: &str) -> String { format!("\u{feff}<?xml version=\"1.0\"?><rss version=\"2.0\" xmlns:m=\"urn:m\"><channel><title>Site</title>{items}</channel></rss>") }
    fn item(title: &str, link: &str, date: DateTime<Utc>) -> String {
        format!("<item><m:title>wrong</m:title><title><![CDATA[ {title} ]]></title><link>{link}</link><pubDate>{}</pubDate></item>", date.to_rfc2822())
    }
    #[test]
    fn reads_titles_and_skips_bad_links() {
        let now = Utc::now();
        let x = feed(&(item("A &#8217;b&#x27; &amp; c & d", "https://a.com/1?x=1", now) + &item("bad", "file:///c:/x", now) + &item("bad2", "https://a.com/\"x", now)));
        let s = parse(&x, &FEEDS[0]).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].title, "A \u{2019}b' & c & d");
    }
    #[test]
    fn drops_old_deals_only() {
        let old = Utc::now() - chrono::Duration::days(30);
        let x = feed(&item("t", "https://a.com/1", old));
        assert_eq!(parse(&x, &FEEDS[4]).unwrap().len(), 0);
        assert_eq!(parse(&x, &FEEDS[0]).unwrap().len(), 1);
    }
    #[test]
    fn broken_feed_is_an_error() { assert!(parse("<html><p>oops", &FEEDS[0]).is_err()) }
}
