//! Per-speaker decoded audio delivered through Songbird's receive events.

use super::VoiceCall;
use crate::{
    error::{Error, Result},
    model::{GuildId, UserId},
};
use songbird::{
    driver::DecodeMode,
    events::{CoreEvent, Event, EventContext, EventHandler},
};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::sync::Mutex;

/// Owned decoded audio for one speaker in a Songbird playout tick.
///
/// Audio is interleaved, native-endian signed 16-bit PCM, stereo at 48 kHz.
/// Ticks normally cover 20 ms after Songbird's jitter buffer; packet loss can
/// produce concealment audio. Empty/missing decoded frames are not delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceFrame {
    /// Guild containing the voice call.
    pub guild_id: GuildId,
    /// Speaker's Discord ID, if a speaking-state event established the mapping.
    /// Joining mid-speech can leave this unknown until the next speaking update.
    pub user_id: Option<UserId>,
    /// RTP synchronization source, available even when the user ID is unknown.
    pub ssrc: u32,
    /// Decoded samples per second per channel (48,000).
    pub sample_rate: u32,
    /// Number of interleaved channels (two).
    pub channels: u8,
    /// Decoded PCM samples, owned by the callback.
    pub samples: Vec<i16>,
}

type Handler = Arc<dyn Fn(VoiceFrame) + Send + Sync>;

#[derive(Default)]
struct State {
    handler: Option<Handler>,
    speakers: HashMap<u32, UserId>,
}

pub(super) struct Receiver {
    guild_id: GuildId,
    installed: AtomicBool,
    state: Mutex<State>,
}

impl std::fmt::Debug for Receiver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Receiver")
            .field("guild_id", &self.guild_id)
            .finish_non_exhaustive()
    }
}

impl Receiver {
    fn new(guild_id: GuildId) -> Self {
        Self {
            guild_id,
            installed: AtomicBool::new(false),
            state: Mutex::default(),
        }
    }

    async fn enable(self: &Arc<Self>, driver: &mut songbird::Driver, handler: Handler) {
        self.state.lock().await.handler = Some(handler);
        // The call/queue lock serializes installs and lifecycle changes.
        if !self.installed.swap(true, Ordering::SeqCst) {
            for event in [
                CoreEvent::SpeakingStateUpdate,
                CoreEvent::VoiceTick,
                CoreEvent::ClientDisconnect,
                CoreEvent::DriverConnect,
                CoreEvent::DriverReconnect,
                CoreEvent::DriverDisconnect,
            ] {
                driver.add_global_event(event.into(), ReceiveEvents(self.clone()));
            }
        }
        let mut config = driver.config().clone();
        config.decode_mode = DecodeMode::Decode(Default::default());
        driver.set_config(config);
    }

    pub(super) async fn disable(&self) {
        let mut state = self.state.lock().await;
        state.handler = None;
        state.speakers.clear();
    }

    async fn speaking(&self, ssrc: u32, user_id: Option<UserId>) {
        let mut state = self.state.lock().await;
        // A new SSRC for the same user invalidates the previous stream identity.
        state
            .speakers
            .retain(|old_ssrc, old_user| *old_ssrc != ssrc && Some(*old_user) != user_id);
        if let Some(user) = user_id {
            state.speakers.insert(ssrc, user);
        }
    }

    async fn deliver(&self, ssrc: u32, samples: Option<&[i16]>) {
        let Some(samples) = samples.filter(|samples| !samples.is_empty()) else {
            return;
        };
        let (handler, user_id) = {
            let state = self.state.lock().await;
            let Some(handler) = state.handler.clone() else {
                return;
            };
            (handler, state.speakers.get(&ssrc).copied())
        };
        handler(VoiceFrame {
            guild_id: self.guild_id,
            user_id,
            ssrc,
            sample_rate: 48_000,
            channels: 2,
            samples: samples.to_vec(),
        });
    }
}

struct ReceiveEvents(Arc<Receiver>);

#[async_trait::async_trait]
impl EventHandler for ReceiveEvents {
    async fn act(&self, event: &EventContext<'_>) -> Option<Event> {
        match event {
            EventContext::SpeakingStateUpdate(speaking) => {
                let user = speaking
                    .user_id
                    .filter(|id| id.0 != 0)
                    .map(|id| UserId::new(id.0));
                self.0.speaking(speaking.ssrc, user).await;
            }
            EventContext::VoiceTick(tick) => {
                for (&ssrc, data) in &tick.speaking {
                    self.0.deliver(ssrc, data.decoded_voice.as_deref()).await;
                }
            }
            EventContext::ClientDisconnect(user) => {
                self.0
                    .state
                    .lock()
                    .await
                    .speakers
                    .retain(|_, id| id.get() != user.user_id.0);
            }
            EventContext::DriverConnect(_)
            | EventContext::DriverReconnect(_)
            | EventContext::DriverDisconnect(_) => self.0.state.lock().await.speakers.clear(),
            _ => {}
        }
        None
    }
}

impl VoiceCall {
    /// Enable decoded receive or replace this guild's existing receive callback.
    ///
    /// Requires an existing call and `Bot::voice(true)`. The synchronous callback
    /// runs on Songbird's event task: keep it brief, forwarding to a bounded
    /// worker channel for slow work. Each nonempty decoded speaker frame is
    /// delivered separately; no mix, file recording or transcript is created.
    /// User identity may be unknown; SSRC is always included. Registration
    /// survives reconnects/moves, with mappings reset on connection changes.
    /// Decode is enabled only while registered, at 48 kHz stereo.
    pub async fn set_audio_receive(
        &self,
        handler: impl Fn(VoiceFrame) + Send + Sync + 'static,
    ) -> Result<()> {
        let _queue = self.queue.lock().await;
        let call = self
            .manager
            .get(self.guild_id)
            .ok_or_else(|| Error::other("not connected to voice; join a channel first"))?;
        let mut call = call.lock().await;
        let receiver = self
            .manager
            .receivers
            .entry(self.guild_id)
            .or_insert_with(|| Arc::new(Receiver::new(self.guild_id)))
            .clone();
        receiver.enable(&mut call, Arc::new(handler)).await;
        Ok(())
    }

    /// Disable PCM delivery and decoding, preserving playback and other events.
    /// An already executing callback may finish; leave also disables delivery.
    pub async fn disable_audio_receive(&self) -> Result<()> {
        let _queue = self.queue.lock().await;
        let receiver = self
            .manager
            .receivers
            .get(&self.guild_id)
            .map(|value| value.clone());
        if let Some(receiver) = receiver {
            receiver.disable().await;
        }
        if let Some(call) = self.manager.get(self.guild_id) {
            let mut call = call.lock().await;
            let mut config = call.config().clone();
            config.decode_mode = DecodeMode::Decrypt;
            call.set_config(config);
        }
        Ok(())
    }

    /// Whether this guild has a receive callback registered, not a packet receipt guarantee.
    pub async fn is_receiving_audio(&self) -> bool {
        let receiver = self
            .manager
            .receivers
            .get(&self.guild_id)
            .map(|value| value.clone());
        match receiver {
            Some(receiver) => receiver.state.lock().await.handler.is_some(),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn receiver() -> (Arc<Receiver>, tokio::sync::mpsc::Receiver<VoiceFrame>) {
        let receiver = Arc::new(Receiver::new(GuildId::new(1)));
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        receiver.state.lock().await.handler = Some(Arc::new(move |frame| {
            tx.try_send(frame).unwrap();
        }));
        (receiver, rx)
    }

    #[tokio::test]
    async fn pcm_frames_are_owned_per_speaker_with_explicit_unknown_identity() {
        let (receiver, mut frames) = receiver().await;
        receiver.speaking(7, Some(UserId::new(42))).await;
        let mut samples = vec![i16::MIN, 0, i16::MAX, 1];
        receiver.deliver(7, Some(&samples)).await;
        receiver.deliver(8, Some(&[2, 3])).await;
        samples[0] = 0;
        let known = frames.try_recv().unwrap();
        assert_eq!(known.user_id, Some(UserId::new(42)));
        assert_eq!(
            (
                known.guild_id.get(),
                known.ssrc,
                known.sample_rate,
                known.channels
            ),
            (1, 7, 48_000, 2)
        );
        assert_eq!(known.samples[0], i16::MIN);
        let unknown = frames.try_recv().unwrap();
        assert_eq!((unknown.ssrc, unknown.user_id), (8, None));
        receiver.deliver(7, None).await;
        receiver.deliver(7, Some(&[])).await;
        assert!(frames.try_recv().is_err());
    }

    #[tokio::test]
    async fn speaking_updates_reassign_ssrc_and_disconnect_removes_user() {
        let (receiver, mut frames) = receiver().await;
        let events = ReceiveEvents(receiver.clone());
        let speaking: songbird::model::payload::Speaking =
            serde_json::from_value(serde_json::json!({
                "speaking": 1, "delay": 0, "ssrc": 7, "user_id": "42"
            }))
            .unwrap();
        events
            .act(&EventContext::SpeakingStateUpdate(speaking))
            .await;
        receiver.speaking(9, Some(UserId::new(42))).await;
        receiver.deliver(7, Some(&[1, 2])).await;
        receiver.deliver(9, Some(&[3, 4])).await;
        assert_eq!(frames.try_recv().unwrap().user_id, None);
        assert_eq!(frames.try_recv().unwrap().user_id, Some(UserId::new(42)));
        receiver.speaking(9, Some(UserId::new(43))).await;
        let disconnect = songbird::model::payload::ClientDisconnect {
            user_id: songbird::model::id::UserId(43),
        };
        events
            .act(&EventContext::ClientDisconnect(disconnect))
            .await;
        receiver.deliver(9, Some(&[5, 6])).await;
        assert_eq!(frames.try_recv().unwrap().user_id, None);
    }

    #[tokio::test]
    async fn receive_callback_replacement_and_disable() {
        let (receiver, mut frames) = receiver().await;
        let mut driver = songbird::Driver::default();
        let (tx, mut replacements) = tokio::sync::mpsc::channel(8);
        let handler: Handler = Arc::new(move |frame| {
            tx.try_send(frame).unwrap();
        });
        receiver.enable(&mut driver, handler.clone()).await;
        receiver.enable(&mut driver, handler).await;
        assert!(driver.config().decode_mode.should_decode());
        receiver.deliver(1, Some(&[0, 1])).await;
        assert!(frames.try_recv().is_err());
        assert!(replacements.try_recv().is_ok());
        assert!(replacements.try_recv().is_err());
        receiver.disable().await;
        receiver.deliver(1, Some(&[0, 1])).await;
        assert!(replacements.try_recv().is_err());
        assert!(receiver.state.lock().await.speakers.is_empty());
    }

    #[tokio::test]
    async fn receive_controls_without_a_call_are_explicit_and_safe() {
        let call = VoiceCall::new(GuildId::new(1), super::super::VoiceManager::new());
        assert!(!call.is_receiving_audio().await);
        assert!(call.set_audio_receive(|_| {}).await.is_err());
        call.disable_audio_receive().await.unwrap();
        assert!(!call.is_receiving_audio().await);
    }

    #[tokio::test]
    async fn leave_disables_and_removes_receive_state_even_when_disconnect_fails() {
        let manager = super::super::VoiceManager::new();
        let call = VoiceCall::new(GuildId::new(1), manager.clone());
        let (receiver, mut frames) = receiver().await;
        manager.receivers.insert(GuildId::new(1), receiver.clone());
        assert!(call.is_receiving_audio().await);
        assert!(call.leave().await.is_err());
        assert!(!call.is_receiving_audio().await);
        receiver.deliver(1, Some(&[1, 2])).await;
        assert!(frames.try_recv().is_err());
        assert!(manager.receivers.is_empty());
    }
}
