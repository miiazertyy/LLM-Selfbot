//! A web page read and boiled down to what a person takes from it: its title, its site, its words and its links
//! (app/utils/web/page.py). Read plainly: no browser and no JavaScript, so a page that needs that shows almost no words here.
use super::guard;
use crate::{html::{self, Bit, With}, http::{self, Trouble}, py};
use regex_lite::Regex;
use reqwest::Url;
use std::{collections::{HashMap, HashSet}, sync::LazyLock, time::Duration};

const MOST: usize = 3_000_000;
pub const WORDS: usize = 8000;
const LINKS: usize = 80;
const WAIT: Duration = Duration::from_secs(15);
/// Fewer words than this, and a page needs its JavaScript to show anything.
pub const THIN: usize = 200;

pub const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
/// What it is, plainly: some that turn away a browser that is none (Wikipedia does) are fine with this.
const HONEST: &str = "LLMSelfbot/1.0 (a personal chat assistant reading one page someone shared)";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link { pub text: String, pub url: String }

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub url: String, pub title: String, pub site: String, pub about: String, pub text: String,
    /// As they come on it.
    pub links: Vec<Link>,
    /// Why there is nothing: "" when there is.
    pub error: String,
    /// Somewhere private: nothing tries it another way.
    pub blocked: bool,
}

impl Page {
    pub fn ok(&self) -> bool { self.error.is_empty() }
    pub fn no(url: &str, why: impl Into<String>) -> Self { Page { url: url.into(), error: why.into(), ..Page::default() } }
    pub fn name(&self) -> &str { if self.title.is_empty() { &self.site } else { &self.title } }
}

/// The headers of a browser, and with them whatever a site asked to be told again.
pub fn headers(agent: &str, cookies: &str) -> Vec<(String, String)> {
    let mut h = vec![("user-agent", agent), ("accept-language", "en-US,en;q=0.9"), ("accept", "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5")];
    if !cookies.is_empty() { h.push(("cookie", cookies)) }
    h.into_iter().map(|(k, v)| (k.into(), v.into())).collect()
}

/// example.com for https://www.example.com/a/b.
pub fn site(url: &str) -> String {
    let host = Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    host.strip_prefix("www.").map(String::from).unwrap_or(host)
}

fn never(tag: &str) -> bool { matches!(tag, "script" | "style" | "noscript" | "svg" | "template") }
fn skipped(tag: &str) -> bool { never(tag) || matches!(tag, "iframe" | "canvas" | "object" | "embed" | "nav" | "footer" | "header" | "aside" | "form" | "button" | "select" | "option" | "dialog" | "menu") }
fn empty(tag: &str) -> bool { matches!(tag, "img" | "input" | "meta" | "link" | "source" | "wbr" | "area" | "base" | "col" | "embed" | "param" | "track") }
fn block(tag: &str) -> bool {
    matches!(tag, "p" | "div" | "section" | "article" | "main" | "li" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "br" | "tr" | "table" | "blockquote" | "pre" | "figcaption" | "dd" | "dt" | "hr" | "summary" | "details" | "caption")
}

struct Reader<'a> {
    base: &'a str, skip: fn(&str) -> bool, skipping: usize,
    in_title: bool, title: String, meta: HashMap<String, String>,
    /// All of its words, and those in an <article> or <main>.
    lines: Vec<String>, main: Vec<String>, depth: usize, now: String,
    link: Option<(String, String, String)>, links: Vec<Link>,
    /// What every link says: a site's menus, to leave out of its words.
    menu: HashSet<String>,
}

impl Reader<'_> {
    fn line(&mut self) {
        let text = py::one_spaced(&std::mem::take(&mut self.now));
        if text.is_empty() { return }
        if self.depth > 0 { self.main.push(text.clone()) }
        self.lines.push(text);
    }

    fn open(&mut self, tag: &str, with: &With) {
        if tag == "meta" {
            let key = Some(html::of(with, "property")).filter(|k| !k.is_empty()).unwrap_or(html::of(with, "name")).to_lowercase();
            if matches!(key.as_str(), "og:title" | "og:description" | "description" | "og:site_name" | "twitter:title") { self.meta.entry(key).or_insert_with(|| html::of(with, "content").trim().into()); }
            return
        }
        if empty(tag) { return }
        if (self.skip)(tag) { self.skipping += 1; return }
        // The page's own, once: an icon in it has a title too.
        if tag == "title" { self.in_title = self.skipping == 0 && self.title.trim().is_empty(); return }
        if self.skipping > 0 { return }
        if matches!(tag, "article" | "main") { self.line(); self.depth += 1 }
        if block(tag) { self.line() }
        if tag == "a" { self.link = Some((html::of(with, "href").into(), String::new(), [html::of(with, "aria-label"), html::of(with, "title")].into_iter().find(|l| !l.is_empty()).unwrap_or("").into())) }
    }

    fn close(&mut self, tag: &str) {
        if (self.skip)(tag) { self.skipping = self.skipping.saturating_sub(1); return }
        if tag == "title" { self.in_title = false; return }
        if self.skipping > 0 { return }
        if tag == "a" && let Some((to, text, label)) = self.link.take() { self.add(to.trim(), &py::one_spaced(&text), label.trim()) }
        if block(tag) { self.line() }
        if matches!(tag, "article" | "main") && self.depth > 0 { self.line(); self.depth -= 1 }
    }

    fn words(&mut self, text: &str) {
        if self.in_title { self.title += text; return }
        if self.skipping > 0 { return }
        self.now += text;
        if let Some((_, said, _)) = &mut self.link { *said += text }
    }

    fn add(&mut self, to: &str, text: &str, label: &str) {
        if !text.is_empty() { self.menu.insert(text.into()); }
        if to.is_empty() || ["#", "javascript:", "mailto:", "tel:", "data:"].iter().any(|n| to.starts_with(n)) { return }
        let Some(url) = whole(self.base, to) else { return };
        let text = if text.is_empty() { label } else { text };
        if text.is_empty() || self.links.len() >= LINKS * 2 { return }
        self.links.push(Link { text: py::cut(text, 90).into(), url: url.split('#').next().unwrap_or("").into() });
    }
}

/// Where a link on a page goes. One that is whole already stays as it was written.
fn whole(base: &str, to: &str) -> Option<String> {
    if to.starts_with("http://") || to.starts_with("https://") { return Url::parse(to).is_ok().then(|| to.into()) }
    Url::parse(base).ok()?.join(to).ok().map(String::from).filter(|u| u.starts_with("http://") || u.starts_with("https://"))
}

/// The lines worth reading. Not one that is only a short link's own words: many sites build their menus of plain links, and
/// the article was buried under one on every page. Nor a short one that is said over and over ("Read more").
pub fn tidy(lines: &[String], menu: &HashSet<String>) -> String {
    let mut times: HashMap<&str, usize> = HashMap::new();
    for l in lines { *times.entry(l).or_default() += 1 }
    let mut out: Vec<&str> = Vec::new();
    for l in lines {
        let n = l.chars().count();
        if n < 2 || out.last() == Some(&l.as_str()) || n < 60 && menu.contains(l) || n < 25 && times[l.as_str()] >= 3 { continue }
        out.push(l);
    }
    out.join("\n")
}

/// What a person reads on it.
pub fn read(html: &str, url: &str) -> Page {
    let with = |skip: fn(&str) -> bool| {
        let mut r = Reader { base: url, skip, skipping: 0, in_title: false, title: String::new(), meta: HashMap::new(), lines: Vec::new(), main: Vec::new(), depth: 0, now: String::new(), link: None, links: Vec::new(), menu: HashSet::new() };
        html::read(html, |b| match b { Bit::Open(tag, with) => r.open(&tag, &with), Bit::Close(tag) => r.close(&tag), Bit::Words(w) => r.words(&w) });
        r.line();
        r
    };
    let long = |t: &str| t.chars().count();
    let mut r = with(skipped);
    let main = tidy(&r.main, &r.menu);
    let mut text = if long(&main) >= 400 { main } else { tidy(&r.lines, &r.menu) };
    if long(&text) < THIN && html.len() > 20_000 && long(html) > 20_000 {
        // A <nav> or a <form> that is never closed can swallow the rest of a page: again, leaving out only what is never words.
        let loose = with(never);
        let all = tidy(&loose.lines, &loose.menu);
        if long(&all) > long(&text) { (r, text) = (loose, all) }
    }
    let mut seen = HashSet::new();
    r.links.retain(|l| l.url.trim_end_matches('/') != url.trim_end_matches('/') && seen.insert(l.url.clone()));
    r.links.truncate(LINKS);
    let meta = |k: &str| r.meta.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let short = |t: &str, n: usize| py::cut(&py::one_spaced(t), n).to_string();
    Page {
        url: url.into(),
        title: short(meta("og:title").or(Some(r.title.as_str()).filter(|t| !t.is_empty())).or(meta("twitter:title")).unwrap_or(""), 200),
        site: meta("og:site_name").map_or_else(|| site(url), String::from),
        about: short(meta("og:description").or(meta("description")).unwrap_or(""), 400),
        text: py::cut(&text, WORDS).into(),
        links: r.links, ..Page::default()
    }
}

/// Its bytes as text, in whatever it says it is written in.
pub fn text(body: &[u8], kind: &str) -> String {
    static IN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<meta[^>]+charset=["']?([\w-]+)"#).unwrap());
    static AS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)charset=([\w-]+)").unwrap());
    let said = AS.captures(kind).map(|m| m[1].to_string()).or_else(|| { let head: String = body.iter().take(4000).map(|b| *b as char).collect(); IN.captures(&head).map(|m| m[1].to_string()) });
    let of = said.and_then(|s| encoding_rs::Encoding::for_label(s.as_bytes())).unwrap_or(encoding_rs::UTF_8);
    of.decode_without_bom_handling(body).0.into_owned()
}

/// The cookies a site sets on the way to a page: some send on for ever to whoever doesn't bring them back.
#[derive(Default)]
struct Cookies(Vec<(String, String, String)>);
impl Cookies {
    fn take(&mut self, host: &str, from: &reqwest::header::HeaderMap) {
        for c in from.get_all("set-cookie").iter().filter_map(|c| c.to_str().ok()) {
            let mut parts = c.split(';').map(str::trim);
            let Some((name, value)) = parts.next().and_then(|c| c.split_once('=')) else { continue };
            let under = parts.filter_map(|p| p.split_once('=')).find(|(k, _)| k.eq_ignore_ascii_case("domain")).map(|(_, d)| d.trim_start_matches('.').to_lowercase());
            let of = under.filter(|d| d.contains('.') && at(host, d)).unwrap_or(host.into());
            self.0.retain(|(o, n, _)| *o != of || n != name);
            self.0.push((of, name.into(), value.into()));
        }
    }
    fn of(&self, host: &str) -> String { self.0.iter().filter(|(of, ..)| at(host, of)).map(|(_, n, v)| format!("{n}={v}")).collect::<Vec<_>>().join("; ") }
}
fn at(host: &str, under: &str) -> bool { host == under || host.strip_suffix(under).is_some_and(|h| h.ends_with('.')) }

/// Something fetched the way a browser does, and what is on it after that. The cookies it is given go back with the next question:
/// TikTok hands out a video only to who opened its page.
#[derive(Default)]
pub struct Visit(Cookies);
impl Visit {
    /// What is there, and where that was in the end. Nothing: it would not come, or there is more of it than `most`. Every step it is
    /// sent on to is checked before it is followed.
    pub async fn get(&mut self, url: &str, more: &[(&str, &str)], most: usize, wait: Duration) -> Option<(String, Vec<u8>)> {
        let mut at = guard::check(url).await.ok()?;
        for _ in 0..10 {
            let host = at.host_str().unwrap_or("").to_string();
            let mut with = headers(BROWSER, &self.0.of(&host));
            for (k, v) in more { with.retain(|(h, _)| h != k); with.push((k.to_string(), v.to_string())) }
            let mut r = match http::page(at.as_str(), &with, true, wait).await { Err(Trouble::Unreachable(_) | Trouble::Broke(_)) => http::page(at.as_str(), &with, false, wait).await, r => r }.ok()?;
            self.0.take(&host, r.headers());
            let head = |k: &str| r.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let to = head("location");
            match r.status().as_u16() {
                301 | 302 | 303 | 307 | 308 if !to.is_empty() => { at = guard::check(at.join(&to).ok()?.as_str()).await.ok()?; continue }
                200 | 206 => {}
                _ => return None
            }
            if head("content-length").parse().is_ok_and(|n: usize| n > most) { return None }
            let mut body = Vec::new();
            while let Some(p) = http::piece(&mut r, wait).await.ok()? {
                if body.len() + p.as_ref().len() > most { return None }
                body.extend_from_slice(p.as_ref());
            }
            return Some((at.into(), body))
        }
        None
    }

    /// The first of these that comes whole.
    pub async fn first(&mut self, all: &[String], more: &[(&str, &str)], most: usize) -> Option<Vec<u8>> {
        for url in all { if let Some((_, body)) = self.get(url, more, most, Duration::from_secs(20)).await && !body.is_empty() { return Some(body) } }
        None
    }
}

/// One go at it. Every step it is sent on to is checked before it is followed.
async fn once(url: &Url, agent: &str, four: bool) -> Page {
    let (mut url, mut cookies) = (url.clone(), Cookies::default());
    let broke = |url: &Url, e: Trouble| Page::no(url.as_str(), format!("could not be read ({})", if matches!(e, Trouble::Slow) { "ReadTimeout" } else { "ConnectionError" }));
    for _ in 0..6 {
        let host = url.host_str().unwrap_or("").to_string();
        let mut r = match http::page(url.as_str(), &headers(agent, &cookies.of(&host)), four, WAIT).await { Ok(r) => r, Err(e) => return broke(&url, e) };
        cookies.take(&host, r.headers());
        let (status, head) = (r.status().as_u16(), |k: &str| r.headers().get(k).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()).unwrap_or_default());
        let to = head("location");
        if matches!(status, 301 | 302 | 303 | 307 | 308) && !to.is_empty() {
            let next = match url.join(&to) { Ok(to) => guard::check(to.as_str()).await, Err(_) => Err("not a link".into()) };
            match next { Ok(to) => { url = to; continue } Err(why) => return Page { blocked: true, ..Page::no(url.as_str(), format!("it redirects to {why}")) } }
        }
        if status >= 400 { return Page::no(url.as_str(), format!("the site answered {status}")) }
        let kind = head("content-type").to_lowercase();
        let of = site(url.as_str());
        if !kind.is_empty() && !["text/html", "xhtml", "text/plain", "json", "xml"].iter().any(|k| kind.contains(k)) { return Page { site: of, ..Page::no(url.as_str(), format!("not a page ({})", kind.split(';').next().unwrap_or(""))) } }
        let mut body = Vec::new();
        while body.len() < MOST {
            match http::piece(&mut r, WAIT).await { Ok(Some(p)) => body.extend_from_slice(p.as_ref()), Ok(None) => break, Err(e) => return broke(&url, e) }
        }
        let text = text(&body, &kind);
        if kind.contains("html") || kind.is_empty() && py::cut(&text, 1000).to_lowercase().contains("<html") { return read(&text, url.as_str()) }
        return Page { url: url.into(), title: of.clone(), site: of, text: py::cut(&py::one_spaced(&text), WORDS).into(), ..Page::default() }
    }
    Page::no(url.as_str(), "too many redirects")
}

/// The page at a link, read plainly. Over IPv4 first: on some home connections IPv6 connects and is then cut. Then any way at
/// all, and once more saying what this is where a site turns away what looks like a browser and is none.
pub async fn fetch(url: &str) -> Page {
    let to = match guard::check(url).await { Ok(u) => u, Err(why) => return Page { blocked: true, ..Page::no(url.trim(), why) } };
    let mut p = once(&to, BROWSER, true).await;
    if p.error.starts_with("could not be read") { p = once(&to, BROWSER, false).await }
    if ["could not be read", "the site answered 403", "the site answered 429"].iter().any(|w| p.error.starts_with(w)) { p = once(&to, HONEST, true).await }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_page_boiled_down() {
        let menu: String = (0..30).map(|i| format!("<li><a href='/s/{i}'>Section {i}</a></li>")).collect();
        let html = format!("<html><head><title>Old</title><meta property=og:title content='Antonelli wins'></head><body><header><a href=/>Home</a></header><ul>{menu}</ul><svg><title>logo</title></svg>\
            <article><h1>Antonelli wins</h1><p>He won &amp; leads, says the <a href=/standings#x>standings</a>.</p><p>{}</p><script>var a=1</script></article><footer>Copyright</footer></body></html>", "Filler words about the race. ".repeat(20));
        let p = read(&html, "https://www.race.example/f1/austin");
        assert_eq!((p.title.as_str(), p.site.as_str(), p.text.lines().nth(1)), ("Antonelli wins", "race.example", Some("He won & leads, says the standings.")));
        assert!(!["Section 3", "Home", "Copyright", "var a", "logo"].iter().any(|w| p.text.contains(w)) && p.links.contains(&Link { text: "standings".into(), url: "https://www.race.example/standings".into() }));
        assert_eq!(text(b"<meta charset=windows-1251>\xcf\xf0\xe8", ""), "<meta charset=windows-1251>При");
    }
    #[test]
    fn cookies_go_back_where_they_came_from() {
        let mut c = Cookies::default();
        let mut h = reqwest::header::HeaderMap::new();
        for v in ["a=1; Path=/", "b=2; Domain=.site.example", "c=3; Domain=other.example", "a=4", "d=5; Domain=example"] { h.append("set-cookie", v.parse().unwrap()); }
        c.take("www.site.example", &h);
        assert_eq!((c.of("www.site.example"), c.of("m.site.example"), c.of("other.example")), ("b=2; c=3; a=4; d=5".into(), "b=2".into(), String::new()));
    }
}
