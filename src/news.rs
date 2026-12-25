//! PC news and deals from public RSS feeds. Only headlines and links; the story opens in the browser.
use chrono::{DateTime, Local, Utc};
use std::time::Duration;
#[cfg(not(feature = "demo"))]
use std::{io::Read, sync::Arc};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Topic { Windows, Hardware, Games, Deals }

pub struct Feed { pub source: &'static str, pub topic: Topic, pub urls: &'static [&'static str] } // later addresses are spares

pub const FEEDS: [Feed; 6] = [
    Feed { source: "Windows Blog", topic: Topic::Windows, urls: &["https://blogs.windows.com/feed/"] },
    Feed { source: "Windows Latest", topic: Topic::Windows, urls: &["https://www.windowslatest.com/feed/"] },
    Feed { source: "Tom's Hardware", topic: Topic::Hardware, urls: &["https://www.tomshardware.com/feeds/all", "https://www.tomshardware.com/feeds.xml", "https://www.tomshardware.com/feeds/articletype/news"] },
    Feed { source: "PC Gamer", topic: Topic::Games, urls: &["https://www.pcgamer.com/rss/"] },
    Feed { source: "Tom's Hardware deals", topic: Topic::Deals, urls: &["https://www.tomshardware.com/feeds/articletype/deals"] },
    Feed { source: "PC Gamer deals", topic: Topic::Deals, urls: &["https://www.pcgamer.com/feeds/tag/deals"] },
];

pub struct Story { pub title: String, pub link: String, pub source: &'static str, pub topic: Topic, pub when: DateTime<Utc> }

#[derive(Default)]
pub struct News { pub stories: Vec<Story>, pub failed: Vec<(&'static str, String)> }

/// Reads every feed at once. A feed that fails is named instead of hiding the rest.
pub fn load() -> News {
    let jobs: Vec<_> = FEEDS.iter().map(|f| std::thread::spawn(move || read(f))).collect();
    let mut news = News::default();
    for (feed, job) in FEEDS.iter().zip(jobs) {
        match job.join() {
            Ok(Ok(s)) => news.stories.extend(s),
            Ok(Err(e)) => news.failed.push((feed.source, e)),
            Err(_) => news.failed.push((feed.source, "error".into())),
        }
    }
    news.stories.sort_by(|a, b| b.when.cmp(&a.when));
    // The main feeds carry deals too: list each story once, under Deals
    let deals: std::collections::HashSet<String> = news.stories.iter().filter(|s| s.topic == Topic::Deals).map(|s| s.link.clone()).collect();
    news.stories.retain(|s| s.topic == Topic::Deals || !deals.contains(&s.link));
    news
}

/// Tries each address until one gives stories
fn read(f: &Feed) -> Result<Vec<Story>, String> {
    let mut why = String::new();
    for url in f.urls {
        match fetch(f, url).and_then(|x| parse(&x, f)) { Ok(s) => return Ok(s), Err(e) => why = e }
    }
    Err(why)
}

fn fetch(f: &Feed, url: &str) -> Result<String, String> {
    let _ = (f, url);
    #[cfg(feature = "demo")]
    let url = &format!("demo/{}.xml", f.source);
    download(url, 16 << 20, Duration::from_secs(25)).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Testing only: reads local files instead of the internet
#[cfg(feature = "demo")]
pub fn download(url: &str, _: u64, _: Duration) -> Result<Vec<u8>, String> {
    std::fs::read(format!("C:\\feeds\\{}", url.rsplit('/').next().unwrap())).map_err(|e| e.to_string())
}

#[cfg(not(feature = "demo"))]
pub fn download(url: &str, most: u64, time: Duration) -> Result<Vec<u8>, String> {
    let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new().tls_connector(Arc::new(tls)).https_only(true)
        .timeout(time).user_agent(concat!("PC-Tune-Up/", env!("CARGO_PKG_VERSION"))).build();
    let reply = agent.get(url).call().map_err(|e| match e { ureq::Error::Status(n, _) => format!("error {n}"), _ => "no connection".into() })?;
    let mut data = Vec::new();
    // A news download cut short still has whole stories in it. Updates are checked separately.
    if reply.into_reader().take(most).read_to_end(&mut data).is_err() && data.is_empty() { return Err("the download stopped".into()) }
    Ok(data)
}

/// Finds `tag` in `s`, skipping over CDATA, where feeds put whole web pages
fn find(s: &str, tag: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        let hit = s[at..].find(tag)? + at;
        match s[at..].find("<![CDATA[").map(|i| i + at) {
            Some(c) if c < hit => at = c + s[c..].find("]]>")? + 3,
            _ => return Some(hit),
        }
    }
}
fn field(item: &str, name: &str) -> Option<String> {
    let start = find(item, &format!("<{name}>"))? + name.len() + 2;
    let end = start + find(&item[start..], &format!("</{name}>"))?;
    let text = item[start..end].trim();
    Some(match text.strip_prefix("<![CDATA[").and_then(|t| t.strip_suffix("]]>")) { Some(t) => t.trim(), None => text }.to_string())
}

/// Reads one story at a time instead of the whole file as strict XML, so one bad character cannot lose every story
pub fn parse(xml: &str, f: &Feed) -> Result<Vec<Story>, String> {
    const SKIP: [&str; 5] = ["3d print", "3d model", "filament", "gift idea", "gift card"]; // not PC deals
    let mut out: Vec<Story> = Vec::new();
    let mut rest = xml;
    let mut seen = false;
    while let Some(i) = find(rest, "<item>") {
        rest = &rest[i + 6..];
        let Some(end) = find(rest, "</item>") else { break };
        let item = &rest[..end];
        rest = &rest[end + 7..];
        let (Some(title), Some(link), Some(date)) = (field(item, "title"), field(item, "link"), field(item, "pubDate")) else { continue };
        let Ok(when) = DateTime::parse_from_rfc2822(&date) else { continue };
        seen = true;
        let when = when.with_timezone(&Utc);
        // An old deal is a dead deal
        if f.topic == Topic::Deals && ((Utc::now() - when).num_days() > 14 || SKIP.iter().any(|w| title.to_lowercase().contains(w))) { continue }
        let link = unescape(&link);
        if title.is_empty() || !safe_link(&link) { continue }
        out.push(Story { title: unescape(&title), link, source: f.source, topic: f.topic, when });
    }
    if !seen { return Err("no stories in it".into()) }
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
    fn one_bad_story_does_not_lose_the_rest() {
        let now = Utc::now();
        let page = "<item><title>Good</title><link>https://a.com/1?a=1&amp;b=2</link><content:encoded><![CDATA[<svg><title>no</title></svg></item><item>\u{8}&bad;]]></content:encoded><pubDate>DATE</pubDate></item>".replace("DATE", &now.to_rfc2822());
        let x = feed(&(page + "<item><title>no date &nope;</title><oops></item>" + &item("Second", "https://a.com/2", now) + "<item><title>cut sho"));
        let s = parse(&x, &FEEDS[2]).unwrap();
        assert_eq!(s.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Good", "Second"]);
        assert_eq!(s[0].link, "https://a.com/1?a=1&b=2");
    }
    #[test]
    fn skips_deals_that_are_not_for_pcs() {
        let now = Utc::now();
        let x = feed(&(item("Save on a 3D printer", "https://a.com/1", now) + &item("Save on an SSD", "https://a.com/2", now)));
        assert_eq!(parse(&x, &FEEDS[4]).unwrap().len(), 1);
    }
    #[test]
    fn broken_feed_is_an_error() { assert!(parse("<html><p>oops", &FEEDS[0]).is_err()) }
    #[test]
    #[ignore = "needs the internet"]
    fn live_feeds() {
        let n = load();
        for f in FEEDS { println!("{}: {} stories", f.source, n.stories.iter().filter(|s| s.source == f.source).count()) }
        assert!(n.failed.is_empty(), "failed: {:?}", n.failed);
    }
}
