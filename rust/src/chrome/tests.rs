//! With a real Chrome, where there is one, and a small site on this computer.
use super::*;
use crate::{address::proxy, programs::installed_browser};
use std::sync::atomic::AtomicUsize;
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};

const PAGE: &str = r#"<!doctype html><meta charset=utf-8><title>One</title><body style="margin:0;height:3000px">
<input id=box style="width:300px"><input id=file type=file multiple><div id=host></div><a id=out href="/two">on</a>
<button id=far style="position:absolute;top:2500px;left:20px;width:80px;height:30px">far</button>
<script>
window.said = [];
const r = host.attachShadow({ mode: "open" }); r.innerHTML = "<div id=in></div>"; const d = r.getElementById("in").attachShadow({ mode: "open" });
d.innerHTML = "<button id=deep>deep</button>"; d.getElementById("deep").onclick = (e) => said.push("deep " + e.isTrusted);
far.onclick = (e) => said.push("far " + e.isTrusted + " " + e.detail);
box.onkeydown = (e) => said.push(e.key + "/" + e.code + "/" + e.keyCode);
file.onchange = () => said.push([...file.files].map((f) => f.name + ":" + f.size).join());
</script>"#;

/// What was asked of it: the first line of each request, and two of its headers.
async fn site() -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let (port, seen) = (l.local_addr().unwrap().port(), Arc::new(Mutex::new(vec![])));
    let all = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let all = all.clone();
            tokio::spawn(async move {
                let mut b = Vec::new();
                while !b.ends_with(b"\r\n\r\n") { match s.read_u8().await { Ok(c) => b.push(c), Err(_) => return } }
                let ask = String::from_utf8_lossy(&b).into_owned();
                let of = |k: &str| ask.lines().find_map(|l| l.to_lowercase().strip_prefix(k).map(|v| v.trim().to_string())).unwrap_or_default();
                let path = ask.split(' ').nth(1).unwrap_or("").to_string();
                lock(&all).push(format!("{path} | {} | {}", of("accept-language:"), of("cookie:")));
                let page = match &*path { "/" => PAGE, "/two" => "<title>Two</title><p>two", "/slow" => { sleep(Duration::from_secs(3)).await; "late" } _ => "" };
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nSet-Cookie: me=1; Max-Age=9999; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()).as_bytes()).await;
            });
        }
    });
    (port, seen)
}

fn start(profile: &Path, to: Option<Proxy>) -> Option<Start> {
    let Some((_, exe)) = installed_browser() else { eprintln!("there is no browser here: not tried"); return None };
    Some(Start { exe, profile: profile.into(), hidden: true, locale: "fr-FR".into(), timezone: "Asia/Tokyo".into(), proxy: to, never: vec![] })
}
fn folder(name: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("llm-chrome-{name}-{}", std::process::id())); let _ = fs::remove_dir_all(&d); fs::create_dir_all(&d).unwrap(); d }
const NOW: Duration = Duration::from_millis(1);

#[tokio::test]
async fn a_real_one() {
    let dir = folder("one");
    let Some(s) = start(&dir, None) else { return };
    let ((port, seen), warned) = (site().await, AtomicUsize::new(0));
    let at = format!("http://127.0.0.1:{port}");
    let c = Chrome::launch(&s, |w| { eprintln!("{w}"); warned.fetch_add(1, Relaxed); }).await.unwrap();
    let t = c.tab().await.unwrap();
    t.goto(&format!("{at}/"), Duration::from_secs(30)).await.unwrap();
    assert_eq!(t.url().await, format!("{at}/"));
    assert!(lock(&seen)[0].starts_with("/ | fr-fr,fr;q=0.9 | "), "{:?}", lock(&seen));
    assert_eq!(t.eval("(a, b) => [a.x, b, navigator.languages.join(), Intl.DateTimeFormat().resolvedOptions().timeZone, navigator.userAgent.length > 20]", &[&json!({ "x": "é\u{2028}\"" }), &json!([1, null])]).await.unwrap(),
        json!(["é\u{2028}\"", [1, null], "fr-FR,fr", "Asia/Tokyo", true]));
    assert_eq!(t.eval("() => { throw new Error('no such thing') }", &[]).await, Err("Error: no such thing".into()));
    assert_eq!(t.eval("async () => { await null; return undefined }", &[]).await, Ok(Value::Null));

    // A question of the page's stops nothing.
    assert_eq!(t.eval("() => confirm('sure?')", &[]).await, Ok(json!(false)));

    // In the page, under it, or not at all. What isn't a selector is passed over.
    let said = || t.eval("() => said.splice(0)", &[]);
    assert!(t.there(&json!(["[[", "#nothing", "#box"]), NOW).await && !t.there(&json!(["#nothing"]), NOW).await);
    t.find(&json!(["#nothing", "#deep"]), NOW).await.unwrap().click(NOW).await.unwrap();
    assert_eq!(said().await, Ok(json!(["deep true"])));
    t.find(&json!(["#far"]), NOW).await.unwrap().click(Duration::from_millis(30)).await.unwrap();
    assert_eq!(said().await, Ok(json!(["far true 1"])));

    let typed = t.find(&json!(["#box"]), NOW).await.unwrap();
    typed.click(NOW).await.unwrap();
    for l in "aB 1!é😀?".chars() { t.types(l, NOW).await.unwrap() }
    assert_eq!(typed.eval("(e, n) => e.value + n", &[&json!(7)]).await, Ok(json!("aB 1!é😀?7")));
    assert_eq!(said().await, Ok(json!(["a/KeyA/65", "B/KeyB/66", " /Space/32", "1/Digit1/49", "!/Digit1/49", "?/Slash/191"])));
    t.empties().await.unwrap();
    assert_eq!(typed.eval("(e) => e.value", &[]).await, Ok(json!("")));
    t.press("Enter").await.unwrap();
    assert_eq!(said().await.unwrap()[3], "Enter/Enter/13");

    let (one, two) = (dir.join("one 1.txt"), dir.join("two.txt"));
    fs::write(&one, "123").unwrap();
    fs::write(&two, "").unwrap();
    t.find(&json!(["#file"]), NOW).await.unwrap().picks(&[&one, &two]).await.unwrap();
    assert_eq!(said().await, Ok(json!(["one 1.txt:3,two.txt:0"])));

    // The page calls, and the next one does.
    for to in ["/two", "/"] {
        t.goto(&format!("{at}{to}"), Duration::from_secs(30)).await.unwrap();
        for _ in 0..2 { t.can_call("__poke").await.unwrap() }
        t.eval("() => { setTimeout(() => __poke('x'), 50) }", &[]).await.unwrap();
        timeout(Duration::from_secs(10), t.happens()).await.unwrap();
    }
    assert!(t.picture(json!({ "format": "jpeg", "quality": 40 })).await.unwrap().starts_with("/9j/"));

    // What never comes, and nowhere at all.
    assert_eq!(t.goto(&format!("{at}/slow"), Duration::from_millis(300)).await, Err("the page took too long".into()));
    assert!(t.goto("http://127.0.0.1:1/", Duration::from_secs(30)).await.unwrap_err().contains("net::ERR_"));

    // A stranger has none of its cookies, and it has none of theirs.
    t.goto(&format!("{at}/two"), Duration::from_secs(30)).await.unwrap();
    assert!(lock(&seen).last().unwrap().ends_with("| me=1"));
    c.stranger().await.unwrap().goto(&format!("{at}/stranger"), Duration::from_secs(30)).await.unwrap();
    assert_eq!(lock(&seen).iter().rfind(|l| l.starts_with("/stranger")).unwrap(), "/stranger | fr-fr,fr;q=0.9 | ");

    c.shows(&t).await;
    c.hides(&t).await;
    let other = c.new_tab().await.unwrap();
    assert!(!other.closed());
    other.close().await;
    timeout(Duration::from_secs(10), other.happens()).await.unwrap();
    assert!(other.closed() && !t.closed() && other.eval("() => 1", &[]).await.is_err());

    // Who is signed in is still there the next time. One that is left over is closed first.
    c.close().await;
    assert!(c.gone() && t.closed());
    let left = Chrome::launch(&s, |_| {}).await.unwrap();
    // Some Linuxes refuse it its sandbox, which takes one more try.
    let before = warned.load(Relaxed);
    assert!(before == 0 || cfg!(target_os = "linux") && before == 1);
    let c = Chrome::launch(&s, |w| { eprintln!("{w}"); warned.fetch_add(1, Relaxed); }).await.unwrap();
    assert!(warned.load(Relaxed) > before);
    timeout(Duration::from_secs(20), left.ended()).await.unwrap();
    let t = c.tab().await.unwrap();
    t.goto(&format!("{at}/again"), Duration::from_secs(30)).await.unwrap();
    assert!(lock(&seen).iter().rfind(|l| l.starts_with("/again")).unwrap().ends_with("| me=1"));
    // Somebody closes it.
    let closes = async { let _ = c.w.ask("", "Browser.close", json!({})).await; };
    timeout(Duration::from_secs(20), async { tokio::join!(c.ended(), closes) }).await.unwrap();
    drop(c);
    sleep(Duration::from_millis(500)).await;
    let _ = fs::remove_dir_all(dir);
}

/// A proxy with a password is asked in the page's place.
#[tokio::test]
async fn through_a_proxy_with_a_password() {
    let dir = folder("two");
    let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let Some(s) = start(&dir, proxy(&format!("http://me:p%40ss@{}", l.local_addr().unwrap()))) else { return };
    let there = tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let mut b = Vec::new();
            while !b.ends_with(b"\r\n\r\n") { match s.read_u8().await { Ok(c) => b.push(c), Err(_) => break } }
            let ask = String::from_utf8_lossy(&b).into_owned();
            // Chrome asks for things of its own too.
            if !ask.starts_with("CONNECT made.up.test:80 ") { continue }
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
            let mut b = [0; 4096];
            let _ = s.read(&mut b).await;
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n<title>x</title>").await.unwrap();
            return ask
        }
    });
    let c = Chrome::launch(&s, |w| eprintln!("{w}")).await.unwrap();
    let t = c.tab().await.unwrap();
    t.goto("http://made.up.test/", Duration::from_secs(30)).await.unwrap();
    assert!(timeout(Duration::from_secs(10), there).await.unwrap().unwrap().contains("Proxy-Authorization: Basic bWU6cEBzcw=="));
    c.close().await;
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn how_it_is_started() {
    let s = |hidden| Start { exe: "x".into(), profile: "/data/config/reddit-me-profile".into(), hidden, locale: "de-DE".into(), timezone: String::new(), proxy: None, never: vec!["*.lan".into()] };
    let has = |all: &[String], a: &str| all.iter().any(|b| b == a);
    let (off, on) = (arguments(&s(true), true, Some("socks5://h:1".into())), arguments(&s(false), true, None));
    assert!(has(&off, "--window-position=-2400,60") && has(&off, "--mute-audio") && has(&off, "--proxy-server=socks5://h:1") && has(&off, "--lang=de-DE") && !has(&off, "--start-maximized"));
    assert!(has(&on, "--start-maximized") && !has(&on, "--mute-audio") && !has(&on, "--no-sandbox"));
    // Never one that says it is driven by nobody, or without a window.
    assert!(off.iter().all(|a| !a.contains("user-agent") && a != "--enable-automation"));
    // The same profile, the same screen (browser.js windowSizeFor).
    for (p, n) in SIZED { assert_eq!(size(Path::new(p)), SIZES[n], "{p}") }
    assert_eq!((languages("pt-BR"), languages("en")), ("pt-BR,pt".into(), "en".into()));
}
const SIZED: [(&str, usize); 3] = [("/data/config/reddit-me-profile", 4), ("C:\\x\\config\\x-émile-profile", 4), ("a", 1)];
