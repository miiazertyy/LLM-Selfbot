//! Signing an account in from the Accounts page (app/platforms/telegram/signin.py): Telegram sends the account a code, the person
//! types it, and one with two-step verification asks for its password too. What comes out IS the sign-in from then on: it goes into
//! .env and never back to the page. One at a time. The connection stays between the steps: the code belongs to it.
use super::{Kept, Telegram, Trouble, trouble};
use crate::{pace::Pace, address, clock, gallery::lock, paths::Paths, py, reply::{Answer, Done, No, no}, slots};
use grammers_client::{InvocationError, SignInError, client::PasswordToken, tl::{RemoteCall, enums, functions as f, types as t}};
use serde_json::{Value, json};
use std::{sync::{Arc, Mutex}, time::Duration};
use tokio::time::{sleep, timeout};

/// Telegram gives a code a few minutes.
const GIVES_UP: f64 = 600.0;

#[derive(Default)]
pub struct SigningIn { now: Mutex<Now>, one: tokio::sync::Mutex<Option<Try>> }

#[derive(Clone)]
struct Now { state: &'static str, detail: String, at: f64, index: i64, phone: String, n: u64, done: Option<Login> }
impl Default for Now { fn default() -> Self { Now { state: "idle", detail: String::new(), at: 0.0, index: 0, phone: String::new(), n: 0, done: None } } }

struct Try { tg: Telegram, api_id: i32, api_hash: String, phone: String, code: String, proxy: String }
#[derive(Clone)]
struct Login { session: String, api_id: i32, api_hash: String, name: String, username: String, proxy: String }

/// Why Telegram said no: its own word for it and the number in that, or what happened on the way.
enum Refused { Said(String, u32), Else(String) }
impl Refused {
    fn told(&self) -> String { format!("Telegram would not take it: {}", match self { Refused::Said(what, _) | Refused::Else(what) => what }) }
    fn is(&self, what: &str) -> bool { matches!(self, Refused::Said(w, _) if w == what) }
}

/// A number as people type one, as Telegram wants it.
fn number(phone: &str) -> Option<String> {
    let n: String = phone.chars().filter(char::is_ascii_digit).collect();
    let n = n.strip_prefix("00").unwrap_or(&n);
    matches!(n.len(), 6..=20).then(|| format!("+{n}"))
}
fn hash(given: &str) -> Option<String> { Some(given.trim().to_lowercase()).filter(|h| h.len() == 32 && h.bytes().all(|c| c.is_ascii_hexdigit())) }
fn failed(why: &str) -> Value { json!({ "state": "failed", "detail": why }) }
fn nothing(what: &str) -> Value { json!({ "state": "failed", "detail": format!("Nothing is waiting for {what}."), "index": 0, "phone": "" }) }
const NOBODY: &str = "There is no Telegram account with that number.";

impl Telegram {
    async fn says<R: RemoteCall>(&self, ask: &R) -> Result<R::Return, Refused> { self.client.invoke(ask).await.map_err(|e| self.refused(e)) }
    fn refused(&self, e: InvocationError) -> Refused {
        match e { InvocationError::Rpc(e) => Refused::Said(e.name, e.value.unwrap_or(0)), e => match trouble(e, "signing in") { Trouble::Lost(why) => Refused::Else(self.by_proxy(why)), t => Refused::Else(t.to_string()) } }
    }

    /// Asks for a code. An account lives in one of Telegram's data centres, and the first one asked says which.
    async fn code(&self, phone: &str, api_id: i32, api_hash: &str) -> Result<String, Refused> {
        let settings = t::CodeSettings { allow_flashcall: false, current_number: false, allow_app_hash: false, allow_missed_call: false, allow_firebase: false, logout_tokens: None, token: None, app_sandbox: None, unknown_number: false }.into();
        let ask = f::auth::SendCode { phone_number: phone.into(), api_id, api_hash: api_hash.into(), settings };
        let got = match self.says(&ask).await {
            Err(Refused::Said(what, dc)) if matches!(&*what, "PHONE_MIGRATE" | "NETWORK_MIGRATE" | "USER_MIGRATE") => { self.moves(dc as i32).await.map_err(Refused::Else)?; self.says(&ask).await }
            got => got,
        }?;
        match got { enums::auth::SentCode::Code(c) => Ok(c.phone_code_hash), _ => Err(Refused::Else("it wants something this app can't do. Sign in with Telegram's own app first".into())) }
    }

    async fn moves(&self, dc: i32) -> Result<(), String> {
        use grammers_session::Session;
        let old = self.session.home_dc_id().map_err(|e| e.to_string())?;
        self.handle.thin.disconnect_from_dc(old);
        self.session.set_home_dc_id(dc).await.map_err(|e| e.to_string())
    }

    /// Two-step verification: what is sent proves that the password is known, and is not the password.
    async fn password(&self, word: &str) -> Result<(), Refused> {
        let enums::account::Password::Password(asked) = self.says(&f::account::GetPassword {}).await?;
        let known = matches!(asked.current_algo, Some(enums::PasswordKdfAlgo::Sha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow(_))) && asked.srp_b.is_some() && asked.srp_id.is_some();
        if !known { return Err(Refused::Else("it asks for the password in a way this app doesn't know".into())) }
        match self.client.check_password(PasswordToken::new(asked), word).await {
            Ok(_) => Ok(()),
            Err(SignInError::InvalidPassword(_)) => Err(Refused::Said("PASSWORD_HASH_INVALID".into(), 0)),
            Err(SignInError::Other(e)) => Err(self.refused(e)),
            Err(e) => Err(Refused::Else(e.to_string())),
        }
    }
}

impl SigningIn {
    fn set(&self, state: &'static str, detail: impl Into<String>) -> Value { { let mut now = lock(&self.now); (now.state, now.detail, now.at) = (state, detail.into(), clock::now()); } self.status() }

    fn status(&self) -> Value {
        let now = lock(&self.now);
        let late = matches!(now.state, "code" | "password") && clock::now() - now.at > GIVES_UP;
        let (state, detail) = if late { ("failed", "It took too long, so Telegram's code has expired. Start again.") } else { (now.state, &*now.detail) };
        json!({ "state": state, "detail": detail, "index": now.index, "phone": now.phone })
    }
    fn but(&self, detail: &str) -> Value { let mut now = self.status(); now["detail"] = detail.into(); now }

    /// Where it has got to. Once Telegram let it in the account is stored here, so it is there by the time the page sees "done".
    pub fn how(&self, p: &Paths) -> Answer {
        let mut now = self.status();
        let Some((done, was)) = ({ let mut n = lock(&self.now); if n.state == "done" { n.done.take().map(|d| (d, n.clone())) } else { None } }) else { return Ok(now.into()) };
        let all = [("session", done.session.clone()), ("api_id", done.api_id.to_string()), ("api_hash", done.api_hash.clone()), ("phone", was.phone.clone())];
        let (n, rows) = match slots::signed_in(p, "telegram", "phone", &all, &done.proxy) { Ok(got) => got, Err(e) => { lock(&self.now).done = Some(done); return Err(e) } };
        { let mut n = lock(&self.now); if n.n == was.n { *n = Now { n: n.n, ..Now::default() } } }
        for (k, v) in [("index", json!(n)), ("slots", rows), ("name", json!(done.name)), ("username", json!(done.username))] { now[k] = v }
        Ok(Done(now, Some(json!({ "what": "env" }))))
    }

    /// Asks Telegram for a code. One that signs in again uses what is stored of it.
    pub async fn start(self: &Arc<Self>, p: &Paths, b: &Value) -> Answer {
        let index = match &b["index"] { i if !py::truthy(i) => 0, i => py::int(i).ok_or(No(axum::http::StatusCode::BAD_REQUEST, "Which account?".into()))? };
        let had = { let p = p.clone(); tokio::task::spawn_blocking(move || slots::stored(&p, "telegram", index)).await.unwrap_or_else(|_| no(500, "That did not work."))? };
        // The pair is the same for every account on one app, so the first one's stands in for either half that was left blank.
        let or = |field: &str| Some(py::text_or_empty(&b[field])).filter(|x| !x.is_empty()).or_else(|| had.get(field).map(py::text_or_empty)).unwrap_or_default();
        let proxy = py::text_or_empty(&b["proxy"]).trim().to_string();
        if let Some(why) = address::proxy_problem(&proxy, "telegram") { return no(400, why) }
        let (Some(api_id), Some(api_hash)) = (or("api_id").trim().parse::<i32>().ok().filter(|n| *n > 0), hash(&or("api_hash"))) else {
            return Ok(failed("That api_id or api_hash does not look right. Both come from my.telegram.org, under API development tools.").into())
        };
        let phone = if index > 0 { or("phone") } else { py::text_or_empty(&b["phone"]) };
        let Some(phone) = number(&phone) else { return Ok(failed("That is not a phone number. Write it with its country code.").into()) };
        let mut one = self.one.lock().await;
        *one = None;
        let n = { let mut now = lock(&self.now); *now = Now { state: "sending", at: clock::now(), index, phone: phone.clone(), n: now.n + 1, ..Now::default() }; now.n };
        let tg = Telegram::line(Kept::new(address::proxy(&proxy)), api_id, Pace::new(0.0, 0.0, 1, String::new())).0;
        let asked = timeout(Duration::from_secs(45), tg.code(&phone, api_id, &api_hash)).await;
        let code = match asked.unwrap_or_else(|_| Err(Refused::Else("no answer from it. Is the internet, or its proxy, reachable?".into()))) {
            Ok(code) => code,
            Err(e) => return Ok(self.set("failed", match &e {
                Refused::Said(what, n) => match &**what {
                    "API_ID_INVALID" => "Telegram refused that api_id and api_hash pair.".into(),
                    "PHONE_NUMBER_INVALID" => "Telegram does not know that number.".into(),
                    "PHONE_NUMBER_BANNED" => "Telegram has banned that number.".into(),
                    "PHONE_NUMBER_FLOOD" => "That number asked for a code too many times. Try again tomorrow.".into(),
                    "FLOOD_WAIT" | "FLOOD_PREMIUM_WAIT" => format!("Telegram asked to wait {n} s before trying again."),
                    _ => e.told(),
                },
                _ => e.told(),
            }).into()),
        };
        *one = Some(Try { tg, api_id, api_hash, phone, code, proxy });
        // One that nobody finishes doesn't hold a connection for good.
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            sleep(Duration::from_secs_f64(GIVES_UP * 2.0)).await;
            if let Some(me) = me.upgrade() { let mut one = me.one.lock().await; if lock(&me.now).n == n { *one = None } }
        });
        Ok(self.set("code", "Telegram sent a code. It is in your Telegram app, or in a text message.").into())
    }

    /// The code, as it was typed.
    pub async fn code(&self, b: &Value) -> Value {
        let code: String = py::text_or_empty(&b["code"]).chars().filter(char::is_ascii_digit).take(12).collect();
        if code.is_empty() { return self.but("That is not a code.") }
        let mut one = self.one.lock().await;
        let Some(t) = one.as_ref().filter(|_| lock(&self.now).state == "code") else { return nothing("a code") };
        match t.tg.says(&f::auth::SignIn { phone_number: t.phone.clone(), phone_code_hash: t.code.clone(), phone_code: Some(code), email_verification: None }).await {
            Ok(enums::auth::Authorization::Authorization(_)) => self.finish(&mut one).await,
            Ok(enums::auth::Authorization::SignUpRequired(_)) => { *one = None; self.set("failed", NOBODY) }
            Err(e) if e.is("PHONE_NUMBER_UNOCCUPIED") => { *one = None; self.set("failed", NOBODY) }
            Err(e) if e.is("SESSION_PASSWORD_NEEDED") => self.set("password", "This account has two-step verification. Its password finishes it."),
            Err(e) if e.is("PHONE_CODE_INVALID") => self.set("code", "That code is not right."),
            Err(e) if e.is("PHONE_CODE_EXPIRED") => { *one = None; self.set("failed", "That code has expired. Start again.") }
            Err(e) => self.set("code", e.told()),
        }
    }

    /// The password of two-step verification. It is never kept.
    pub async fn password(&self, b: &Value) -> Value {
        let word = py::text_or_empty(&b["password"]);
        if word.is_empty() { return self.but("That is not a password.") }
        let mut one = self.one.lock().await;
        let Some(t) = one.as_ref().filter(|_| lock(&self.now).state == "password") else { return nothing("a password") };
        match t.tg.password(&word).await {
            Ok(()) => self.finish(&mut one).await,
            Err(e) if e.is("PASSWORD_HASH_INVALID") => self.set("password", "That password is not right."),
            Err(e) if e.is("PHONE_PASSWORD_FLOOD") => self.set("password", "Too many wrong passwords. Telegram wants you to wait a while."),
            Err(e) => self.set("password", e.told()),
        }
    }

    /// It is in: what to store of it, for when the page asks how it went.
    async fn finish(&self, one: &mut Option<Try>) -> Value {
        let Some(t) = one.take() else { return self.status() };
        let me = t.tg.says(&f::users::GetUsers { id: vec![enums::InputUser::UserSelf] }).await.ok().and_then(|all| all.into_iter().next());
        let (name, username) = match me { Some(enums::User::User(u)) => ([u.first_name, u.last_name].into_iter().flatten().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" ").trim().to_string(), u.username.unwrap_or_default()), _ => Default::default() };
        let Some(session) = t.tg.session.text() else { return self.set("failed", "That did not work. Start again.") };
        let who = if name.is_empty() { t.phone } else { name.clone() };
        lock(&self.now).done = Some(Login { session, api_id: t.api_id, api_hash: t.api_hash, name, username, proxy: t.proxy });
        self.set("done", format!("Signed in as {who}."))
    }

    /// Forgets it and lets the connection go.
    pub async fn cancel(&self) -> Value {
        *self.one.lock().await = None;
        { let mut now = lock(&self.now); *now = Now { n: now.n + 1, ..Now::default() }; }
        self.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_number_as_people_type_it() {
        for (typed, is) in [("+33 6 12 34 56 78", "+33612345678"), ("0033612345678", "+33612345678"), ("(415) 555-0100", "+4155550100")] { assert_eq!(number(typed).as_deref(), Some(is)) }
        for bad in ["", "12", "me", "123456789012345678901"] { assert!(number(bad).is_none(), "{bad}") }
        assert_eq!(hash(&format!(" {} ", "AB".repeat(16))), Some("ab".repeat(16)));
        assert!(hash("ab").is_none() && hash(&"xy".repeat(16)).is_none());
    }
}
