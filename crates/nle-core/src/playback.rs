//! Bounded multi-threaded playback pipeline: IO → decode → render → UI display,
//! joined by bounded blocking queues, with an audio-master A/V sync clock and
//! dropped/repeated frame telemetry. No unbounded task fan-out is possible:
//! every channel has a fixed capacity and all worker threads are joined on drop.

use crate::ffi::{MediaDecoder, RationalFps};
use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Error returned by a bounded queue push/pop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueError<T> {
    Full(T),
    Closed(T),
    Timeout,
}

impl<T> QueueError<T> {
    #[must_use]
    pub fn into_inner(self) -> Option<T> {
        match self {
            Self::Full(v) | Self::Closed(v) => Some(v),
            Self::Timeout => None,
        }
    }
}

#[derive(Debug)]
struct QueueInner<T> {
    items: VecDeque<T>,
    closed: bool,
}

/// Fixed-capacity MPMC queue. Threads block with condvars; no heap growth past `capacity`.
#[derive(Debug)]
pub struct BoundedQueue<T> {
    capacity: usize,
    inner: Mutex<QueueInner<T>>,
    not_empty: Condvar,
    not_full: Condvar,
}

impl<T> BoundedQueue<T> {
    /// Creates a bounded queue. Capacity is clamped to at least one slot.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            inner: Mutex::new(QueueInner {
                items: VecDeque::with_capacity(capacity.max(1)),
                closed: false,
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
        }
    }

    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .items
            .len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Closes the queue, waking all waiters. Items already queued can still be drained.
    pub fn close(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.closed = true;
        self.not_empty.notify_all();
        self.not_full.notify_all();
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed
    }

    /// Blocking push. Returns `Closed(value)` if the queue is closed.
    pub fn push(&self, value: T) -> Result<(), QueueError<T>> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if guard.closed {
                return Err(QueueError::Closed(value));
            }
            if guard.items.len() < self.capacity {
                guard.items.push_back(value);
                self.not_empty.notify_one();
                return Ok(());
            }
            guard = self
                .not_full
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Non-blocking push. Returns `Full(value)` when no slot is available.
    pub fn try_push(&self, value: T) -> Result<(), QueueError<T>> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.closed {
            return Err(QueueError::Closed(value));
        }
        if guard.items.len() >= self.capacity {
            return Err(QueueError::Full(value));
        }
        guard.items.push_back(value);
        self.not_empty.notify_one();
        Ok(())
    }

    /// Pushes with a bounded wait, returning `Timeout(value)` when the deadline expires.
    pub fn push_timeout(&self, value: T, timeout: Duration) -> Result<(), QueueError<T>> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if guard.closed {
                return Err(QueueError::Closed(value));
            }
            if guard.items.len() < self.capacity {
                guard.items.push_back(value);
                self.not_empty.notify_one();
                return Ok(());
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(QueueError::Timeout);
            };
            let (next, _) = self
                .not_full
                .wait_timeout(guard, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            guard = next;
        }
    }

    /// Non-blocking pop.
    pub fn try_pop(&self) -> Option<T> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let item = guard.items.pop_front();
        if item.is_some() {
            self.not_full.notify_one();
        }
        item
    }

    /// Blocking pop; returns `None` when closed and empty.
    pub fn pop(&self) -> Option<T> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(item) = guard.items.pop_front() {
                self.not_full.notify_one();
                return Some(item);
            }
            if guard.closed {
                return None;
            }
            guard = self
                .not_empty
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Pops with a bounded wait.
    pub fn pop_timeout(&self, timeout: Duration) -> Option<T> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(item) = guard.items.pop_front() {
                self.not_full.notify_one();
                return Some(item);
            }
            if guard.closed {
                return None;
            }
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let (next, _) = self
                .not_empty
                .wait_timeout(guard, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            guard = next;
        }
    }
}

/// Audio-master clock. The audio device (or the paced audio worker in headless runs) calls
/// [`AudioClock::advance`] as PCM samples are consumed; video rendering compares its frame PTS
/// against [`AudioClock::position_frames`].
#[derive(Debug)]
pub struct AudioClock {
    sample_rate: AtomicU32,
    channels: AtomicU32,
    samples_played: AtomicU64,
    active: AtomicBool,
    playing: AtomicBool,
}

use std::sync::atomic::AtomicU32;

impl AudioClock {
    #[must_use]
    pub fn new(sample_rate_hz: u32, channels: u16) -> Self {
        Self {
            sample_rate: AtomicU32::new(sample_rate_hz.max(1)),
            channels: AtomicU32::new(u32::from(channels.max(1))),
            samples_played: AtomicU64::new(0),
            active: AtomicBool::new(false),
            playing: AtomicBool::new(true),
        }
    }

    pub fn configure(&self, sample_rate_hz: u32, channels: u16) {
        self.sample_rate
            .store(sample_rate_hz.max(1), Ordering::SeqCst);
        self.channels
            .store(u32::from(channels.max(1)), Ordering::SeqCst);
    }

    /// Marks the audio stream as active so video sync starts using this clock.
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::SeqCst);
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn set_playing(&self, playing: bool) {
        self.playing.store(playing, Ordering::SeqCst);
    }

    /// Advances the clock by `sample_frames` (per-channel sample frames), e.g. 1024.
    /// Callers pass decoded/consumed frame counts, never interleaved sample counts, so the
    /// position is independent of the channel count.
    pub fn advance(&self, sample_frames: u64) {
        if self.playing.load(Ordering::SeqCst) {
            self.samples_played
                .fetch_add(sample_frames, Ordering::SeqCst);
        }
    }

    /// Sets the absolute per-channel sample frame position reported by a hardware device clock.
    pub fn set_samples_played(&self, sample_frames: u64) {
        if self.playing.load(Ordering::SeqCst) {
            self.samples_played.store(sample_frames, Ordering::SeqCst);
        }
    }

    /// Per-channel sample frames consumed since the last reset.
    #[must_use]
    pub fn samples_played(&self) -> u64 {
        self.samples_played.load(Ordering::SeqCst)
    }

    /// Alias for [`Self::samples_played`]: the clock is stored in sample frames.
    #[must_use]
    pub fn sample_frames(&self) -> u64 {
        self.samples_played()
    }

    #[must_use]
    pub fn position_seconds(&self) -> f64 {
        self.sample_frames() as f64 / f64::from(self.sample_rate.load(Ordering::SeqCst).max(1))
    }

    /// Master timeline position expressed in timeline frames for a rational frame rate.
    #[must_use]
    pub fn position_frames(&self, fps: RationalFps) -> f64 {
        self.position_seconds() * fps.as_f64()
    }

    pub fn reset(&self) {
        self.samples_played.store(0, Ordering::SeqCst);
    }
}

/// A/V sync decision for one decoded video frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SyncAction {
    Show,
    Drop,
    Repeat,
}

/// Bounded A/V synchronizer that tolerates sub-frame jitter and reports drops/repeats.
#[derive(Debug, Clone)]
pub struct AvSync {
    tolerance_frames: f64,
    pub dropped_frames: u64,
    pub repeated_frames: u64,
    pub last_delta_frames: f64,
    max_repeats_per_frame: u32,
    repeats_for_current: u32,
}

impl AvSync {
    #[must_use]
    pub fn new(tolerance_frames: f64) -> Self {
        Self {
            tolerance_frames: tolerance_frames.max(0.01),
            dropped_frames: 0,
            repeated_frames: 0,
            last_delta_frames: 0.0,
            max_repeats_per_frame: 3,
            repeats_for_current: 0,
        }
    }

    /// Decides whether `video_pts` should be dropped (video behind audio), repeated (video ahead),
    /// or shown (in sync). `audio_frame` is the fractional master clock position.
    pub fn decide(&mut self, video_pts: i64, audio_frame: f64) -> SyncAction {
        let delta = audio_frame - video_pts as f64;
        self.last_delta_frames = delta;
        if delta > self.tolerance_frames {
            self.dropped_frames = self.dropped_frames.saturating_add(1);
            self.repeats_for_current = 0;
            SyncAction::Drop
        } else if delta < -self.tolerance_frames
            && self.repeats_for_current < self.max_repeats_per_frame
        {
            self.repeated_frames = self.repeated_frames.saturating_add(1);
            self.repeats_for_current += 1;
            SyncAction::Repeat
        } else {
            self.repeats_for_current = 0;
            SyncAction::Show
        }
    }
}

/// Pipeline tuning. Every queue is bounded by `queue_depth` or `prefetch`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaybackConfig {
    /// Capacity of each inter-thread queue (clamped to 1..=256).
    pub queue_depth: usize,
    /// Read-ahead window requested by the IO thread (clamped to 1..=queue_depth).
    pub prefetch: usize,
    /// Whether audio decoded by the decode thread drives the master clock.
    pub audio_master: bool,
    /// When true the audio worker sleeps in real time before advancing the clock.
    pub realtime_audio: bool,
    /// Max seek commands buffered from UI (clamped to 1..=64).
    pub command_depth: usize,
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self {
            queue_depth: 6,
            prefetch: 4,
            audio_master: true,
            realtime_audio: true,
            command_depth: 8,
        }
    }
}

impl PlaybackConfig {
    fn sanitized(self) -> Self {
        let queue_depth = self.queue_depth.clamp(1, 256);
        Self {
            queue_depth,
            prefetch: self.prefetch.clamp(1, queue_depth),
            audio_master: self.audio_master,
            realtime_audio: self.realtime_audio,
            command_depth: self.command_depth.clamp(1, 64),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum IoCommand {
    Seek { start_frame: i64, end_frame: i64 },
    Stop,
}

#[derive(Debug, Clone, Copy)]
struct DecodeRequest {
    generation: u64,
    pts_frame: i64,
}

#[derive(Debug)]
struct FramePacket {
    generation: u64,
    pts_frame: i64,
    desc: crate::ffi::VideoFrameDesc,
    data: Vec<u8>,
}

/// Rendered frame delivered to the UI thread. `synthetic` pixels are always RGBA8.
#[derive(Debug, Clone)]
pub struct DisplayFrame {
    pub generation: u64,
    pub asset_id: u64,
    pub pts_frame: i64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub color: crate::ffi::ColorInfo,
    pub dropped_so_far: u64,
    pub repeated: bool,
}

/// Snapshot of playback telemetry polled by the UI / tests.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlaybackStats {
    pub decoded_frames: u64,
    pub presented_frames: u64,
    pub dropped_frames: u64,
    pub repeated_frames: u64,
    pub audio_sample_frames: u64,
    pub audio_position_frames: f64,
    pub last_video_pts: Option<i64>,
    pub generation: u64,
}

#[derive(Debug, Default)]
struct StatsInner {
    decoded_frames: u64,
    presented_frames: u64,
    audio_sample_frames: u64,
    last_video_pts: Option<i64>,
}

/// Handle to a running pipeline. Drop cancels and joins all bounded worker threads.
pub struct PlaybackSession {
    asset_id: u64,
    commands: Arc<BoundedQueue<IoCommand>>,
    display: Arc<BoundedQueue<DisplayFrame>>,
    clock: Arc<AudioClock>,
    cancel: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    stats: Arc<Mutex<StatsInner>>,
    sync: Arc<Mutex<AvSync>>,
    fps: RationalFps,
    handles: Vec<JoinHandle<()>>,
}

impl fmt::Debug for PlaybackSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlaybackSession")
            .field("asset_id", &self.asset_id)
            .field("generation", &self.generation.load(Ordering::SeqCst))
            .field("fps", &self.fps)
            .finish_non_exhaustive()
    }
}

impl PlaybackSession {
    /// Starts the bounded IO/decode/render/audio worker set. `decoder_factory` is invoked
    /// exactly once on the decode thread; its stream info seeds the audio clock.
    pub fn start<F>(
        asset_id: u64,
        start_frame: i64,
        end_frame: i64,
        fps: RationalFps,
        decoder_factory: F,
        config: PlaybackConfig,
    ) -> Self
    where
        F: FnOnce() -> Box<dyn MediaDecoder> + Send + 'static,
    {
        let config = config.sanitized();
        let commands = Arc::new(BoundedQueue::new(config.command_depth));
        let io_to_decode = Arc::new(BoundedQueue::<DecodeRequest>::new(config.prefetch));
        let decode_to_render = Arc::new(BoundedQueue::<FramePacket>::new(config.queue_depth));
        let render_to_display = Arc::new(BoundedQueue::<DisplayFrame>::new(config.queue_depth));
        let audio_queue = Arc::new(BoundedQueue::<crate::ffi::AudioSamples>::new(
            config.queue_depth,
        ));
        let clock = Arc::new(AudioClock::new(48_000, 2));
        let cancel = Arc::new(AtomicBool::new(false));
        let generation = Arc::new(AtomicU64::new(1));
        let stats = Arc::new(Mutex::new(StatsInner::default()));
        let sync = Arc::new(Mutex::new(AvSync::new(1.5)));
        let start_frame = start_frame.max(0);
        let end_frame = end_frame.max(start_frame);

        let mut handles = Vec::with_capacity(4);

        // IO thread: converts UI commands and playhead advances into bounded read-ahead requests.
        {
            let commands = Arc::clone(&commands);
            let io_to_decode = Arc::clone(&io_to_decode);
            let cancel = Arc::clone(&cancel);
            let generation = Arc::clone(&generation);
            let prefetch = config.prefetch;
            handles.push(
                thread::Builder::new()
                    .name("prismlab-io".to_owned())
                    .spawn(move || {
                        let mut cursor = start_frame;
                        let mut end = end_frame;
                        loop {
                            if cancel.load(Ordering::SeqCst) {
                                break;
                            }
                            while let Some(cmd) = commands.try_pop() {
                                match cmd {
                                    IoCommand::Seek {
                                        start_frame,
                                        end_frame,
                                    } => {
                                        cursor = start_frame.max(0);
                                        end = end_frame.max(cursor);
                                        generation.fetch_add(1, Ordering::SeqCst);
                                    }
                                    IoCommand::Stop => return,
                                }
                            }
                            if cursor > end {
                                let Some(cmd) = commands.pop_timeout(Duration::from_millis(4))
                                else {
                                    if commands.is_closed() {
                                        return;
                                    }
                                    continue;
                                };
                                match cmd {
                                    IoCommand::Seek {
                                        start_frame,
                                        end_frame,
                                    } => {
                                        cursor = start_frame.max(0);
                                        end = end_frame.max(cursor);
                                        generation.fetch_add(1, Ordering::SeqCst);
                                    }
                                    IoCommand::Stop => return,
                                }
                                continue;
                            }
                            let generation_now = generation.load(Ordering::SeqCst);
                            let request = DecodeRequest {
                                generation: generation_now,
                                pts_frame: cursor,
                            };
                            match io_to_decode.try_push(request) {
                                Ok(()) => {
                                    cursor += 1;
                                }
                                Err(QueueError::Full(_)) => {
                                    // Backpressure: wait for the decoder, bounded by the request queue.
                                    thread::sleep(Duration::from_millis(1));
                                }
                                Err(QueueError::Closed(_) | QueueError::Timeout) => return,
                            }
                            let _ = prefetch;
                        }
                    })
                    .ok(),
            );
        }

        // Decode thread: real pixel + audio decode into bounded render/audio queues.
        {
            let io_to_decode = Arc::clone(&io_to_decode);
            let decode_to_render = Arc::clone(&decode_to_render);
            let audio_queue = Arc::clone(&audio_queue);
            let cancel = Arc::clone(&cancel);
            let generation = Arc::clone(&generation);
            let stats = Arc::clone(&stats);
            let clock = Arc::clone(&clock);
            let audio_master = config.audio_master;
            handles.push(
                thread::Builder::new()
                    .name("prismlab-decode".to_owned())
                    .spawn(move || {
                        let mut decoder = decoder_factory();
                        let info = decoder.stream_info();
                        if audio_master && info.sample_rate_hz > 0 && info.channels > 0 {
                            clock.configure(info.sample_rate_hz, info.channels);
                        }
                        while !cancel.load(Ordering::SeqCst) {
                            let Some(request) = io_to_decode.pop_timeout(Duration::from_millis(8))
                            else {
                                if io_to_decode.is_closed() {
                                    return;
                                }
                                continue;
                            };
                            if request.generation != generation.load(Ordering::SeqCst) {
                                continue;
                            }
                            let Some(frame) = decoder.decode_video_frame(request.pts_frame) else {
                                continue;
                            };
                            if frame.data.len() != frame.desc.total_bytes {
                                continue;
                            }
                            if let Ok(mut s) = stats.lock() {
                                s.decoded_frames = s.decoded_frames.saturating_add(1);
                            }
                            let packet = FramePacket {
                                generation: request.generation,
                                pts_frame: request.pts_frame,
                                desc: frame.desc,
                                data: frame.data,
                            };
                            if push_until_closed(&decode_to_render, packet, &cancel).is_err() {
                                return;
                            }
                            if audio_master && info.sample_rate_hz > 0 && info.channels > 0 {
                                if let Some(audio) = decoder.decode_audio_samples(request.pts_frame)
                                {
                                    if push_until_closed(&audio_queue, audio, &cancel).is_err() {
                                        return;
                                    }
                                }
                            }
                        }
                    })
                    .ok(),
            );
        }

        // Audio thread (master clock): consumes decoded PCM and advances the clock.
        if config.audio_master {
            let audio_queue = Arc::clone(&audio_queue);
            let cancel = Arc::clone(&cancel);
            let clock = Arc::clone(&clock);
            let stats = Arc::clone(&stats);
            let realtime = config.realtime_audio;
            handles.push(
                thread::Builder::new()
                    .name("prismlab-audio".to_owned())
                    .spawn(move || {
                        while !cancel.load(Ordering::SeqCst) {
                            let Some(audio) = audio_queue.pop_timeout(Duration::from_millis(8))
                            else {
                                if audio_queue.is_closed() {
                                    return;
                                }
                                continue;
                            };
                            let channels = usize::from(audio.channels.max(1));
                            let frames = (audio.samples.len() / channels) as u64;
                            if frames == 0 {
                                continue;
                            }
                            clock.configure(audio.sample_rate_hz, audio.channels);
                            clock.set_active(true);
                            if realtime && audio.sample_rate_hz > 0 {
                                let dur = Duration::from_secs_f64(
                                    frames as f64 / f64::from(audio.sample_rate_hz),
                                );
                                // Sleep in <=20 ms slices so cancellation stays responsive.
                                let deadline = Instant::now() + dur;
                                while !cancel.load(Ordering::SeqCst) && Instant::now() < deadline {
                                    thread::sleep(
                                        Duration::from_millis(10).min(
                                            deadline.saturating_duration_since(Instant::now()),
                                        ),
                                    );
                                }
                            }
                            clock.advance(frames);
                            if let Ok(mut s) = stats.lock() {
                                s.audio_sample_frames =
                                    s.audio_sample_frames.saturating_add(frames);
                            }
                        }
                    })
                    .ok(),
            );
        } else {
            audio_queue.close();
        }

        // Render thread: converts to RGBA8 (stride-correct for NV12/P010/YUV420p), syncs to audio clock, forwards to UI.
        {
            let decode_to_render = Arc::clone(&decode_to_render);
            let render_to_display = Arc::clone(&render_to_display);
            let cancel = Arc::clone(&cancel);
            let generation = Arc::clone(&generation);
            let clock = Arc::clone(&clock);
            let stats = Arc::clone(&stats);
            let sync = Arc::clone(&sync);
            let audio_master = config.audio_master;
            handles.push(
                thread::Builder::new()
                    .name("prismlab-render".to_owned())
                    .spawn(move || {
                        while !cancel.load(Ordering::SeqCst) {
                            let Some(packet) =
                                decode_to_render.pop_timeout(Duration::from_millis(8))
                            else {
                                if decode_to_render.is_closed() {
                                    return;
                                }
                                continue;
                            };
                            if packet.generation != generation.load(Ordering::SeqCst) {
                                continue;
                            }
                            let drop_count = if audio_master && clock.is_active() {
                                let audio_frame = clock.position_frames(fps);
                                let action = sync
                                    .lock()
                                    .map(|mut s| s.decide(packet.pts_frame, audio_frame))
                                    .unwrap_or(SyncAction::Show);
                                match action {
                                    SyncAction::Drop => {
                                        continue;
                                    }
                                    SyncAction::Repeat => true,
                                    SyncAction::Show => false,
                                }
                            } else {
                                false
                            };
                            let (width, height, rgba) =
                                descriptor_to_rgba(&packet.desc, &packet.data);
                            let dropped = sync.lock().map(|s| s.dropped_frames).unwrap_or(0);
                            let make_display = |repeated: bool| DisplayFrame {
                                generation: packet.generation,
                                asset_id,
                                pts_frame: packet.pts_frame,
                                width,
                                height,
                                rgba: rgba.clone(),
                                color: packet.desc.color,
                                dropped_so_far: dropped,
                                repeated,
                            };
                            // First delivery, then optional repeat to let UI hold the frame while audio catches up.
                            if push_until_closed(&render_to_display, make_display(false), &cancel)
                                .is_err()
                            {
                                return;
                            }
                            if drop_count
                                && push_until_closed(
                                    &render_to_display,
                                    make_display(true),
                                    &cancel,
                                )
                                .is_err()
                            {
                                return;
                            }
                            if let Ok(mut s) = stats.lock() {
                                s.presented_frames = s.presented_frames.saturating_add(1);
                                s.last_video_pts = Some(packet.pts_frame);
                            }
                        }
                    })
                    .ok(),
            );
        }

        Self {
            asset_id,
            commands,
            display: render_to_display,
            clock,
            cancel,
            generation,
            stats,
            sync,
            fps,
            handles: handles.into_iter().flatten().collect(),
        }
    }

    /// Requests a new seek window. Bounded: returns false if the command queue is full/closed.
    pub fn seek(&self, start_frame: i64, end_frame: i64) -> bool {
        self.commands
            .try_push(IoCommand::Seek {
                start_frame,
                end_frame,
            })
            .is_ok()
    }

    /// Pops the next display frame without blocking.
    pub fn try_next_frame(&self) -> Option<DisplayFrame> {
        self.display.try_pop()
    }

    /// Pops the next display frame, waiting at most `timeout`.
    pub fn next_frame_timeout(&self, timeout: Duration) -> Option<DisplayFrame> {
        self.display.pop_timeout(timeout)
    }

    #[must_use]
    pub fn audio_clock(&self) -> &AudioClock {
        &self.clock
    }

    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Current telemetry: decoded/presented/dropped/repeated and audio clock position.
    #[must_use]
    pub fn stats(&self) -> PlaybackStats {
        let (decoded, presented, last_video_pts, audio_sample_frames) = self
            .stats
            .lock()
            .map(|s| {
                (
                    s.decoded_frames,
                    s.presented_frames,
                    s.last_video_pts,
                    s.audio_sample_frames,
                )
            })
            .unwrap_or_default();
        let (dropped, repeated) = self
            .sync
            .lock()
            .map(|s| (s.dropped_frames, s.repeated_frames))
            .unwrap_or_default();
        PlaybackStats {
            decoded_frames: decoded,
            presented_frames: presented,
            dropped_frames: dropped,
            repeated_frames: repeated,
            audio_sample_frames,
            audio_position_frames: self.clock.position_frames(self.fps),
            last_video_pts,
            generation: self.generation(),
        }
    }

    /// Signals workers to stop and wakes every queue.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        let _ = self
            .commands
            .push_timeout(IoCommand::Stop, Duration::from_millis(5));
        self.commands.close();
        self.display.close();
        self.clock.set_playing(false);
    }
}

impl Drop for PlaybackSession {
    fn drop(&mut self) {
        self.stop();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn push_until_closed<T>(queue: &BoundedQueue<T>, value: T, cancel: &AtomicBool) -> Result<(), ()> {
    let mut pending = Some(value);
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(());
        }
        let Some(value) = pending.take() else {
            return Err(());
        };
        match queue.try_push(value) {
            Ok(()) => return Ok(()),
            Err(QueueError::Closed(_)) => return Err(()),
            Err(QueueError::Full(returned)) => {
                pending = Some(returned);
                thread::sleep(Duration::from_millis(1));
            }
            Err(QueueError::Timeout) => return Err(()),
        }
    }
}

/// Converts a planar/semi-planar/descriptor frame into tightly packed RGBA8 using the plane offsets and strides.
/// Fixes the classic NV12/P010 bug by honoring each plane's own stride and offset instead of assuming one stride.
#[must_use]
pub fn descriptor_to_rgba(desc: &crate::ffi::VideoFrameDesc, data: &[u8]) -> (u32, u32, Vec<u8>) {
    use crate::ffi::PixelFormat;
    let w = desc.width as usize;
    let h = desc.height as usize;
    if w == 0 || h == 0 || data.len() < desc.total_bytes {
        return (desc.width, desc.height, Vec::new());
    }
    let mut out = vec![0_u8; w.saturating_mul(h).saturating_mul(4)];
    let format = match desc.pixel_format {
        0 => PixelFormat::Rgba8,
        1 => PixelFormat::Nv12,
        2 => PixelFormat::P010,
        _ => PixelFormat::Yuv420p,
    };
    match format {
        PixelFormat::Rgba8 => {
            let stride = desc.planes[0].stride_bytes as usize;
            for y in 0..h {
                let src = &data[y * stride..y * stride + w * 4];
                out[y * w * 4..(y + 1) * w * 4].copy_from_slice(src);
            }
        }
        PixelFormat::Nv12 => {
            let y_plane = &desc.planes[0];
            let uv_plane = &desc.planes[1];
            let y_stride = y_plane.stride_bytes as usize;
            let uv_stride = uv_plane.stride_bytes as usize;
            for y in 0..h {
                for x in 0..w {
                    let yv = f32::from(data[y_plane.offset_bytes + y * y_stride + x]);
                    let uv_x = (x / 2) * 2;
                    let uv_y = y / 2;
                    let uv_off = uv_plane.offset_bytes + uv_y * uv_stride + uv_x;
                    let u = f32::from(data[uv_off]) - 128.0;
                    let v = f32::from(data[uv_off + 1]) - 128.0;
                    let (r, g, b) = yuv_to_rgb(yv, u, v);
                    let o = (y * w + x) * 4;
                    out[o] = r;
                    out[o + 1] = g;
                    out[o + 2] = b;
                    out[o + 3] = 255;
                }
            }
        }
        PixelFormat::P010 => {
            let y_plane = &desc.planes[0];
            let uv_plane = &desc.planes[1];
            let y_stride = y_plane.stride_bytes as usize;
            let uv_stride = uv_plane.stride_bytes as usize;
            for y in 0..h {
                for x in 0..w {
                    let yo = y_plane.offset_bytes + y * y_stride + x * 2;
                    let y_raw = u16::from_le_bytes([data[yo], data[yo + 1]]) >> 6;
                    let uv_x = (x / 2) * 4;
                    let uv_y = y / 2;
                    let uo = uv_plane.offset_bytes + uv_y * uv_stride + uv_x;
                    let u_raw = u16::from_le_bytes([data[uo], data[uo + 1]]) >> 6;
                    let v_raw = u16::from_le_bytes([data[uo + 2], data[uo + 3]]) >> 6;
                    let yv = (y_raw as f32) * (255.0 / 1023.0);
                    let u = (u_raw as f32) * (255.0 / 1023.0) - 128.0;
                    let v = (v_raw as f32) * (255.0 / 1023.0) - 128.0;
                    let (r, g, b) = yuv_to_rgb(yv, u, v);
                    let o = (y * w + x) * 4;
                    out[o] = r;
                    out[o + 1] = g;
                    out[o + 2] = b;
                    out[o + 3] = 255;
                }
            }
        }
        PixelFormat::Yuv420p => {
            let yp = &desc.planes[0];
            let up = &desc.planes[1];
            let vp = &desc.planes[2];
            let y_stride = yp.stride_bytes as usize;
            let u_stride = up.stride_bytes as usize;
            let v_stride = vp.stride_bytes as usize;
            for y in 0..h {
                for x in 0..w {
                    let yv = f32::from(data[yp.offset_bytes + y * y_stride + x]);
                    let cidx_y = y / 2;
                    let cidx_x = x / 2;
                    let u = f32::from(data[up.offset_bytes + cidx_y * u_stride + cidx_x]) - 128.0;
                    let v = f32::from(data[vp.offset_bytes + cidx_y * v_stride + cidx_x]) - 128.0;
                    let (r, g, b) = yuv_to_rgb(yv, u, v);
                    let o = (y * w + x) * 4;
                    out[o] = r;
                    out[o + 1] = g;
                    out[o + 2] = b;
                    out[o + 3] = 255;
                }
            }
        }
    }
    (desc.width, desc.height, out)
}

fn yuv_to_rgb(y: f32, u: f32, v: f32) -> (u8, u8, u8) {
    // BT.709 limited-range YUV (Y: 16..235, Cb/Cr: 16..240) to full-range RGB.
    let yf = (y - 16.0) * (255.0 / 219.0);
    let uf = u * (255.0 / 224.0);
    let vf = v * (255.0 / 224.0);
    let r = yf + 1.5748 * vf;
    let g = yf - 0.1873 * uf - 0.4681 * vf;
    let b = yf + 1.8556 * uf;
    (
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
    )
}
