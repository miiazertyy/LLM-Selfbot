//! WhatsApp, as a device linked to a phone: no browser and no Node. whatsapp-rust speaks its protocol; what a device knows is kept in
//! store.rs, what carries the bytes is pipe.rs, and what the account does with it is bridge/whatsapp.rs.
pub mod link;
mod old;
mod pipe;
mod store;
pub mod what;
pub use {pipe::Pipe, store::Store};

use crate::paths::Paths;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::mpsc;
use whatsapp_rust::{ConflictKind, PresencePolicy, ProtocolTerminalReason, RunCompletionReason, TokioRuntime, bot::Bot, handshake::NoiseCertPolicy, pair_code::PairCodeOptions, types::events::{ConnectFailureReason, Event, EventHandler, EventInterest, EventKind}, wacore::store::DevicePropsOverride, waproto::whatsapp::device_props::PlatformType};

/// The made-up WhatsApp the tests run against: its address on this computer.
fn made_up() -> Option<String> { std::env::var("LLMSELFBOT_WHATSAPP").ok().filter(|at| at.starts_with("127.0.0.1:")) }

/// Where what a number was linked with is kept.
pub fn folder(p: &Paths, number: &str) -> PathBuf { p.config(&format!("whatsapp-{number}-auth")) }
pub fn is_linked(p: &Paths, number: &str) -> bool { let at = folder(p, number); at.join("keys.db").is_file() || old::is_there(&at) }

/// What a number was linked with, to go on as that device.
pub fn keys(p: &Paths, number: &str) -> Result<Store, String> {
    let (at, file) = (folder(p, number), folder(p, number).join("keys.db"));
    if !file.is_file() { old::takes_over(&at, &file)? }
    Store::at(&file).map_err(|e| e.to_string())
}

/// What happens on a line, in the order it happens.
pub type Told = mpsc::UnboundedReceiver<Arc<Event>>;
struct Ear(mpsc::UnboundedSender<Arc<Event>>);
impl EventHandler for Ear {
    fn handle_event(&self, e: Arc<Event>) { let _ = self.0.send(e); }
    fn interest(&self) -> EventInterest {
        use EventKind::*;
        EventInterest::of(&[Connected, Disconnected, PairSuccess, PairError, PairingQrCode, PairingCode, PairingCodeError, PairingQrCodesExhausted, QrScannedWithoutMultidevice, Messages, ChatPresence, ContactUpdate, IncomingCall, TemporaryBan, SelfPushNameUpdated])
    }
}

/// A line to WhatsApp, not opened yet. `phone`: link it by a code that is typed in on the phone with this number.
pub async fn line(store: Store, by: Pipe, phone: Option<&str>) -> Result<(Bot, Told), String> {
    let (to, told) = mpsc::unbounded_channel();
    // What the phone lists it as, under its linked devices.
    let named = DevicePropsOverride::new().with_os("LLMSelfbot").with_platform_type(PlatformType::DESKTOP);
    let mut b = Bot::builder().with_backend(store).with_transport_factory(by.clone()).with_http_client(by).with_runtime(TokioRuntime).with_event_handler(Ear(to)).with_device_props(named)
        // Shown as online on every connection, the phone would stop saying that something came in.
        .with_presence_policy(PresencePolicy::Manual).skip_history_sync();
    if made_up().is_some() { b = b.with_noise_cert_policy(NoiseCertPolicy::DangerSkipCertChainVerify) }
    if let Some(n) = phone { b = b.with_pair_code(PairCodeOptions { phone_number: n.into(), ..PairCodeOptions::default() }) }
    Ok((b.build().await.map_err(|e| e.to_string())?, told))
}

/// Why a line ended for good, and what helps. A line that dropped is opened again by itself.
pub enum Over { Unlinked(&'static str), Later(&'static str, f64) }

pub fn over(why: &RunCompletionReason) -> Over {
    const UNLINKED: Over = Over::Unlinked("The phone unlinked it. Link it again on the Accounts page.");
    const BLOCKED: Over = Over::Unlinked("WhatsApp has blocked this account.");
    let RunCompletionReason::AutoReconnectDisabled { protocol_error: Some(why), .. } = why else { return Over::Later("The connection dropped; it comes back by itself.", 5.0) };
    match why {
        ProtocolTerminalReason::Conflict(ConflictKind::Replaced) => Over::Later("The same link is being used somewhere else.", 60.0),
        ProtocolTerminalReason::Conflict(ConflictKind::DeviceRemoved) | ProtocolTerminalReason::StreamErrorCode(401) => UNLINKED,
        ProtocolTerminalReason::StreamErrorCode(403) => BLOCKED,
        ProtocolTerminalReason::InvalidPrimaryIdentity => Over::Unlinked("WhatsApp doesn't take this link any more. Link it again on the Accounts page."),
        ProtocolTerminalReason::ConnectFailure(r) => match r {
            ConnectFailureReason::TempBanned => Over::Later("WhatsApp has locked this account for a while. It tries again every hour.", 3600.0),
            ConnectFailureReason::AccountLocked => BLOCKED,
            ConnectFailureReason::ClientOutdated => Over::Later("WhatsApp wants a newer version of this app. It tries again every hour.", 3600.0),
            r if r.is_logged_out() => UNLINKED,
            _ => Over::Later("WhatsApp didn't let it in; it tries again.", 60.0),
        },
        _ => Over::Later("The connection dropped; it comes back by itself.", 5.0),
    }
}
