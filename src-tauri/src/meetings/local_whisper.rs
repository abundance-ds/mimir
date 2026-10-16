//! Managed, in-process local Whisper transcription for Scribe.
//!
//! The capture subsystem remains the audio authority. This runner tails only
//! atomically committed, one-second channel files through
//! [`PersistedAudioSource`], so slow inference cannot block or allocate on the
//! real-time capture thread. A model is accepted only when its complete
//! manifest identity, size, checksum, target platform, and whisper.cpp runtime
//! can be verified again at the point of use.

use super::{
    config::{ModelManifest, RuntimePlatform, Sha256Digest},
    stt::{NormalizedSegment, NormalizedTranscriptBatch, SegmentState, WireId},
    transcriber::{
        LocalTranscriber, LocalTranscriptionContext, NormalizedBatchSink, PersistedAudioChunk,
        VerifiedLocalRuntime,
    },
    TranscriptGapInput, TranscriptGapReason,
};
use earshot::Detector as VoiceActivityDetector;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

const SAMPLE_RATE_HZ: usize = 16_000;
const CHANNEL_COUNT: usize = 2;
const BYTES_PER_FRAME: usize = size_of::<f32>() * CHANNEL_COUNT;
/// Checkpoint each capture channel at Whisper's thirty-second acoustic window.
/// Stop still flushes any shorter durable tail immediately.
const DEFAULT_WINDOW_CHUNKS: usize = 30;
const REPETITION_RECOVERY_SECONDS: usize = 10;
const MAX_TAIL_CHUNKS: usize = 32;
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(100);
const MAX_HISTORY_BYTES: usize = 2_048;
const VAD_FRAME_SAMPLES: usize = 256;
const VAD_SCORE_THRESHOLD: f32 = 0.55;
const VAD_MIN_FRAME_RMS: f32 = 0.001_5;
const VAD_MIN_WINDOW_RMS: f32 = 0.001_5;
const VAD_MIN_ACTIVE_FRAMES: usize = 4;
const VAD_MIN_CONSECUTIVE_FRAMES: usize = 2;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const MAX_NO_SPEECH_PROBABILITY: f32 = 0.60;
const MIN_SEGMENT_CONFIDENCE: f32 = 0.30;
const MAX_IDENTICAL_SEGMENTS_PER_WINDOW: usize = 2;
// A real-model probe found that six repeated backchannels can dominate the
// next window, while five remain safe. Keep short speech in the transcript,
// but never reuse it as decoder context once it reaches that boundary.
const MIN_UNSAFE_PROMPT_REPETITIONS: usize = 6;
const MIN_IMPLAUSIBLE_SEGMENT_REPETITIONS: usize = 12;

/// Production local runner. The catalog must be the same immutable manifest
/// catalog exposed by [`super::platform::NativeMeetingPlatform`].
pub struct ManagedWhisperTranscriber {
    models: ManagedModelRegistry,
    inference: Arc<dyn WhisperInferenceBackend>,
    prepared: Mutex<Option<PreparedWhisperSession>>,
    window_chunks: usize,
    poll_interval: Duration,
}

/// Narrow bridge to the platform-owned managed-model state machine.
///
/// Implementations must return only a completely installed artifact that was
/// re-hashed against the selected manifest immediately before this call.
pub trait ManagedWhisperArtifactResolver: Send + Sync {
    fn artifact_for_use(&self, model_id: &str) -> Result<PathBuf, String>;
}

impl ManagedWhisperArtifactResolver for super::platform::NativeMeetingPlatform {
    fn artifact_for_use(&self, model_id: &str) -> Result<PathBuf, String> {
        self.managed_model_artifact(model_id)
    }
}

impl ManagedWhisperTranscriber {
    /// Creates the production implementation.
    ///
    /// On the supported macOS arm64 target this is whisper.cpp linked in
    /// process with Metal enabled. Every other build keeps the same API but
    /// reports a hard, actionable unavailable error from `verify`; it never
    /// falls back to a CPU runner.
    pub fn production(
        artifacts: Arc<dyn ManagedWhisperArtifactResolver>,
        manifests: impl IntoIterator<Item = ModelManifest>,
    ) -> Result<Self, String> {
        Self::new(
            ManagedModelRegistry::new(artifacts, manifests, RuntimePlatform::current())?,
            production_backend(),
            DEFAULT_WINDOW_CHUNKS,
            DEFAULT_POLL_INTERVAL,
        )
    }

    fn new(
        models: ManagedModelRegistry,
        inference: Arc<dyn WhisperInferenceBackend>,
        window_chunks: usize,
        poll_interval: Duration,
    ) -> Result<Self, String> {
        if window_chunks == 0 {
            return Err("local Whisper inference window cannot be empty".into());
        }
        if poll_interval.is_zero() {
            return Err("local Whisper audio poll interval cannot be zero".into());
        }
        Ok(Self {
            models,
            inference,
            prepared: Mutex::new(None),
            window_chunks,
            poll_interval,
        })
    }

    fn verified_artifact(&self, model_id: &str) -> Result<VerifiedModelArtifact, String> {
        self.models.verify(model_id)
    }

    fn prepare(&self, artifact: &VerifiedModelArtifact) -> Result<PreparedWhisperSession, String> {
        self.inference.prepare(artifact)
    }

    fn prepared(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, Option<PreparedWhisperSession>>, String> {
        self.prepared
            .lock()
            .map_err(|_| "managed Whisper session mutex was poisoned".into())
    }
}

impl LocalTranscriber for ManagedWhisperTranscriber {
    fn verify(&self, model_id: &str) -> Result<VerifiedLocalRuntime, String> {
        let artifact = self.verified_artifact(model_id)?;
        let mut prepared = self.prepared()?;
        if prepared
            .as_ref()
            .is_none_or(|cached| !cached.matches(&artifact))
        {
            *prepared = Some(self.prepare(&artifact)?);
        }
        let runtime = &prepared
            .as_ref()
            .ok_or_else(|| "managed Whisper preparation produced no session".to_string())?
            .runtime;
        Ok(VerifiedLocalRuntime {
            runtime_id: runtime.id.clone(),
            runtime_version: runtime.version.clone(),
            model_sha256: artifact.sha256.to_string(),
        })
    }

    fn run(&self, context: LocalTranscriptionContext<'_>) -> Result<(), String> {
        // Verify again inside the worker. `start` may have spent time launching
        // the thread, and a model can be removed between preflight and use.
        let artifact = self.verified_artifact(context.model_id)?;
        let cached = self.prepared()?.take();
        let mut inference = match cached {
            Some(cached) if cached.matches(&artifact) => cached.session,
            _ => self.prepare(&artifact)?.session,
        };
        let mut stream = StreamingState::new(
            context.run_id,
            context.first_sequence,
            self.window_chunks,
            self.poll_interval,
        );

        let mut finalizing = false;
        loop {
            if !finalizing {
                match context.finalize.try_recv() {
                    Ok(command) => {
                        // The value is deliberately consumed: receipt, rather
                        // than disconnection, is the terminal authority.
                        let _observed_at = command.observed_at;
                        finalizing = true;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        return Err(
                            "local transcription finalization channel closed without a command"
                                .into(),
                        )
                    }
                }
            }
            let chunks = if finalizing {
                context
                    .audio
                    .final_chunks_from_bounded(stream.next_sequence, MAX_TAIL_CHUNKS)?
            } else {
                context
                    .audio
                    .paired_chunks_from_bounded(stream.next_sequence, MAX_TAIL_CHUNKS)?
            };
            let had_chunks = !chunks.is_empty();
            for chunk in chunks {
                stream.accept_chunk(chunk, inference.as_mut(), context.sink)?;
            }

            if finalizing && !had_chunks {
                stream.flush(inference.as_mut(), context.sink)?;
                return Ok(());
            }
            if !had_chunks {
                thread::sleep(stream.poll_interval);
            }
        }
    }
}

#[derive(Clone)]
struct ManagedModelRegistry {
    artifacts: Arc<dyn ManagedWhisperArtifactResolver>,
    manifests: BTreeMap<String, ModelManifest>,
    runtime: Option<RuntimePlatform>,
}

impl ManagedModelRegistry {
    fn new(
        artifacts: Arc<dyn ManagedWhisperArtifactResolver>,
        manifests: impl IntoIterator<Item = ModelManifest>,
        runtime: Option<RuntimePlatform>,
    ) -> Result<Self, String> {
        let mut indexed = BTreeMap::new();
        for manifest in manifests {
            manifest
                .validate()
                .map_err(|error| format!("invalid managed Whisper manifest: {error}"))?;
            let model_id = manifest.model_id.as_str().to_string();
            if indexed.insert(model_id.clone(), manifest).is_some() {
                return Err(format!(
                    "managed Whisper catalog contains duplicate model '{model_id}'"
                ));
            }
        }
        if indexed.is_empty() {
            return Err("managed Whisper catalog cannot be empty".into());
        }
        Ok(Self {
            artifacts,
            manifests: indexed,
            runtime,
        })
    }

    fn verify(&self, model_id: &str) -> Result<VerifiedModelArtifact, String> {
        let runtime = self.runtime.ok_or_else(|| {
            "local Whisper transcription is supported only on macOS arm64 with Metal".to_string()
        })?;
        let manifest = self.manifests.get(model_id).ok_or_else(|| {
            format!("managed local transcription model '{model_id}' is not in Mimir's catalog")
        })?;
        if manifest.platform != runtime {
            return Err(format!(
                "managed local transcription model '{model_id}' does not support this runtime"
            ));
        }

        let path = self.artifacts.artifact_for_use(model_id)?;
        reject_symlink(&path, "managed model artifact")?;

        let mut artifact = File::open(&path).map_err(|error| {
            format!("managed local transcription model '{model_id}' is not installed: {error}")
        })?;
        let metadata = artifact.metadata().map_err(|error| {
            format!("could not inspect managed local transcription model '{model_id}': {error}")
        })?;
        if !metadata.is_file() || metadata.len() != manifest.artifact_bytes {
            return Err(format!(
                "managed local transcription model '{model_id}' failed its exact size check"
            ));
        }
        let digest = Sha256Digest::calculate(&mut artifact).map_err(|error| {
            format!("could not checksum managed local transcription model '{model_id}': {error}")
        })?;
        if digest != manifest.sha256 {
            return Err(format!(
                "managed local transcription model '{model_id}' failed its checksum check"
            ));
        }

        Ok(VerifiedModelArtifact {
            path,
            sha256: digest,
        })
    }
}

fn reject_symlink(path: &Path, label: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err(format!("{label} must not be a symbolic link"))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("could not inspect {label}: {error}")),
    }
}

#[derive(Debug, Clone)]
struct VerifiedModelArtifact {
    path: PathBuf,
    sha256: Sha256Digest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WhisperRuntimeIdentity {
    id: String,
    version: String,
}

struct PreparedWhisperSession {
    artifact_path: PathBuf,
    artifact_sha256: Sha256Digest,
    runtime: WhisperRuntimeIdentity,
    session: Box<dyn WhisperInferenceSession>,
}

impl PreparedWhisperSession {
    fn matches(&self, artifact: &VerifiedModelArtifact) -> bool {
        self.artifact_path == artifact.path && self.artifact_sha256 == artifact.sha256
    }
}

#[derive(Debug, Clone, PartialEq)]
struct DecodedSegment {
    start_ms: u64,
    end_ms: u64,
    text: String,
    language: Option<String>,
    confidence: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DecodeAttempt {
    Initial,
    Retry,
}

trait WhisperInferenceBackend: Send + Sync {
    fn prepare(&self, artifact: &VerifiedModelArtifact) -> Result<PreparedWhisperSession, String>;
}

trait WhisperInferenceSession: Send {
    fn transcribe(
        &mut self,
        samples: &[f32],
        history: &str,
        attempt: DecodeAttempt,
    ) -> Result<Vec<DecodedSegment>, String>;
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn production_backend() -> Arc<dyn WhisperInferenceBackend> {
    Arc::new(MetalWhisperBackend)
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn production_backend() -> Arc<dyn WhisperInferenceBackend> {
    Arc::new(UnsupportedWhisperBackend)
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
struct UnsupportedWhisperBackend;

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
impl WhisperInferenceBackend for UnsupportedWhisperBackend {
    fn prepare(&self, _artifact: &VerifiedModelArtifact) -> Result<PreparedWhisperSession, String> {
        Err("local Whisper runtime is unavailable: this build is not macOS arm64 with Metal".into())
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
struct MetalWhisperBackend;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl MetalWhisperBackend {
    fn load_context(
        &self,
        artifact: &VerifiedModelArtifact,
    ) -> Result<whisper_rs::WhisperContext, String> {
        whisper_rs::install_logging_hooks();
        require_metal_device()?;
        let mut parameters = whisper_rs::WhisperContextParameters::default();
        parameters.use_gpu(true).gpu_device(0).flash_attn(true);
        whisper_rs::WhisperContext::new_with_params(&artifact.path, parameters).map_err(|error| {
            format!("could not load the verified managed Whisper model with Metal: {error}")
        })
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl WhisperInferenceBackend for MetalWhisperBackend {
    fn prepare(&self, artifact: &VerifiedModelArtifact) -> Result<PreparedWhisperSession, String> {
        let context = self.load_context(artifact)?;
        let _state = context.create_state().map_err(|error| {
            format!("could not initialize the managed Whisper runtime: {error}")
        })?;
        Ok(PreparedWhisperSession {
            artifact_path: artifact.path.clone(),
            artifact_sha256: artifact.sha256,
            runtime: WhisperRuntimeIdentity {
                id: "whisper.cpp-metal-aarch64".into(),
                version: whisper_rs::WHISPER_CPP_VERSION.into(),
            },
            session: Box::new(MetalWhisperSession { context }),
        })
    }
}

/// Confirms that the statically linked backend registry actually exposes a
/// Metal GPU. whisper.cpp otherwise permits a CPU fallback even when callers
/// request a GPU, which is intentionally not acceptable for this runner.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn require_metal_device() -> Result<(), String> {
    use std::ffi::CStr;
    use whisper_rs::whisper_rs_sys as raw;

    // SAFETY: whisper.cpp owns this process-global registry for the lifetime of
    // the linked library. We only inspect stable device pointers and copy their
    // NUL-terminated names; no backend is mutated or freed.
    let found = unsafe {
        (0..raw::ggml_backend_dev_count()).any(|index| {
            let device = raw::ggml_backend_dev_get(index);
            if device.is_null() {
                return false;
            }
            let device_type = raw::ggml_backend_dev_type(device);
            if !matches!(
                device_type,
                raw::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU
                    | raw::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU
            ) {
                return false;
            }
            let name = raw::ggml_backend_dev_name(device);
            let description = raw::ggml_backend_dev_description(device);
            let name = if name.is_null() {
                String::new()
            } else {
                CStr::from_ptr(name).to_string_lossy().into_owned()
            };
            let description = if description.is_null() {
                String::new()
            } else {
                CStr::from_ptr(description).to_string_lossy().into_owned()
            };
            name.to_ascii_lowercase().contains("metal")
                || description.to_ascii_lowercase().contains("metal")
                || name.to_ascii_lowercase().contains("apple")
        })
    };
    if found {
        Ok(())
    } else {
        Err(
            "the managed Whisper runtime was built with Metal, but no Metal device is available"
                .into(),
        )
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
struct MetalWhisperSession {
    context: whisper_rs::WhisperContext,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl WhisperInferenceSession for MetalWhisperSession {
    fn transcribe(
        &mut self,
        samples: &[f32],
        history: &str,
        attempt: DecodeAttempt,
    ) -> Result<Vec<DecodedSegment>, String> {
        use whisper_rs::{FullParams, SamplingStrategy};

        if samples.is_empty() {
            return Ok(Vec::new());
        }
        let mut state = self
            .context
            .create_state()
            .map_err(|error| format!("could not create a local Whisper decoder state: {error}"))?;
        let strategy = match attempt {
            DecodeAttempt::Initial => SamplingStrategy::Greedy { best_of: 2 },
            DecodeAttempt::Retry => SamplingStrategy::BeamSearch {
                beam_size: 5,
                patience: -1.0,
            },
        };
        let mut parameters = FullParams::new(strategy);
        let threads = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(4)
            .div_ceil(2)
            .clamp(2, 8);
        parameters.set_n_threads(threads as i32);
        parameters.set_translate(false);
        parameters.set_language(None);
        parameters.set_no_context(true);
        parameters.set_no_timestamps(false);
        parameters.set_token_timestamps(true);
        parameters.set_split_on_word(true);
        parameters.set_suppress_blank(true);
        parameters.set_suppress_nst(true);
        parameters.set_temperature(0.0);
        // The stream owns one repetition retry with fresh context and beam
        // search. Keep both passes deterministic and prevent hidden retries.
        parameters.set_temperature_inc(0.0);
        parameters.set_logprob_thold(-0.8);
        parameters.set_no_speech_thold(MAX_NO_SPEECH_PROBABILITY);
        parameters.set_print_special(false);
        parameters.set_print_progress(false);
        parameters.set_print_realtime(false);
        parameters.set_print_timestamps(false);
        if attempt == DecodeAttempt::Initial && !history.is_empty() {
            parameters.set_initial_prompt(history);
        }
        state
            .full(parameters, samples)
            .map_err(|error| format!("local Whisper inference failed: {error}"))?;

        let language = whisper_rs::get_lang_str(state.full_lang_id_from_state()).map(str::to_owned);
        let duration_ms = samples.len() as u64 * 1_000 / SAMPLE_RATE_HZ as u64;
        let mut decoded = Vec::new();
        for segment in state.as_iter() {
            if segment.no_speech_probability() >= MAX_NO_SPEECH_PROBABILITY {
                continue;
            }
            let text = segment
                .to_str_lossy()
                .map_err(|error| format!("local Whisper returned invalid segment text: {error}"))?
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let start_ms = timestamp_ms(segment.start_timestamp())?.min(duration_ms);
            let end_ms = timestamp_ms(segment.end_timestamp())?.min(duration_ms);
            if start_ms >= end_ms {
                continue;
            }
            let probabilities = (0..segment.n_tokens())
                .filter_map(|index| segment.get_token(index))
                .map(|token| token.token_probability())
                .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
                .collect::<Vec<_>>();
            let confidence = (!probabilities.is_empty())
                .then(|| probabilities.iter().copied().sum::<f32>() / probabilities.len() as f32);
            decoded.push(DecodedSegment {
                start_ms,
                end_ms,
                text,
                language: language.clone(),
                confidence,
            });
        }
        Ok(decoded)
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn timestamp_ms(centiseconds: i64) -> Result<u64, String> {
    u64::try_from(centiseconds)
        .map(|value| value.saturating_mul(10))
        .map_err(|_| "local Whisper returned a negative timestamp".into())
}

struct StreamingState {
    next_sequence: u64,
    expected_sequence: Option<u64>,
    provider_sequence: u64,
    window_index: u64,
    window_samples: usize,
    poll_interval: Duration,
    run_component: String,
    microphone: ChannelWindow,
    system: ChannelWindow,
}

impl StreamingState {
    fn new(
        run_id: &str,
        first_sequence: u64,
        window_chunks: usize,
        poll_interval: Duration,
    ) -> Self {
        Self {
            next_sequence: first_sequence,
            expected_sequence: Some(first_sequence),
            provider_sequence: 0,
            window_index: 0,
            window_samples: window_chunks.saturating_mul(SAMPLE_RATE_HZ),
            poll_interval,
            run_component: short_hash(run_id.as_bytes()),
            microphone: ChannelWindow::new("microphone", "You"),
            system: ChannelWindow::new("system", "Them"),
        }
    }

    fn accept_chunk(
        &mut self,
        chunk: PersistedAudioChunk,
        inference: &mut dyn WhisperInferenceSession,
        sink: &mut dyn NormalizedBatchSink,
    ) -> Result<(), String> {
        if self
            .expected_sequence
            .is_some_and(|expected| chunk.sequence != expected)
        {
            self.flush(inference, sink)?;
            self.microphone.reset_voice_activity();
            self.system.reset_voice_activity();
        }
        let (microphone, system) = split_stereo_f32le(&chunk.bytes)?;
        self.microphone
            .push(chunk.start_ms, chunk.end_ms, microphone)?;
        self.system.push(chunk.start_ms, chunk.end_ms, system)?;
        self.next_sequence = chunk.sequence.saturating_add(1);
        self.expected_sequence = Some(self.next_sequence);
        if self.microphone.samples.len() >= self.window_samples
            || self.system.samples.len() >= self.window_samples
        {
            self.flush(inference, sink)?;
        }
        Ok(())
    }

    fn flush(
        &mut self,
        inference: &mut dyn WhisperInferenceSession,
        sink: &mut dyn NormalizedBatchSink,
    ) -> Result<(), String> {
        let microphone = self.microphone.take();
        let system = self.system.take();
        self.emit_channel(microphone, inference, sink)?;
        self.emit_channel(system, inference, sink)?;
        self.window_index = self.window_index.saturating_add(1);
        Ok(())
    }

    fn emit_channel(
        &mut self,
        window: Option<ReadyWindow>,
        inference: &mut dyn WhisperInferenceSession,
        sink: &mut dyn NormalizedBatchSink,
    ) -> Result<(), String> {
        let Some(window) = window else {
            return Ok(());
        };
        if !window.contains_speech {
            return Ok(());
        }
        let history = safe_history_prompt(&window.history);
        if history.is_empty() {
            self.history_mut(window.channel_id).clear();
        }
        let mut decoded = inference.transcribe(&window.samples, history, DecodeAttempt::Initial)?;
        if has_repetition_loop(&decoded) {
            self.history_mut(window.channel_id).clear();
            decoded = inference.transcribe(&window.samples, "", DecodeAttempt::Retry)?;
            if has_repetition_loop(&decoded) {
                return self.recover_repeated_window(&window, inference, sink);
            }
        }
        self.emit_decoded(&window, decoded, None, sink)
    }

    /// One bounded subdivision pass; never recursively retry bad audio or
    /// change the selected model. Other windows and channels keep moving.
    fn recover_repeated_window(
        &mut self,
        window: &ReadyWindow,
        inference: &mut dyn WhisperInferenceSession,
        sink: &mut dyn NormalizedBatchSink,
    ) -> Result<(), String> {
        let chunk_samples = REPETITION_RECOVERY_SECONDS * SAMPLE_RATE_HZ;
        // A short tail has already had this exact fresh-context decode.
        if window.samples.len() <= chunk_samples {
            return self.emit_repetition_gap(window, sink);
        }
        let mut detector = VoiceActivityDetector::default_boxed();
        for (index, samples) in window.samples.chunks(chunk_samples).enumerate() {
            let start_ms =
                window.start_ms + (index * chunk_samples) as u64 * 1_000 / SAMPLE_RATE_HZ as u64;
            let end_ms = (start_ms + samples.len() as u64 * 1_000 / SAMPLE_RATE_HZ as u64)
                .min(window.end_ms);
            if start_ms >= end_ms || !contains_speech(samples, detector.as_mut()) {
                continue;
            }
            let part = ReadyWindow {
                channel_id: window.channel_id,
                speaker: window.speaker,
                start_ms,
                end_ms,
                samples: samples.to_vec(),
                history: String::new(),
                contains_speech: true,
            };
            let decoded = inference.transcribe(&part.samples, "", DecodeAttempt::Retry)?;
            if has_repetition_loop(&decoded) {
                self.emit_repetition_gap(&part, sink)?;
            } else {
                self.emit_decoded(&part, decoded, Some(index), sink)?;
            }
        }
        Ok(())
    }

    fn emit_repetition_gap(
        &mut self,
        window: &ReadyWindow,
        sink: &mut dyn NormalizedBatchSink,
    ) -> Result<(), String> {
        self.history_mut(window.channel_id).clear();
        sink.ingest_gap(TranscriptGapInput {
            id: format!(
                "local-gap:{}:{}:{}",
                self.run_component, window.channel_id, window.start_ms
            ),
            start_ms: i64::try_from(window.start_ms)
                .map_err(|_| "transcription gap start exceeds durable range")?,
            end_ms: i64::try_from(window.end_ms)
                .map_err(|_| "transcription gap end exceeds durable range")?,
            channel_id: Some(window.channel_id.into()),
            reason: TranscriptGapReason::TranscriptionFailed,
            detail: Some("Speech could not be transcribed after repeated text.".into()),
        })
    }

    fn emit_decoded(
        &mut self,
        window: &ReadyWindow,
        decoded: Vec<DecodedSegment>,
        recovery_part: Option<usize>,
        sink: &mut dyn NormalizedBatchSink,
    ) -> Result<(), String> {
        let decoded = suppress_implausible_segments(decoded);
        let duration_ms = window.end_ms.saturating_sub(window.start_ms);
        let mut partials = Vec::new();
        for (index, segment) in decoded.into_iter().enumerate() {
            let relative_start = segment.start_ms.min(duration_ms);
            let relative_end = segment.end_ms.min(duration_ms);
            if relative_start >= relative_end || segment.text.trim().is_empty() {
                continue;
            }
            let mut id = format!(
                "local:{}:{}:{}:{}",
                self.run_component, window.channel_id, self.window_index, index
            );
            if let Some(part) = recovery_part {
                id.push_str(&format!(":part-{part}"));
            }
            let segment_id = WireId::new(id).map_err(|error| error.to_string())?;
            partials.push(NormalizedSegment {
                segment_id,
                revision: 0,
                state: SegmentState::Partial,
                start_ms: window.start_ms.saturating_add(relative_start),
                end_ms: window.start_ms.saturating_add(relative_end),
                text: segment.text,
                channel_id: Some(
                    WireId::new(window.channel_id).map_err(|error| error.to_string())?,
                ),
                speaker: Some(window.speaker.into()),
                language: segment.language,
                confidence: segment.confidence,
            });
        }
        if partials.is_empty() {
            return Ok(());
        }

        self.provider_sequence = self.provider_sequence.saturating_add(1);
        sink.ingest(NormalizedTranscriptBatch {
            provider_sequence: self.provider_sequence,
            batch_id: WireId::new(format!(
                "local-batch:{}:{}:partial",
                self.run_component, self.provider_sequence
            ))
            .map_err(|error| error.to_string())?,
            segments: partials.clone(),
        })?;

        let mut finals = partials;
        for segment in &mut finals {
            segment.revision = 1;
            segment.state = SegmentState::Final;
        }
        let recognized = finals
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        self.remember_history(window.channel_id, &recognized);
        self.provider_sequence = self.provider_sequence.saturating_add(1);
        sink.ingest(NormalizedTranscriptBatch {
            provider_sequence: self.provider_sequence,
            batch_id: WireId::new(format!(
                "local-batch:{}:{}:final",
                self.run_component, self.provider_sequence
            ))
            .map_err(|error| error.to_string())?,
            segments: finals,
        })
    }

    fn history_mut(&mut self, channel_id: &str) -> &mut String {
        if channel_id == self.microphone.channel_id {
            &mut self.microphone.history
        } else {
            &mut self.system.history
        }
    }

    fn remember_history(&mut self, channel_id: &str, text: &str) {
        let target = self.history_mut(channel_id);
        if !target.is_empty() {
            target.push(' ');
        }
        target.push_str(text.trim());
        if safe_history_prompt(target).is_empty() {
            target.clear();
            return;
        }
        if target.len() > MAX_HISTORY_BYTES {
            let mut boundary = target.len() - MAX_HISTORY_BYTES;
            while !target.is_char_boundary(boundary) {
                boundary += 1;
            }
            target.drain(..boundary);
        }
    }
}

struct ChannelWindow {
    channel_id: &'static str,
    speaker: &'static str,
    start_ms: Option<u64>,
    end_ms: u64,
    samples: Vec<f32>,
    history: String,
    voice_activity: Box<VoiceActivityDetector>,
}

impl ChannelWindow {
    fn new(channel_id: &'static str, speaker: &'static str) -> Self {
        Self {
            channel_id,
            speaker,
            start_ms: None,
            end_ms: 0,
            samples: Vec::new(),
            history: String::new(),
            voice_activity: VoiceActivityDetector::default_boxed(),
        }
    }

    fn push(&mut self, start_ms: u64, end_ms: u64, samples: Vec<f32>) -> Result<(), String> {
        if start_ms >= end_ms {
            return Err("durable audio chunk has an invalid timeline range".into());
        }
        if self.start_ms.is_none() {
            self.start_ms = Some(start_ms);
        }
        self.end_ms = end_ms;
        self.samples.extend(samples);
        Ok(())
    }

    fn reset_voice_activity(&mut self) {
        self.voice_activity.reset();
    }

    fn take(&mut self) -> Option<ReadyWindow> {
        let start_ms = self.start_ms.take()?;
        if self.samples.is_empty() {
            return None;
        }
        let samples = std::mem::take(&mut self.samples);
        let contains_speech = contains_speech(&samples, self.voice_activity.as_mut());
        let history = self.history.clone();
        Some(ReadyWindow {
            channel_id: self.channel_id,
            speaker: self.speaker,
            start_ms,
            end_ms: self.end_ms,
            samples,
            history,
            contains_speech,
        })
    }
}

struct ReadyWindow {
    channel_id: &'static str,
    speaker: &'static str,
    start_ms: u64,
    end_ms: u64,
    samples: Vec<f32>,
    history: String,
    contains_speech: bool,
}

fn split_stereo_f32le(bytes: &[u8]) -> Result<(Vec<f32>, Vec<f32>), String> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(BYTES_PER_FRAME) {
        return Err("durable local Whisper audio is not aligned stereo f32le".into());
    }
    let frames = bytes.len() / BYTES_PER_FRAME;
    let mut microphone = Vec::with_capacity(frames);
    let mut system = Vec::with_capacity(frames);
    for frame in bytes.as_chunks::<BYTES_PER_FRAME>().0.iter() {
        let left = f32::from_le_bytes(
            frame[..size_of::<f32>()]
                .try_into()
                .map_err(|_| "could not decode microphone audio")?,
        );
        let right = f32::from_le_bytes(
            frame[size_of::<f32>()..]
                .try_into()
                .map_err(|_| "could not decode system audio")?,
        );
        if !left.is_finite() || !right.is_finite() {
            return Err("durable local Whisper audio contains a non-finite sample".into());
        }
        microphone.push(left.clamp(-1.0, 1.0));
        system.push(right.clamp(-1.0, 1.0));
    }
    Ok((microphone, system))
}

fn signal_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mean_square = samples
        .iter()
        .map(|sample| f64::from(*sample) * f64::from(*sample))
        .sum::<f64>()
        / samples.len() as f64;
    mean_square.sqrt() as f32
}

/// Conservative frame-level gate in front of Whisper.
///
/// RMS alone cannot distinguish a quiet speaker from laptop fan, room tone,
/// or an open microphone preamp. Earshot supplies a speech-likelihood score
/// over 16 ms spectral frames; the energy and duration requirements prevent a
/// single click or numerical dither from opening the gate. Detector state is
/// retained per capture channel so speech at a checkpoint boundary is not
/// treated as a new stream.
fn contains_speech(samples: &[f32], detector: &mut VoiceActivityDetector) -> bool {
    if samples.len() < VAD_FRAME_SAMPLES {
        return false;
    }
    let window_rms = signal_rms(samples);
    let mut active_frames = 0_usize;
    let mut consecutive_frames = 0_usize;
    let mut longest_run = 0_usize;
    for frame in samples.as_chunks::<VAD_FRAME_SAMPLES>().0.iter() {
        let frame_rms = signal_rms(frame);
        let score = detector.predict_f32(frame);
        if frame_rms >= VAD_MIN_FRAME_RMS && score >= VAD_SCORE_THRESHOLD {
            active_frames = active_frames.saturating_add(1);
            consecutive_frames = consecutive_frames.saturating_add(1);
            longest_run = longest_run.max(consecutive_frames);
        } else {
            consecutive_frames = 0;
        }
    }
    window_rms >= VAD_MIN_WINDOW_RMS
        && active_frames >= VAD_MIN_ACTIVE_FRAMES
        && longest_run >= VAD_MIN_CONSECUTIVE_FRAMES
}

fn has_repetition_loop(decoded: &[DecodedSegment]) -> bool {
    // Check the whole window so segment boundaries cannot hide a loop.
    let text = decoded
        .iter()
        .map(|segment| segment.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    contains_repeated_phrase(
        &normalized_phrase(&text),
        MIN_IMPLAUSIBLE_SEGMENT_REPETITIONS,
    )
}

fn suppress_implausible_segments(decoded: Vec<DecodedSegment>) -> Vec<DecodedSegment> {
    let mut repetitions = BTreeMap::<String, usize>::new();
    for segment in &decoded {
        let normalized = normalized_phrase(&segment.text);
        if !normalized.is_empty() {
            *repetitions.entry(normalized).or_default() += 1;
        }
    }
    decoded
        .into_iter()
        .filter(|segment| {
            let normalized = normalized_phrase(&segment.text);
            if normalized.is_empty() {
                return false;
            }
            if segment
                .confidence
                .is_some_and(|confidence| confidence < MIN_SEGMENT_CONFIDENCE)
            {
                return false;
            }
            if contains_repeated_phrase(&normalized, MIN_IMPLAUSIBLE_SEGMENT_REPETITIONS) {
                return false;
            }
            repetitions.get(&normalized).copied().unwrap_or_default()
                <= MAX_IDENTICAL_SEGMENTS_PER_WINDOW
        })
        .collect()
}

fn safe_history_prompt(history: &str) -> &str {
    let normalized = normalized_phrase(history);
    if contains_repeated_phrase(&normalized, MIN_UNSAFE_PROMPT_REPETITIONS) {
        ""
    } else {
        history
    }
}

fn contains_repeated_phrase(normalized: &str, minimum_repetitions: usize) -> bool {
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    if minimum_repetitions < 2 || tokens.len() < minimum_repetitions {
        return false;
    }
    let maximum_phrase_tokens = tokens.len() / minimum_repetitions;
    (1..=maximum_phrase_tokens).any(|phrase_tokens| {
        let run_tokens = phrase_tokens.saturating_mul(minimum_repetitions);
        tokens.windows(run_tokens).any(|window| {
            let phrase = &window[..phrase_tokens];
            window[phrase_tokens..]
                .chunks_exact(phrase_tokens)
                .all(|candidate| candidate == phrase)
        })
    })
}

fn normalized_phrase(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|character| {
            if character.is_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn short_hash(value: &[u8]) -> String {
    let digest = Sha256::digest(value);
    digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meetings::{
        config::{
            ConfigIdentifier, ModelDownloadUrl, MIN_MODEL_DISK_RESERVE_BYTES,
            MODEL_MANIFEST_SCHEMA_VERSION,
        },
        transcriber::{LocalFinalizeCommand, PersistedAudioSource},
    };
    use std::{
        fs,
        str::FromStr,
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc, Mutex,
        },
    };
    use tempfile::TempDir;

    fn manifest(bytes: &[u8]) -> ModelManifest {
        ModelManifest {
            schema_version: MODEL_MANIFEST_SCHEMA_VERSION,
            model_id: ConfigIdentifier::new("whisper-small", "model id").unwrap(),
            version: ConfigIdentifier::new("pinned", "model version").unwrap(),
            platform: RuntimePlatform::MACOS_AARCH64,
            artifact_bytes: bytes.len() as u64,
            sha256: Sha256Digest::calculate(bytes).unwrap(),
            download_url: ModelDownloadUrl::new("https://models.example.com/whisper-small.bin")
                .unwrap(),
            disk_reserve_bytes: MIN_MODEL_DISK_RESERVE_BYTES,
        }
    }

    fn install_model(root: &Path, manifest: &ModelManifest, bytes: &[u8]) {
        let directory = root
            .join(manifest.model_id.as_str())
            .join(manifest.version.as_str());
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("model.bin"), bytes).unwrap();
    }

    struct FixtureArtifacts(PathBuf);

    impl ManagedWhisperArtifactResolver for FixtureArtifacts {
        fn artifact_for_use(&self, model_id: &str) -> Result<PathBuf, String> {
            Ok(self.0.join(model_id).join("pinned").join("model.bin"))
        }
    }

    fn artifacts(root: impl Into<PathBuf>) -> Arc<dyn ManagedWhisperArtifactResolver> {
        Arc::new(FixtureArtifacts(root.into()))
    }

    struct FakeBackend {
        prepares: AtomicUsize,
        calls: Arc<Mutex<Vec<Vec<f32>>>>,
    }

    impl FakeBackend {
        fn new(calls: Arc<Mutex<Vec<Vec<f32>>>>) -> Self {
            Self {
                prepares: AtomicUsize::new(0),
                calls,
            }
        }
    }

    impl WhisperInferenceBackend for FakeBackend {
        fn prepare(
            &self,
            artifact: &VerifiedModelArtifact,
        ) -> Result<PreparedWhisperSession, String> {
            self.prepares.fetch_add(1, Ordering::SeqCst);
            Ok(PreparedWhisperSession {
                artifact_path: artifact.path.clone(),
                artifact_sha256: artifact.sha256,
                runtime: WhisperRuntimeIdentity {
                    id: "fake-metal".into(),
                    version: "test".into(),
                },
                session: Box::new(FakeSession {
                    calls: Arc::clone(&self.calls),
                }),
            })
        }
    }

    struct FakeSession {
        calls: Arc<Mutex<Vec<Vec<f32>>>>,
    }

    impl WhisperInferenceSession for FakeSession {
        fn transcribe(
            &mut self,
            samples: &[f32],
            _history: &str,
            _attempt: DecodeAttempt,
        ) -> Result<Vec<DecodedSegment>, String> {
            self.calls.lock().unwrap().push(samples.to_vec());
            Ok(vec![DecodedSegment {
                start_ms: 100,
                end_ms: samples.len() as u64 * 1_000 / SAMPLE_RATE_HZ as u64,
                text: if samples.get(100).copied().unwrap_or_default() > 0.0 {
                    "microphone speech".into()
                } else {
                    "system speech".into()
                },
                language: Some("en".into()),
                confidence: Some(0.9),
            }])
        }
    }

    #[derive(Default)]
    struct CollectingSink {
        batches: Vec<NormalizedTranscriptBatch>,
        gaps: Vec<TranscriptGapInput>,
    }

    impl NormalizedBatchSink for CollectingSink {
        fn ingest_gap(&mut self, gap: TranscriptGapInput) -> Result<(), String> {
            self.gaps.push(gap);
            Ok(())
        }

        fn ingest(&mut self, batch: NormalizedTranscriptBatch) -> Result<(), String> {
            batch.validate().map_err(|error| error.to_string())?;
            self.batches.push(batch);
            Ok(())
        }

        fn final_segment_count(&self) -> u64 {
            self.batches
                .iter()
                .flat_map(|batch| &batch.segments)
                .filter(|segment| segment.state == SegmentState::Final)
                .count() as u64
        }
    }

    fn write_chunk(root: &Path, meeting_id: &str, sequence: u64, left: f32, right: f32) {
        for (channel, value) in [("microphone", left), ("system", right)] {
            let directory = root.join(meeting_id).join("audio").join(channel);
            fs::create_dir_all(&directory).unwrap();
            let mut bytes = Vec::with_capacity(SAMPLE_RATE_HZ * size_of::<f32>());
            for index in 0..SAMPLE_RATE_HZ {
                let time = index as f32 / SAMPLE_RATE_HZ as f32;
                let carrier = (std::f32::consts::TAU * 130.0 * time).sin()
                    + 0.55 * (std::f32::consts::TAU * 260.0 * time).sin()
                    + 0.25 * (std::f32::consts::TAU * 520.0 * time).sin();
                let syllabic_envelope =
                    0.35 + 0.65 * (std::f32::consts::PI * 3.5 * time).sin().abs();
                let sample = value * carrier * syllabic_envelope;
                bytes.extend_from_slice(&sample.clamp(-1.0, 1.0).to_le_bytes());
            }
            fs::write(directory.join(format!("{sequence:08}.f32le")), bytes).unwrap();
        }
    }

    #[test]
    fn verify_requires_exact_managed_artifact_before_probing_runtime() {
        let temporary = TempDir::new().unwrap();
        let expected = b"verified managed whisper model";
        let manifest = manifest(expected);
        install_model(
            temporary.path(),
            &manifest,
            b"tampered managed whisper model",
        );
        let calls = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(FakeBackend::new(calls));
        let runner = ManagedWhisperTranscriber::new(
            ManagedModelRegistry::new(
                artifacts(temporary.path()),
                [manifest],
                Some(RuntimePlatform::MACOS_AARCH64),
            )
            .unwrap(),
            backend.clone(),
            2,
            Duration::from_millis(1),
        )
        .unwrap();

        let error = runner.verify("whisper-small").unwrap_err();

        assert!(error.contains("exact size check") || error.contains("checksum check"));
        assert_eq!(backend.prepares.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn finalization_tails_durable_channels_and_emits_partial_then_final_revisions() {
        let temporary = TempDir::new().unwrap();
        let model_root = temporary.path().join("models");
        let audio_root = temporary.path().join("meetings");
        let expected = b"verified managed whisper model";
        let manifest = manifest(expected);
        install_model(&model_root, &manifest, expected);
        write_chunk(&audio_root, "meeting-1", 0, 0.25, -0.25);
        write_chunk(&audio_root, "meeting-1", 1, 0.25, -0.25);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(FakeBackend::new(Arc::clone(&calls)));
        let runner = ManagedWhisperTranscriber::new(
            ManagedModelRegistry::new(
                artifacts(model_root),
                [manifest],
                Some(RuntimePlatform::MACOS_AARCH64),
            )
            .unwrap(),
            backend.clone(),
            2,
            Duration::from_millis(1),
        )
        .unwrap();
        let evidence = runner.verify("whisper-small").unwrap();
        assert_eq!(evidence.runtime_id, "fake-metal");
        let audio = PersistedAudioSource::new(audio_root, "meeting-1").unwrap();
        let (finalize_tx, finalize_rx) = mpsc::channel();
        finalize_tx
            .send(LocalFinalizeCommand {
                observed_at: "2026-07-31T10:00:00Z".into(),
            })
            .unwrap();
        let mut sink = CollectingSink::default();

        runner
            .run(LocalTranscriptionContext {
                meeting_id: "meeting-1",
                run_id: "run-1",
                model_id: "whisper-small",
                first_sequence: 0,
                audio: &audio,
                finalize: &finalize_rx,
                sink: &mut sink,
            })
            .unwrap();

        assert_eq!(calls.lock().unwrap().len(), 2);
        assert_eq!(sink.batches.len(), 4);
        assert_eq!(
            sink.batches
                .iter()
                .map(|batch| batch.provider_sequence)
                .collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        for pair in sink.batches.as_chunks::<2>().0.iter() {
            assert_eq!(pair[0].segments[0].revision, 0);
            assert_eq!(pair[0].segments[0].state, SegmentState::Partial);
            assert_eq!(pair[1].segments[0].revision, 1);
            assert_eq!(pair[1].segments[0].state, SegmentState::Final);
            assert_eq!(
                pair[0].segments[0].segment_id,
                pair[1].segments[0].segment_id
            );
            assert_eq!(pair[0].segments[0].start_ms, 100);
            assert_eq!(pair[0].segments[0].end_ms, 2_000);
        }
        assert_eq!(
            sink.batches[0].segments[0]
                .channel_id
                .as_ref()
                .unwrap()
                .as_str(),
            "microphone"
        );
        assert_eq!(
            sink.batches[2].segments[0]
                .channel_id
                .as_ref()
                .unwrap()
                .as_str(),
            "system"
        );
        assert_eq!(sink.final_segment_count(), 2);
        assert_eq!(backend.prepares.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn silence_never_fabricates_a_transcript() {
        let mut stream = StreamingState::new("run-1", 0, 1, Duration::from_millis(1));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut inference = FakeSession {
            calls: Arc::clone(&calls),
        };
        let mut sink = CollectingSink::default();
        let bytes = vec![0_u8; SAMPLE_RATE_HZ * BYTES_PER_FRAME];

        stream
            .accept_chunk(
                PersistedAudioChunk {
                    sequence: 0,
                    start_ms: 0,
                    end_ms: 1_000,
                    bytes,
                },
                &mut inference,
                &mut sink,
            )
            .unwrap();

        assert!(calls.lock().unwrap().is_empty());
        assert!(sink.batches.is_empty());
    }

    #[test]
    fn room_tone_and_isolated_clicks_do_not_open_the_voice_gate() {
        let mut detector = VoiceActivityDetector::default_boxed();
        let mut noise = Vec::with_capacity(SAMPLE_RATE_HZ * 8);
        let mut state = 0x1234_5678_u32;
        for index in 0..noise.capacity() {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = ((state >> 8) as f32 / 0x00ff_ffff as f32) * 2.0 - 1.0;
            let click = matches!(index, 19_000 | 19_001 | 73_000).then_some(0.18);
            noise.push(click.unwrap_or(white * 0.002));
        }

        assert!(!contains_speech(&noise, detector.as_mut()));
    }

    #[test]
    fn sustained_speech_like_harmonics_open_the_voice_gate() {
        let mut detector = VoiceActivityDetector::default_boxed();
        let mut samples = Vec::with_capacity(SAMPLE_RATE_HZ * 2);
        for index in 0..samples.capacity() {
            let time = index as f32 / SAMPLE_RATE_HZ as f32;
            let carrier = (std::f32::consts::TAU * 125.0 * time).sin()
                + 0.7 * (std::f32::consts::TAU * 250.0 * time).sin()
                + 0.35 * (std::f32::consts::TAU * 500.0 * time).sin()
                + 0.15 * (std::f32::consts::TAU * 1_500.0 * time).sin();
            let envelope = (std::f32::consts::PI * 4.0 * time).sin().abs();
            samples.push((0.06 * carrier * envelope).clamp(-1.0, 1.0));
        }

        assert!(contains_speech(&samples, detector.as_mut()));
    }

    #[test]
    fn low_confidence_punctuation_and_repeated_decoder_output_are_suppressed() {
        let segment = |text: &str, confidence: f32| DecodedSegment {
            start_ms: 0,
            end_ms: 1_000,
            text: text.into(),
            language: Some("en".into()),
            confidence: Some(confidence),
        };
        let short_backchannel = ["Yeah."; MIN_UNSAFE_PROMPT_REPETITIONS + 1].join(" ");
        let filtered = suppress_implausible_segments(vec![
            segment("Subscribe", 0.99),
            segment(" subscribe! ", 0.95),
            segment("SUBSCRIBE.", 0.97),
            segment("investigación 같이", 0.12),
            segment("...", 0.99),
            segment(&["Yeah."; 110].join(" "), 0.98),
            segment(&["Mm."; 109].join(" "), 0.98),
            segment(&short_backchannel, 0.98),
            segment("The deployment is ready.", 0.86),
        ]);

        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].text, short_backchannel);
        assert_eq!(filtered[1].text, "The deployment is ready.");
    }

    #[test]
    fn repeated_decoder_output_never_becomes_the_next_history_prompt() {
        let safe = ["Yeah."; MIN_UNSAFE_PROMPT_REPETITIONS - 1].join(" ");
        let poisoned = ["Yeah."; MIN_UNSAFE_PROMPT_REPETITIONS].join(" ");
        let repeated_phrase = ["Thank you."; MIN_UNSAFE_PROMPT_REPETITIONS].join(" ");

        assert_eq!(safe_history_prompt(&safe), safe);
        assert_eq!(safe_history_prompt(&poisoned), "");
        assert_eq!(safe_history_prompt(&repeated_phrase), "");
    }

    fn decision_loop(repetitions: usize) -> String {
        std::iter::repeat_n(
            "I think that's a really important decision right so",
            repetitions,
        )
        .collect::<Vec<_>>()
        .join(" ")
    }

    fn speech_segment(text: &str) -> DecodedSegment {
        DecodedSegment {
            start_ms: 0,
            end_ms: 30_000,
            text: text.into(),
            language: Some("en".into()),
            confidence: Some(0.95),
        }
    }

    #[test]
    fn long_repeated_phrases_are_detected_within_and_across_segments() {
        let repeated = format!("you know. {} i think that's a really", decision_loop(21));
        assert!(has_repetition_loop(&[speech_segment(&repeated)]));
        assert_eq!(safe_history_prompt(&repeated), "");
        assert!(suppress_implausible_segments(vec![speech_segment(&repeated)]).is_empty());

        let segments = vec![speech_segment(&decision_loop(1)); 12];
        assert!(has_repetition_loop(&segments));
        assert!(!has_repetition_loop(&[speech_segment(&decision_loop(2))]));
        assert!(!has_repetition_loop(&[speech_segment(
            "Yes, yes. We can try it. No, no, keep the original. Yes, yes, that works.",
        )]));
    }

    struct ScriptedSession {
        responses: std::collections::VecDeque<Result<Vec<DecodedSegment>, String>>,
        calls: Vec<(Vec<f32>, String, DecodeAttempt)>,
    }

    impl ScriptedSession {
        fn new(responses: Vec<Result<Vec<DecodedSegment>, String>>) -> Self {
            Self {
                responses: responses.into(),
                calls: Vec::new(),
            }
        }
    }

    impl WhisperInferenceSession for ScriptedSession {
        fn transcribe(
            &mut self,
            samples: &[f32],
            history: &str,
            attempt: DecodeAttempt,
        ) -> Result<Vec<DecodedSegment>, String> {
            self.calls.push((samples.to_vec(), history.into(), attempt));
            self.responses
                .pop_front()
                .expect("unexpected decoder retry")
        }
    }

    fn speech_window(history: &str) -> Option<ReadyWindow> {
        Some(ReadyWindow {
            channel_id: "microphone",
            speaker: "You",
            start_ms: 2_880_000,
            end_ms: 2_910_000,
            samples: vec![0.1, -0.2, 0.3],
            history: history.into(),
            contains_speech: true,
        })
    }

    #[test]
    fn repeated_window_retries_same_audio_once_and_only_publishes_recovered_text() {
        let mut stream = StreamingState::new("retry-run", 0, 30, DEFAULT_POLL_INTERVAL);
        stream.remember_history("microphone", "Previous context.");
        stream.remember_history("system", "Other speaker context.");
        let mut inference = ScriptedSession::new(vec![
            Ok(vec![speech_segment(&decision_loop(21))]),
            Ok(vec![speech_segment("You know.")]),
            Ok(vec![speech_segment("We can discuss it tomorrow.")]),
        ]);
        let mut sink = CollectingSink::default();
        stream
            .emit_channel(
                speech_window("Previous context."),
                &mut inference,
                &mut sink,
            )
            .unwrap();

        assert_eq!(inference.calls.len(), 2);
        assert_eq!(inference.calls[0].0, inference.calls[1].0);
        assert_eq!(inference.calls[0].1, "Previous context.");
        assert_eq!(inference.calls[0].2, DecodeAttempt::Initial);
        assert_eq!(inference.calls[1].1, "");
        assert_eq!(inference.calls[1].2, DecodeAttempt::Retry);
        assert_eq!(stream.microphone.history, "You know.");
        assert_eq!(stream.system.history, "Other speaker context.");
        assert_eq!(sink.batches.len(), 2);
        for batch in &sink.batches {
            assert_eq!(batch.segments[0].text, "You know.");
            assert_eq!(batch.segments[0].start_ms, 2_880_000);
            assert_eq!(batch.segments[0].end_ms, 2_910_000);
        }
        let history = stream.microphone.history.clone();
        stream
            .emit_channel(speech_window(&history), &mut inference, &mut sink)
            .unwrap();
        assert_eq!(inference.calls.len(), 3);
        assert_eq!(inference.calls[2].1, "You know.");
        assert_eq!(inference.calls[2].2, DecodeAttempt::Initial);
    }

    fn recovery_window(seconds: usize) -> ReadyWindow {
        let samples = (0..seconds * SAMPLE_RATE_HZ)
            .map(|index| {
                let t = index as f32 / SAMPLE_RATE_HZ as f32;
                let carrier = (std::f32::consts::TAU * 125.0 * t).sin()
                    + 0.7 * (std::f32::consts::TAU * 250.0 * t).sin()
                    + 0.35 * (std::f32::consts::TAU * 500.0 * t).sin()
                    + 0.15 * (std::f32::consts::TAU * 1_500.0 * t).sin();
                0.06 * carrier * (std::f32::consts::PI * 4.0 * t).sin().abs()
            })
            .collect();
        ReadyWindow {
            channel_id: "system",
            speaker: "Them",
            start_ms: 990_000,
            end_ms: 990_000 + seconds as u64 * 1_000,
            samples,
            history: "Prior text.".into(),
            contains_speech: true,
        }
    }

    #[test]
    fn persistent_repetition_subdivides_once_and_continues_after_a_missing_part() {
        let mut stream = StreamingState::new("retry-run", 0, 30, DEFAULT_POLL_INTERVAL);
        let repeated = || Ok(vec![speech_segment(&decision_loop(21))]);
        let mut inference = ScriptedSession::new(vec![
            repeated(),
            repeated(),
            Ok(vec![speech_segment("Recovered first part.")]),
            repeated(),
            Ok(vec![speech_segment("Recovered last part.")]),
            Ok(vec![speech_segment("Other channel.")]),
            Ok(vec![speech_segment("Later window.")]),
        ]);
        let mut sink = CollectingSink::default();
        stream
            .emit_channel(Some(recovery_window(30)), &mut inference, &mut sink)
            .unwrap();
        assert_eq!(inference.calls.len(), 5);
        for (samples, history, attempt) in &inference.calls[2..] {
            assert_eq!(samples.len(), SAMPLE_RATE_HZ * 10);
            assert!(history.is_empty());
            assert_eq!(*attempt, DecodeAttempt::Retry);
        }
        assert_eq!(sink.gaps.len(), 1);
        assert_eq!(
            (sink.gaps[0].start_ms, sink.gaps[0].end_ms),
            (1_000_000, 1_010_000)
        );
        assert_eq!(sink.gaps[0].channel_id.as_deref(), Some("system"));
        assert_eq!(
            sink.gaps[0].reason,
            TranscriptGapReason::TranscriptionFailed
        );
        let finals = sink
            .batches
            .iter()
            .flat_map(|batch| &batch.segments)
            .filter(|segment| segment.state == SegmentState::Final)
            .collect::<Vec<_>>();
        assert_eq!(finals.len(), 2);
        assert_eq!((finals[0].start_ms, finals[0].end_ms), (990_000, 1_000_000));
        assert_eq!(
            (finals[1].start_ms, finals[1].end_ms),
            (1_010_000, 1_020_000)
        );
        assert_ne!(finals[0].segment_id, finals[1].segment_id);
        assert_eq!(stream.system.history, "Recovered last part.");
        stream
            .emit_channel(speech_window(""), &mut inference, &mut sink)
            .unwrap();
        stream.window_index += 1;
        let mut later = recovery_window(30);
        later.start_ms += 30_000;
        later.end_ms += 30_000;
        stream
            .emit_channel(Some(later), &mut inference, &mut sink)
            .unwrap();
        assert_eq!(sink.final_segment_count(), 4);
        assert_eq!(sink.gaps.len(), 1);
    }

    #[test]
    fn recovery_bounds_short_tail_and_skips_silent_parts() {
        let mut window = recovery_window(25);
        window.samples[10 * SAMPLE_RATE_HZ..20 * SAMPLE_RATE_HZ].fill(0.0);
        let repeated = || Ok(vec![speech_segment(&decision_loop(21))]);
        let mut inference =
            ScriptedSession::new(vec![repeated(), repeated(), repeated(), repeated()]);
        let mut stream = StreamingState::new("tail", 0, 30, DEFAULT_POLL_INTERVAL);
        let mut sink = CollectingSink::default();
        stream
            .emit_channel(Some(window), &mut inference, &mut sink)
            .unwrap();
        assert_eq!(inference.calls.len(), 4);
        assert_eq!(inference.calls[3].0.len(), 5 * SAMPLE_RATE_HZ);
        assert_eq!(sink.gaps.len(), 2);
        assert_eq!(
            (sink.gaps[1].start_ms, sink.gaps[1].end_ms),
            (1_010_000, 1_015_000)
        );
        assert!(sink.batches.is_empty());
    }

    #[test]
    fn short_failed_tail_does_not_repeat_the_same_decode_again() {
        let repeated = || Ok(vec![speech_segment(&decision_loop(21))]);
        let mut inference = ScriptedSession::new(vec![repeated(), repeated()]);
        let mut stream = StreamingState::new("short-tail", 0, 30, DEFAULT_POLL_INTERVAL);
        let mut sink = CollectingSink::default();
        stream
            .emit_channel(Some(recovery_window(5)), &mut inference, &mut sink)
            .unwrap();
        assert_eq!(inference.calls.len(), 2);
        assert_eq!(sink.gaps.len(), 1);
        assert_eq!(
            (sink.gaps[0].start_ms, sink.gaps[0].end_ms),
            (990_000, 995_000)
        );
        assert!(sink.batches.is_empty());
    }

    #[test]
    fn decoder_and_gap_persistence_errors_still_fail() {
        for responses in [
            vec![Err("decoder failed".into())],
            vec![
                Ok(vec![speech_segment(&decision_loop(21))]),
                Err("decoder failed".into()),
            ],
            vec![
                Ok(vec![speech_segment(&decision_loop(21))]),
                Ok(vec![speech_segment(&decision_loop(21))]),
                Err("decoder failed".into()),
            ],
        ] {
            let mut stream = StreamingState::new("errors", 0, 30, DEFAULT_POLL_INTERVAL);
            let mut inference = ScriptedSession::new(responses);
            let mut sink = CollectingSink::default();
            assert_eq!(
                stream
                    .emit_channel(Some(recovery_window(30)), &mut inference, &mut sink)
                    .unwrap_err(),
                "decoder failed"
            );
            assert!(sink.batches.is_empty());
        }
        struct FailedSink;
        impl NormalizedBatchSink for FailedSink {
            fn ingest(&mut self, _: NormalizedTranscriptBatch) -> Result<(), String> {
                panic!("no text expected")
            }
            fn ingest_gap(&mut self, _: TranscriptGapInput) -> Result<(), String> {
                Err("disk failed".into())
            }
            fn final_segment_count(&self) -> u64 {
                0
            }
        }
        let mut inference = ScriptedSession::new(
            (0..3)
                .map(|_| Ok(vec![speech_segment(&decision_loop(21))]))
                .collect(),
        );
        let mut stream = StreamingState::new("errors", 0, 30, DEFAULT_POLL_INTERVAL);
        assert_eq!(
            stream
                .emit_channel(Some(recovery_window(30)), &mut inference, &mut FailedSink)
                .unwrap_err(),
            "disk failed"
        );
    }

    #[test]
    fn short_repeated_speech_is_kept_without_retry_or_unsafe_context() {
        let mut stream = StreamingState::new("retry-run", 0, 30, DEFAULT_POLL_INTERVAL);
        let speech = ["Yeah."; 7].join(" ");
        let mut inference = ScriptedSession::new(vec![Ok(vec![speech_segment(&speech)])]);
        let mut sink = CollectingSink::default();
        stream
            .emit_channel(speech_window(""), &mut inference, &mut sink)
            .unwrap();
        assert_eq!(inference.calls.len(), 1);
        assert_eq!(sink.batches[1].segments[0].text, speech);
        assert!(stream.microphone.history.is_empty());
    }

    #[test]
    fn unsafe_previous_context_is_cleared_even_when_no_speech_is_returned() {
        let mut stream = StreamingState::new("retry-run", 0, 30, DEFAULT_POLL_INTERVAL);
        let history = decision_loop(6);
        stream.microphone.history = history.clone();
        let mut inference = ScriptedSession::new(vec![Ok(Vec::new())]);
        let mut sink = CollectingSink::default();
        stream
            .emit_channel(speech_window(&history), &mut inference, &mut sink)
            .unwrap();
        assert_eq!(inference.calls[0].1, "");
        assert!(stream.microphone.history.is_empty());
        assert!(sink.batches.is_empty());

        // Repetition can also accumulate across otherwise acceptable windows.
        stream.remember_history("microphone", &decision_loop(3));
        assert!(!stream.microphone.history.is_empty());
        stream.remember_history("microphone", &decision_loop(3));
        assert!(stream.microphone.history.is_empty());
    }

    #[test]
    fn finalization_drains_every_bounded_tail_page_before_returning() {
        let temporary = TempDir::new().unwrap();
        let model_root = temporary.path().join("models");
        let audio_root = temporary.path().join("meetings");
        let expected = b"verified managed whisper model";
        let manifest = manifest(expected);
        install_model(&model_root, &manifest, expected);
        for sequence in 0..40 {
            write_chunk(&audio_root, "meeting-long", sequence, 0.2, -0.2);
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(FakeBackend::new(Arc::clone(&calls)));
        let runner = ManagedWhisperTranscriber::new(
            ManagedModelRegistry::new(
                artifacts(model_root),
                [manifest],
                Some(RuntimePlatform::MACOS_AARCH64),
            )
            .unwrap(),
            backend,
            DEFAULT_WINDOW_CHUNKS,
            Duration::from_millis(1),
        )
        .unwrap();
        let audio = PersistedAudioSource::new(audio_root, "meeting-long").unwrap();
        let (finalize_tx, finalize_rx) = mpsc::channel();
        finalize_tx
            .send(LocalFinalizeCommand {
                observed_at: "2026-07-31T10:00:00Z".into(),
            })
            .unwrap();
        let mut sink = CollectingSink::default();

        runner
            .run(LocalTranscriptionContext {
                meeting_id: "meeting-long",
                run_id: "run-long",
                model_id: "whisper-small",
                first_sequence: 0,
                audio: &audio,
                finalize: &finalize_rx,
                sink: &mut sink,
            })
            .unwrap();

        // One thirty-second checkpoint and one ten-second Stop tail,
        // independently transcribed per channel.
        assert_eq!(calls.lock().unwrap().len(), 4);
        assert_eq!(sink.final_segment_count(), 4);
        let last_end = sink
            .batches
            .iter()
            .flat_map(|batch| &batch.segments)
            .map(|segment| segment.end_ms)
            .max()
            .unwrap();
        assert_eq!(last_end, 40_000);
    }

    #[test]
    fn invalid_samples_fail_instead_of_poisoning_inference() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&f32::NAN.to_le_bytes());
        bytes.extend_from_slice(&0_f32.to_le_bytes());

        assert!(split_stereo_f32le(&bytes)
            .unwrap_err()
            .contains("non-finite"));
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_link_model_artifacts_are_rejected() {
        use std::os::unix::fs::symlink;

        let temporary = TempDir::new().unwrap();
        let bytes = b"verified managed whisper model";
        let manifest = manifest(bytes);
        let directory = temporary
            .path()
            .join(manifest.model_id.as_str())
            .join(manifest.version.as_str());
        fs::create_dir_all(&directory).unwrap();
        let outside = temporary.path().join("outside.bin");
        fs::write(&outside, bytes).unwrap();
        symlink(outside, directory.join("model.bin")).unwrap();
        let registry = ManagedModelRegistry::new(
            artifacts(temporary.path()),
            [manifest],
            Some(RuntimePlatform::MACOS_AARCH64),
        )
        .unwrap();

        assert!(registry
            .verify("whisper-small")
            .unwrap_err()
            .contains("symbolic link"));
    }

    #[test]
    fn checksum_parser_fixture_is_exact() {
        let digest = Sha256Digest::from_str(
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        )
        .unwrap();
        assert_eq!(
            digest.to_string(),
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
        );
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn production_build_registers_a_metal_device() {
        require_metal_device().unwrap();
    }

    /// Release smoke for the exact managed model and the real Metal decoder.
    ///
    /// This is ignored because its immutable model is 487 MB and the audio
    /// fixture is intentionally not bundled in the repository. The release
    /// procedure supplies mono 16 kHz PCM WAV via `MIMIR_SCRIBE_WAV_PATH` and
    /// the verified `ggml-small.bin` via `MIMIR_SCRIBE_MODEL_PATH`.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    #[ignore = "requires the pinned 487 MB model and a real speech WAV fixture"]
    fn production_metal_model_transcribes_real_speech() {
        let model_path = PathBuf::from(
            std::env::var_os("MIMIR_SCRIBE_MODEL_PATH")
                .expect("MIMIR_SCRIBE_MODEL_PATH must name the pinned ggml-small.bin"),
        );
        let wav_path = PathBuf::from(
            std::env::var_os("MIMIR_SCRIBE_WAV_PATH")
                .expect("MIMIR_SCRIBE_WAV_PATH must name a mono 16 kHz PCM WAV"),
        );
        let model_file = File::open(&model_path).unwrap();
        let model_sha256 = Sha256Digest::calculate(model_file).unwrap();
        assert_eq!(
            model_sha256.to_string(),
            "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b"
        );
        assert_eq!(fs::metadata(&model_path).unwrap().len(), 487_601_967);

        let artifact = VerifiedModelArtifact {
            path: model_path,
            sha256: model_sha256,
        };
        let mut prepared = MetalWhisperBackend.prepare(&artifact).unwrap();
        let samples = read_mono_pcm16_wav(&wav_path).unwrap();
        let segments = prepared
            .session
            .transcribe(&samples, "", DecodeAttempt::Initial)
            .unwrap();

        assert!(
            segments
                .iter()
                .any(|segment| !segment.text.trim().is_empty()),
            "real Metal inference returned no speech"
        );
        assert!(
            segments
                .windows(2)
                .all(|pair| pair[0].start_ms <= pair[1].start_ms),
            "real Metal inference returned unordered segments"
        );
    }

    /// Supply one speech window (at most 30 seconds), a catalog model, and
    /// optional prior context. Fixtures stay outside the repository.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    #[ignore = "requires MIMIR_SCRIBE_MODEL_PATH and MIMIR_SCRIBE_WAV_PATH"]
    fn production_metal_window_repetition_regression() {
        let model_path = PathBuf::from(std::env::var_os("MIMIR_SCRIBE_MODEL_PATH").unwrap());
        let wav_path = PathBuf::from(std::env::var_os("MIMIR_SCRIBE_WAV_PATH").unwrap());
        let history = std::env::var_os("MIMIR_SCRIBE_HISTORY_PATH")
            .map(|path| fs::read_to_string(path).unwrap())
            .unwrap_or_default();
        let sha256 = Sha256Digest::calculate(File::open(&model_path).unwrap()).unwrap();
        let length = fs::metadata(&model_path).unwrap().len();
        assert!(crate::meetings::platform::builtin_model_catalog()
            .unwrap()
            .iter()
            .any(
                |entry| entry.manifest.sha256 == sha256 && entry.manifest.artifact_bytes == length
            ));
        let mut prepared = MetalWhisperBackend
            .prepare(&VerifiedModelArtifact {
                path: model_path,
                sha256,
            })
            .unwrap();
        let samples = read_mono_pcm16_wav(&wav_path).unwrap();
        assert!(!samples.is_empty() && samples.len() <= 30 * SAMPLE_RATE_HZ);

        let mut stream = StreamingState::new("real-window", 0, 30, DEFAULT_POLL_INTERVAL);
        let mut sink = CollectingSink::default();
        stream
            .emit_channel(
                Some(ReadyWindow {
                    channel_id: "microphone",
                    speaker: "You",
                    start_ms: 0,
                    end_ms: samples.len() as u64 * 1_000 / SAMPLE_RATE_HZ as u64,
                    contains_speech: true,
                    samples,
                    history,
                }),
                prepared.session.as_mut(),
                &mut sink,
            )
            .unwrap();
        assert!(sink.final_segment_count() > 0);
        assert!(
            sink.gaps.is_empty(),
            "the supplied regression window must recover without gaps"
        );
        assert!(!stream.microphone.history.is_empty());
    }

    /// Compare normal speech and silence against the pre-recovery decode path.
    /// Audio remains outside the repository and transcript text is not logged.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    #[ignore = "requires MIMIR_SCRIBE_MODEL_PATH and MIMIR_SCRIBE_WAV_PATH"]
    fn production_metal_healthy_audio_preserves_previous_output() {
        struct CountingSession<'a> {
            inner: &'a mut dyn WhisperInferenceSession,
            calls: usize,
        }
        impl WhisperInferenceSession for CountingSession<'_> {
            fn transcribe(
                &mut self,
                samples: &[f32],
                history: &str,
                attempt: DecodeAttempt,
            ) -> Result<Vec<DecodedSegment>, String> {
                self.calls += 1;
                self.inner.transcribe(samples, history, attempt)
            }
        }
        let model_path = PathBuf::from(std::env::var_os("MIMIR_SCRIBE_MODEL_PATH").unwrap());
        let wav_path = PathBuf::from(std::env::var_os("MIMIR_SCRIBE_WAV_PATH").unwrap());
        let sha256 = Sha256Digest::calculate(File::open(&model_path).unwrap()).unwrap();
        let length = fs::metadata(&model_path).unwrap().len();
        assert!(crate::meetings::platform::builtin_model_catalog()
            .unwrap()
            .iter()
            .any(
                |entry| entry.manifest.sha256 == sha256 && entry.manifest.artifact_bytes == length
            ));
        let mut prepared = MetalWhisperBackend
            .prepare(&VerifiedModelArtifact {
                path: model_path,
                sha256,
            })
            .unwrap();
        let samples = read_mono_pcm16_wav(&wav_path).unwrap();
        assert!(!samples.is_empty());
        let mut previous = StreamingState::new("comparison", 0, 30, DEFAULT_POLL_INTERVAL);
        let mut current = StreamingState::new("comparison", 0, 30, DEFAULT_POLL_INTERVAL);
        if let Some(path) = std::env::var_os("MIMIR_SCRIBE_HISTORY_PATH") {
            let history = fs::read_to_string(path).unwrap();
            previous.remember_history("microphone", &history);
            current.remember_history("microphone", &history);
        }
        let mut expected = CollectingSink::default();
        let mut actual = CollectingSink::default();
        let mut detector = VoiceActivityDetector::default_boxed();
        let mut speech_windows = 0;
        let mut silent_windows = 0;
        for (index, samples) in samples.chunks(30 * SAMPLE_RATE_HZ).enumerate() {
            let start_ms = index as u64 * 30_000;
            let window = ReadyWindow {
                channel_id: "microphone",
                speaker: "You",
                start_ms,
                end_ms: start_ms + samples.len() as u64 * 1_000 / SAMPLE_RATE_HZ as u64,
                samples: samples.to_vec(),
                history: current.microphone.history.clone(),
                contains_speech: contains_speech(samples, detector.as_mut()),
            };
            let mut expected_calls = 0;
            if window.contains_speech {
                speech_windows += 1;
                // This is the old successful path: initial decode, optional
                // context-free beam retry, then the unchanged segment filter.
                let history = safe_history_prompt(&previous.microphone.history).to_owned();
                if history.is_empty() {
                    previous.microphone.history.clear();
                }
                let mut decoded = prepared
                    .session
                    .transcribe(samples, &history, DecodeAttempt::Initial)
                    .unwrap();
                expected_calls += 1;
                if has_repetition_loop(&decoded) {
                    previous.microphone.history.clear();
                    decoded = prepared
                        .session
                        .transcribe(samples, "", DecodeAttempt::Retry)
                        .unwrap();
                    expected_calls += 1;
                }
                assert!(!has_repetition_loop(&decoded), "fixture window {index} already failed before the change; use the recovery regression probe");
                previous
                    .emit_decoded(&window, decoded, None, &mut expected)
                    .unwrap();
            } else {
                silent_windows += 1;
            }
            let mut inference = CountingSession {
                inner: prepared.session.as_mut(),
                calls: 0,
            };
            current
                .emit_channel(Some(window), &mut inference, &mut actual)
                .unwrap();
            assert_eq!(
                inference.calls, expected_calls,
                "normal audio added decoder work at window {index}"
            );
            assert_eq!(
                actual.batches, expected.batches,
                "normal transcript changed at window {index}"
            );
            assert_eq!(current.microphone.history, previous.microphone.history);
            assert!(actual.gaps.is_empty());
            previous.window_index += 1;
            current.window_index += 1;
        }
        assert!(speech_windows > 0 && actual.final_segment_count() > 0);
        eprintln!("Compared {speech_windows} speech windows and {silent_windows} silent windows; output and decode counts match.");
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn release_wav_loader_rejects_wrong_rate_and_decodes_pcm16() {
        let temporary = TempDir::new().unwrap();
        let path = temporary.path().join("speech.wav");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&40_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&16_000_u32.to_le_bytes());
        bytes.extend_from_slice(&32_000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        bytes.extend_from_slice(&i16::MIN.to_le_bytes());
        bytes.extend_from_slice(&i16::MAX.to_le_bytes());
        fs::write(&path, bytes).unwrap();

        assert_eq!(
            read_mono_pcm16_wav(&path).unwrap(),
            vec![-1.0, 32767.0 / 32768.0]
        );
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn read_mono_pcm16_wav(path: &Path) -> Result<Vec<f32>, String> {
        let bytes =
            fs::read(path).map_err(|error| format!("could not read WAV fixture: {error}"))?;
        if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err("speech fixture must be a RIFF/WAVE file".into());
        }
        let mut cursor = 12_usize;
        let mut format = None;
        let mut data = None;
        while cursor.checked_add(8).is_some_and(|end| end <= bytes.len()) {
            let id = &bytes[cursor..cursor + 4];
            let length =
                u32::from_le_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap()) as usize;
            let start = cursor + 8;
            let end = start
                .checked_add(length)
                .ok_or_else(|| "WAV chunk length overflowed".to_string())?;
            if end > bytes.len() {
                return Err("WAV chunk exceeds the fixture length".into());
            }
            if id == b"fmt " {
                if length < 16 {
                    return Err("WAV fmt chunk is truncated".into());
                }
                format = Some((
                    u16::from_le_bytes(bytes[start..start + 2].try_into().unwrap()),
                    u16::from_le_bytes(bytes[start + 2..start + 4].try_into().unwrap()),
                    u32::from_le_bytes(bytes[start + 4..start + 8].try_into().unwrap()),
                    u16::from_le_bytes(bytes[start + 14..start + 16].try_into().unwrap()),
                ));
            } else if id == b"data" {
                data = Some(&bytes[start..end]);
            }
            cursor = end + (length & 1);
        }
        let (encoding, channels, sample_rate, bits) =
            format.ok_or_else(|| "WAV fixture has no fmt chunk".to_string())?;
        if (encoding, channels, sample_rate, bits) != (1, 1, 16_000, 16) {
            return Err("speech fixture must be mono 16 kHz 16-bit PCM".into());
        }
        let data = data.ok_or_else(|| "WAV fixture has no data chunk".to_string())?;
        if data.len() % 2 != 0 {
            return Err("WAV PCM data must contain complete 16-bit samples".into());
        }
        Ok(data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|sample| i16::from_le_bytes([sample[0], sample[1]]) as f32 / 32_768.0)
            .collect())
    }
}
