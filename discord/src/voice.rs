//! File/reader voice playback with a guarded FIFO and opt-in PCM receive.

mod receive;
pub use receive::VoiceFrame;

use crate::{
    error::{Error, Result},
    model::{ChannelId, GuildId},
};
use songbird::{
    events::{Event, EventContext, EventData, EventHandler, TrackEvent},
    tracks::Track,
    Songbird,
};
use std::{
    collections::VecDeque,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

/// Internal manager shared by Bot, Context and every VoiceCall handle.
#[derive(Debug)]
pub(crate) struct VoiceManager {
    pub(crate) songbird: Arc<Songbird>,
    queues: dashmap::DashMap<GuildId, Arc<Mutex<QueueState>>>,
    receivers: dashmap::DashMap<GuildId, Arc<receive::Receiver>>,
}

impl VoiceManager {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            songbird: Songbird::serenity(),
            queues: dashmap::DashMap::new(),
            receivers: dashmap::DashMap::new(),
        })
    }
}

impl std::ops::Deref for VoiceManager {
    type Target = Songbird;
    fn deref(&self) -> &Songbird {
        &self.songbird
    }
}

/// Description of a queued or current source, without exposing its reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceSource {
    /// A local file path, opened lazily by Songbird.
    File(PathBuf),
    /// A reader identified by the caller's display label, not a filesystem path.
    Stream(String),
}

impl VoiceSource {
    fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::File(path) => Some(path),
            Self::Stream(_) => None,
        }
    }

    fn label(&self) -> String {
        match self {
            Self::File(path) => path.display().to_string(),
            Self::Stream(label) => label.clone(),
        }
    }
}

/// An owned, single-use audio input for [`VoiceCall::enqueue_source`].
///
/// A reader is consumed incrementally; the framework does not load it into a
/// file or buffer the entire input. Dropping a queued source releases its reader.
/// Probing/decoding errors are asynchronous and use the normal queue error path.
///
/// ```no_run
/// use discord::{prelude::*, voice::AudioSource};
/// async fn queue_stream(call: &VoiceCall, reader: impl std::io::Read + Send + Sync + 'static) -> Result<()> {
///     call.enqueue_source(AudioSource::reader("live source", reader)).await?;
///     Ok(())
/// }
/// ```
pub struct AudioSource {
    source: VoiceSource,
    input: songbird::input::Input,
}

impl std::fmt::Debug for AudioSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioSource")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

impl AudioSource {
    /// Create a local-file input; no file is opened until playback starts.
    pub fn file(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        Self {
            source: VoiceSource::File(path.clone()),
            input: songbird::input::File::new(path).into(),
        }
    }

    /// Create a non-seekable encoded stream, for example a WAV or MP3 reader.
    ///
    /// `label` is only for inspection/logging. The reader must supply a format
    /// supported by Symphonia without seeking. `Read::read` returning zero means
    /// permanent EOF; bound blocking I/O in the reader itself so stop/drop can
    /// finish. Construction does no I/O and does not require a Tokio runtime.
    pub fn reader(label: impl Into<String>, reader: impl Read + Send + Sync + 'static) -> Self {
        use songbird::input::{core::io::ReadOnlySource, AudioStream, Input, LiveInput};
        Self {
            source: VoiceSource::Stream(label.into()),
            input: Input::Live(
                LiveInput::Raw(AudioStream {
                    input: Box::new(ReadOnlySource::new(reader)),
                }),
                None,
            ),
        }
    }
}

impl From<PathBuf> for AudioSource {
    fn from(path: PathBuf) -> Self {
        Self::file(path)
    }
}

struct Entry {
    source: VoiceSource,
    input: Option<songbird::input::Input>,
    token: Arc<()>,
    handle: Option<songbird::tracks::TrackHandle>,
    paused: bool,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry")
            .field("source", &self.source)
            .field("paused", &self.paused)
            .finish_non_exhaustive()
    }
}

impl Entry {
    fn new(source: AudioSource) -> Self {
        Self {
            source: source.source,
            input: Some(source.input),
            token: Arc::new(()),
            handle: None,
            paused: false,
        }
    }
}

#[derive(Debug, Default)]
struct QueueState {
    current: Option<Entry>,
    waiting: VecDeque<AudioSource>,
}

impl QueueState {
    fn enqueue(&mut self, source: impl Into<AudioSource>) -> usize {
        let source = source.into();
        if self.current.is_none() {
            self.current = Some(Entry::new(source));
            0
        } else {
            self.waiting.push_back(source);
            self.waiting.len()
        }
    }
    fn advance(&mut self) {
        self.current = self.waiting.pop_front().map(Entry::new);
    }
    fn complete(&mut self, token: &Arc<()>) -> bool {
        if !self
            .current
            .as_ref()
            .is_some_and(|entry| Arc::ptr_eq(&entry.token, token))
        {
            return false;
        }
        self.advance();
        true
    }
    fn stop(&mut self) {
        self.current = None;
        self.waiting.clear();
    }

    fn file_paths(&self) -> Vec<PathBuf> {
        self.waiting
            .iter()
            .filter_map(|entry| entry.source.path().cloned())
            .collect()
    }
}

/// Guild voice controls. Clones and subsequent joins share one queue.
///
/// Enable voice with `Bot::new("!").voice(true)` before starting the gateway.
/// Audio paths should be selected by the bot operator rather than taken from user input.
///
/// ```no_run
/// use discord::prelude::*;
///
/// #[command]
/// async fn play(ctx: Context) -> Result<()> {
///     let call: VoiceCall = ctx.join_voice().await?;
///     call.play_file("audio/example.wav").await?;
///     Ok(())
/// }
/// ```
#[derive(Clone)]
pub struct VoiceCall {
    guild_id: GuildId,
    manager: Arc<VoiceManager>,
    queue: Arc<Mutex<QueueState>>,
}

pub(crate) struct VoiceManagerKey;

impl serenity::prelude::TypeMapKey for VoiceManagerKey {
    type Value = Arc<VoiceManager>;
}

impl VoiceCall {
    /// Get an existing guild call from a `Bot` gateway event without joining.
    pub async fn from_event(ctx: &crate::gateway::EventContext, guild_id: GuildId) -> Option<Self> {
        let manager = ctx.data.read().await.get::<VoiceManagerKey>()?.clone();
        manager.get(guild_id)?;
        Some(Self::new(guild_id, manager))
    }

    pub(crate) fn new(guild_id: GuildId, manager: Arc<VoiceManager>) -> Self {
        let queue = manager.queues.entry(guild_id).or_default().clone();
        Self {
            guild_id,
            manager,
            queue,
        }
    }

    /// Leave and clear all tracks, even if the gateway disconnect fails.
    pub async fn leave(&self) -> Result<()> {
        let mut queue = self.queue.lock().await;
        queue.stop();
        if let Some((_, receiver)) = self.manager.receivers.remove(&self.guild_id) {
            receiver.disable().await;
        }
        if let Some(call) = self.manager.get(self.guild_id) {
            call.lock().await.stop();
        }
        self.manager
            .remove(self.guild_id)
            .await
            .map_err(|e| Error::other(format!("voice error: {e}")))
    }

    /// Join or move the call without changing the queue.
    pub async fn move_to(&self, channel_id: ChannelId) -> Result<()> {
        self.manager
            .join(self.guild_id, channel_id)
            .await
            .map(|_| ())
            .map_err(|e| Error::other(format!("voice error: {e}")))
    }

    /// Stop current audio and discard every waiting file. Safe when inactive.
    pub async fn stop(&self) -> Result<()> {
        let mut queue = self.queue.lock().await;
        queue.stop();
        if let Some(call) = self.manager.get(self.guild_id) {
            call.lock().await.stop();
        }
        Ok(())
    }

    /// Enqueue a local file; 0 means started, 1 means first waiting.
    /// Files open/decode asynchronously; errors are logged and skipped.
    pub async fn enqueue_file(&self, path: impl AsRef<Path>) -> Result<usize> {
        self.insert(AudioSource::file(path), false).await
    }

    /// Play immediately, replacing current audio and discarding waiting files.
    /// Diagnostic track events and the position monitor retain the `[voice]`
    /// stderr logging used to diagnose lazy decoder failures.
    pub async fn play_file(&self, path: impl AsRef<Path>) -> Result<()> {
        self.insert(AudioSource::file(path), true).await.map(|_| ())
    }

    /// Enqueue an owned file or reader in the same FIFO. Zero means started.
    /// All existing controls and terminal-event guards apply to stream tracks too.
    pub async fn enqueue_source(&self, source: AudioSource) -> Result<usize> {
        self.insert(source, false).await
    }

    /// Play a source immediately, replacing current audio and clearing the FIFO.
    pub async fn play_source(&self, source: AudioSource) -> Result<()> {
        self.insert(source, true).await.map(|_| ())
    }

    async fn insert(&self, source: AudioSource, replace: bool) -> Result<usize> {
        let mut queue = self.queue.lock().await;
        let call = self
            .manager
            .get(self.guild_id)
            .ok_or_else(|| Error::other("not connected to voice; join a channel first"))?;
        let mut call = call.lock().await;
        if replace {
            queue.stop();
            call.stop();
        }
        let position = queue.enqueue(source);
        if position == 0 {
            self.start_current(&mut queue, &mut call, replace);
        }
        Ok(position)
    }

    /// Skip immediately to the next file. Safe on an empty queue.
    pub async fn skip(&self) -> Result<()> {
        let mut queue = self.queue.lock().await;
        if queue.current.is_none() {
            return Ok(());
        }
        queue.advance();
        if let Some(call) = self.manager.get(self.guild_id) {
            let mut call = call.lock().await;
            call.stop();
            self.start_current(&mut queue, &mut call, false);
        } else {
            queue.stop();
        }
        Ok(())
    }

    /// Pause the current track. Does nothing when idle.
    pub async fn pause(&self) -> Result<()> {
        self.set_paused(true).await
    }

    /// Resume the current track. Does nothing when idle.
    pub async fn resume(&self) -> Result<()> {
        self.set_paused(false).await
    }

    async fn set_paused(&self, paused: bool) -> Result<()> {
        let mut queue = self.queue.lock().await;
        let Some(entry) = queue.current.as_mut() else {
            return Ok(());
        };
        if let Some(handle) = &entry.handle {
            if paused {
                handle.pause()
            } else {
                handle.play()
            }
            .map_err(|e| Error::other(format!("voice error: {e}")))?;
            entry.paused = paused;
        }
        Ok(())
    }

    /// Whether the current track was requested to pause, not mixer telemetry.
    /// Returns false when idle; every new track starts unpaused.
    pub async fn is_paused(&self) -> bool {
        self.queue
            .lock()
            .await
            .current
            .as_ref()
            .is_some_and(|entry| entry.paused)
    }

    /// Set current-track gain (0.0–2.0 inclusive, 1.0 is normal volume).
    /// Valid values do nothing when idle. Each new track starts at 1.0.
    pub async fn set_volume(&self, level: f32) -> Result<()> {
        if !(0.0..=2.0).contains(&level) {
            return Err(Error::other(
                "voice volume must be between 0.0 and 2.0 inclusive",
            ));
        }
        let queue = self.queue.lock().await;
        if let Some(handle) = queue
            .current
            .as_ref()
            .and_then(|entry| entry.handle.as_ref())
        {
            handle
                .set_volume(level)
                .map_err(|e| Error::other(format!("voice error: {e}")))?;
        }
        Ok(())
    }

    /// Waiting local paths in FIFO order, excluding current audio and streams.
    /// Use [`Self::queue_sources`] to include stream labels.
    pub async fn queue(&self) -> Vec<PathBuf> {
        self.queue.lock().await.file_paths()
    }

    /// Current local file, including while opening/decoding; `None` for a stream.
    /// Use [`Self::now_playing_source`] to distinguish a stream from an idle queue.
    pub async fn now_playing(&self) -> Option<PathBuf> {
        self.queue
            .lock()
            .await
            .current
            .as_ref()
            .and_then(|entry| entry.source.path().cloned())
    }

    /// Current file path or stream label, including while probing/decoding.
    pub async fn now_playing_source(&self) -> Option<VoiceSource> {
        self.queue
            .lock()
            .await
            .current
            .as_ref()
            .map(|entry| entry.source.clone())
    }

    /// Every waiting source in FIFO order, excluding current audio.
    pub async fn queue_sources(&self) -> Vec<VoiceSource> {
        self.queue
            .lock()
            .await
            .waiting
            .iter()
            .map(|entry| entry.source.clone())
            .collect()
    }

    /// Clear waiting files without interrupting current audio.
    pub async fn clear_queue(&self) {
        self.queue.lock().await.waiting.clear();
    }

    fn start_current(&self, queue: &mut QueueState, call: &mut songbird::Call, monitor: bool) {
        let Some(entry) = &mut queue.current else {
            return;
        };
        let label = entry.source.label();
        let debug = voice_debug();
        if debug {
            eprintln!("[voice] play_file: guild {} <- {label}", self.guild_id);
        }
        // An entry is submitted exactly once; its metadata remains for inspection.
        let Some(input) = entry.input.take() else {
            return;
        };
        let mut track = Track::new(input);
        let event = TrackCallback {
            guild_id: self.guild_id,
            manager: Arc::downgrade(&self.manager),
            token: entry.token.clone(),
            label: label.clone(),
        };
        // Attach before submitting: even an immediate probe failure is observed.
        for kind in [
            TrackEvent::Playable,
            TrackEvent::Play,
            TrackEvent::End,
            TrackEvent::Error,
        ] {
            track.events.add_event(
                EventData::new(Event::Track(kind), event.clone()),
                std::time::Duration::ZERO,
            );
        }
        let handle = call.play_only(track);
        if monitor && debug {
            tokio::spawn(monitor_track(handle.clone(), label));
        }
        entry.handle = Some(handle);
    }
}

fn voice_debug() -> bool {
    std::env::var("DISCORD_VOICE_DEBUG").as_deref() == Ok("1")
}

#[derive(Clone)]
struct TrackCallback {
    guild_id: GuildId,
    manager: Weak<VoiceManager>,
    token: Arc<()>,
    label: String,
}

impl TrackCallback {
    async fn complete(&self) {
        let Some(manager) = self.manager.upgrade() else {
            return;
        };
        let call = VoiceCall::new(self.guild_id, manager);
        let mut queue = call.queue.lock().await;
        // Error + End and callbacks after skip/replace/stop/leave all carry
        // the old identity. Only the active token can consume one queue entry.
        if !queue.complete(&self.token) {
            return;
        }
        if let Some(handler) = call.manager.get(self.guild_id) {
            call.start_current(&mut queue, &mut *handler.lock().await, false);
        } else {
            queue.stop();
        }
    }
}

#[async_trait::async_trait]
impl EventHandler for TrackCallback {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        if let EventContext::Track(tracks) = ctx {
            let mut terminal = false;
            for (state, _) in *tracks {
                if matches!(state.playing, songbird::tracks::PlayMode::Errored(_)) || voice_debug()
                {
                    eprintln!(
                        "[voice] track event: mode={:?} position={:?} file={}",
                        state.playing, state.position, self.label
                    );
                }
                terminal |= matches!(
                    state.playing,
                    songbird::tracks::PlayMode::End
                        | songbird::tracks::PlayMode::Stop
                        | songbird::tracks::PlayMode::Errored(_)
                );
            }
            if terminal {
                self.complete().await;
            }
        }
        None
    }
}

/// Position telemetry, enabled only for debugging.
async fn monitor_track(handle: songbird::tracks::TrackHandle, label: String) {
    let mut last_mode = String::new();
    let mut ticks: u32 = 0;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        ticks += 1;
        let info = match handle.get_info().await {
            Ok(info) => info,
            Err(error) => {
                eprintln!("[voice] monitor: get_info failed: {error} file={label}");
                break;
            }
        };
        let mode = format!("{:?}", info.playing);
        if mode != last_mode || ticks.is_multiple_of(5) {
            eprintln!(
                "[voice] monitor: mode={mode} position={:?} file={label}",
                info.position
            );
        }
        last_mode = mode;
        if matches!(
            info.playing,
            songbird::tracks::PlayMode::End
                | songbird::tracks::PlayMode::Stop
                | songbird::tracks::PlayMode::Errored(_)
        ) {
            eprintln!(
                "[voice] monitor: track finished: mode={:?} final_position={:?} file={label}",
                info.playing, info.position
            );
            break;
        }
        if ticks >= 3600 {
            eprintln!("[voice] monitor: giving up after 1h file={label}");
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nonseekable_reader_is_probed_and_really_decoded() {
        use songbird::input::{
            codecs::{get_codec_registry, get_probe},
            Input, LiveInput,
        };
        let mut wav = b"RIFF\x28\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00".to_vec();
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(96_000u32.to_le_bytes());
        wav.extend(b"\x02\x00\x10\x00data\x04\x00\x00\x00\x00\x00\x01\x00");
        let source = AudioSource::reader("nonseekable WAV", std::io::Cursor::new(wav));
        let input = source
            .input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .unwrap();
        let Input::Live(LiveInput::Parsed(mut parsed), _) = input else {
            panic!("stream was not parsed");
        };
        assert!(!parsed.supports_backseek);
        let packet = parsed.format.next_packet().unwrap();
        let decoded = parsed.decoder.decode(&packet).unwrap();
        assert_eq!(decoded.spec().rate, 48_000);
        assert_eq!(decoded.frames(), 2);
    }

    #[tokio::test]
    async fn malformed_reader_reports_a_decoder_error() {
        use songbird::input::codecs::{get_codec_registry, get_probe};
        let source = AudioSource::reader("bad", std::io::Cursor::new(b"not audio"));
        assert!(source
            .input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn mixed_fifo_retains_identity_controls_and_source_inspection() {
        let call = VoiceCall::new(GuildId::new(1), VoiceManager::new());
        let token = {
            let mut queue = call.queue.lock().await;
            assert_eq!(queue.enqueue(path("first.wav")), 0);
            assert_eq!(
                queue.enqueue(AudioSource::reader("radio", std::io::empty())),
                1
            );
            assert_eq!(queue.enqueue(path("last.wav")), 2);
            queue.current.as_ref().unwrap().token.clone()
        };
        assert_eq!(call.queue().await, [path("last.wav")]);
        assert_eq!(
            call.queue_sources().await,
            [
                VoiceSource::Stream("radio".into()),
                VoiceSource::File(path("last.wav"))
            ]
        );
        assert!(call.queue.lock().await.complete(&token));
        assert!(!call.queue.lock().await.complete(&token));
        assert_eq!(call.now_playing().await, None);
        assert_eq!(
            call.now_playing_source().await,
            Some(VoiceSource::Stream("radio".into()))
        );
        assert!(!call.is_paused().await);
        call.clear_queue().await;
        assert!(call.queue_sources().await.is_empty());
        assert!(call.now_playing_source().await.is_some());
        call.stop().await.unwrap();
        assert!(call.now_playing_source().await.is_none());
    }

    #[test]
    fn queued_readers_are_not_read_and_are_dropped_on_clear_and_stop() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Reader(Arc<AtomicUsize>);
        impl Read for Reader {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                panic!("queued reader must not be read");
            }
        }
        impl Drop for Reader {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let drops = Arc::new(AtomicUsize::new(0));
        let mut queue = QueueState::default();
        queue.enqueue(AudioSource::reader("current", Reader(drops.clone())));
        queue.enqueue(AudioSource::reader("waiting", Reader(drops.clone())));
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        queue.waiting.clear();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        queue.stop();
        assert_eq!(drops.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn source_controls_without_connection_do_not_start_a_reader() {
        let call = VoiceCall::new(GuildId::new(1), VoiceManager::new());
        assert!(call
            .enqueue_source(AudioSource::reader("one", std::io::empty()))
            .await
            .is_err());
        assert!(call
            .play_source(AudioSource::reader("two", std::io::empty()))
            .await
            .is_err());
        assert!(call.now_playing_source().await.is_none());
        assert!(call.queue_sources().await.is_empty());
    }
    #[tokio::test]
    async fn songbird_probes_generated_pcm_wav() {
        use songbird::input::{
            codecs::{get_codec_registry, get_probe},
            File, Input,
        };
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = Cleanup(std::env::temp_dir().join(format!(
            "discordrust-wave-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        )));
        std::fs::create_dir(&dir.0).unwrap();
        let file = dir.0.join("sample.wav");
        let mut wav = b"RIFF\x28\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00".to_vec();
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(96_000u32.to_le_bytes());
        wav.extend(b"\x02\x00\x10\x00data\x04\x00\x00\x00\x00\x00\x01\x00");
        std::fs::write(&file, wav).unwrap();
        let input: Input = File::new(file).into();
        input
            .make_playable_async(get_codec_registry(), get_probe())
            .await
            .expect("Songbird must probe and decode PCM WAV with production codec features");
    }

    fn path(name: &str) -> PathBuf {
        PathBuf::from(name)
    }

    #[tokio::test]
    async fn controls_are_track_local_and_volume_rejects_nonfinite_values() {
        let call = VoiceCall::new(GuildId::new(1), VoiceManager::new());
        call.pause().await.unwrap();
        call.resume().await.unwrap();
        assert!(!call.is_paused().await);
        for level in [0.0, 1.0, 2.0] {
            call.set_volume(level).await.unwrap();
        }
        for level in [-0.01, 2.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(call.set_volume(level).await.is_err(), "{level}");
        }
        let token = {
            let mut queue = call.queue.lock().await;
            queue.enqueue(path("first"));
            queue.enqueue(path("second"));
            let entry = queue.current.as_mut().unwrap();
            entry.paused = true;
            entry.token.clone()
        };
        assert!(call.clone().is_paused().await);
        assert!(call.queue.lock().await.complete(&token));
        assert!(!call.is_paused().await);
    }

    #[test]
    fn fifo_skip_empty_single_clear_and_stop() {
        let mut queue = QueueState::default();
        queue.advance();
        assert_eq!(queue.enqueue(path("a")), 0);
        assert_eq!(queue.enqueue(path("b")), 1);
        assert_eq!(queue.enqueue(path("c")), 2);
        assert_eq!(queue.file_paths(), [path("b"), path("c")]);
        queue.advance();
        assert_eq!(
            queue.current.as_ref().unwrap().source,
            VoiceSource::File(path("b"))
        );
        queue.waiting.clear();
        assert_eq!(
            queue.current.as_ref().unwrap().source,
            VoiceSource::File(path("b"))
        );
        queue.advance();
        assert!(queue.current.is_none());
        queue.enqueue(path("d"));
        queue.enqueue(path("e"));
        queue.stop();
        assert!(queue.current.is_none() && queue.waiting.is_empty());
    }

    #[test]
    fn end_and_error_end_advance_once_in_fifo_order() {
        let mut queue = QueueState::default();
        for name in ["a", "b", "c"] {
            queue.enqueue(path(name));
        }
        let a = queue.current.as_ref().unwrap().token.clone();
        assert!(queue.complete(&a)); // natural End
        assert_eq!(
            queue.current.as_ref().unwrap().source,
            VoiceSource::File(path("b"))
        );
        let b = queue.current.as_ref().unwrap().token.clone();
        assert!(queue.complete(&b)); // Error
        assert!(!queue.complete(&b)); // additional End
        assert_eq!(
            queue.current.as_ref().unwrap().source,
            VoiceSource::File(path("c"))
        );
        let c = queue.current.as_ref().unwrap().token.clone();
        assert!(queue.complete(&c));
        assert!(queue.current.is_none());
    }

    #[test]
    fn stale_events_after_skip_replace_stop_leave_do_not_consume_new_tracks() {
        for operation in ["skip", "replace", "stop", "leave"] {
            let mut queue = QueueState::default();
            queue.enqueue(path("old"));
            queue.enqueue(path("next"));
            let old = queue.current.as_ref().unwrap().token.clone();
            if operation == "skip" {
                queue.advance();
            } else {
                queue.stop();
                queue.enqueue(path("new"));
            }
            queue.enqueue(path("waiting"));
            let current = queue.current.as_ref().unwrap().token.clone();
            assert!(!queue.complete(&old), "{operation}");
            assert!(!queue.complete(&old), "duplicate {operation}");
            assert!(Arc::ptr_eq(
                &queue.current.as_ref().unwrap().token,
                &current
            ));
            assert_eq!(queue.file_paths(), [path("waiting")]);
        }
    }

    #[tokio::test]
    async fn shared_handles_and_late_real_callback_are_safe() {
        let manager = VoiceManager::new();
        let call = VoiceCall::new(GuildId::new(1), manager.clone());
        let other = VoiceCall::new(GuildId::new(1), manager.clone());
        let token = {
            let mut queue = call.queue.lock().await;
            queue.enqueue(path("old"));
            queue.enqueue(path("waiting"));
            queue.current.as_ref().unwrap().token.clone()
        };
        assert_eq!(other.queue().await, [path("waiting")]);
        other.clear_queue().await;
        assert_eq!(call.now_playing().await, Some(path("old")));
        other.stop().await.unwrap();
        // Inject the actual completion callback, without a Discord connection.
        let event = TrackCallback {
            guild_id: call.guild_id,
            manager: Arc::downgrade(&manager),
            token,
            label: "old".into(),
        };
        {
            let mut queue = call.queue.lock().await;
            queue.enqueue(path("new"));
            queue.enqueue(path("next"));
        }
        // Drive the real EventHandler with synthetic Songbird track contexts.
        // The disconnected driver supplies an inert handle; no file is opened.
        let mut driver = songbird::Driver::default();
        let handle = driver.play_input(songbird::input::File::new("unused.wav").into());
        let mut state = songbird::tracks::TrackState {
            playing: songbird::tracks::PlayMode::Errored(songbird::tracks::PlayError::Parse(
                Arc::new(songbird::input::core::errors::Error::Unsupported(
                    "fixture probe error",
                )),
            )),
            ..Default::default()
        };
        event.act(&EventContext::Track(&[(&state, &handle)])).await;
        state.playing = songbird::tracks::PlayMode::End;
        event.act(&EventContext::Track(&[(&state, &handle)])).await;
        assert_eq!(call.now_playing().await, Some(path("new")));
        assert_eq!(call.queue().await, [path("next")]);
        assert!(other.leave().await.is_err());
        assert_eq!(call.now_playing().await, None);
        assert!(call.queue().await.is_empty());
    }

    #[tokio::test]
    async fn inactive_enqueue_errors_and_stop_skip_are_safe() {
        let call = VoiceCall::new(GuildId::new(1), VoiceManager::new());
        assert!(call.enqueue_file("missing.wav").await.is_err());
        assert!(call.play_file("missing.wav").await.is_err());
        assert!(call.stop().await.is_ok());
        assert!(call.skip().await.is_ok());
        assert!(call.queue().await.is_empty());
        assert!(call.leave().await.is_err());
    }
}
