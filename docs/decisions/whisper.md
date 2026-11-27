# Decision: local whisper engine, model manager and STT pipeline

| | |
|---|---|
| Task | A3-03, A3-04, A3-05, A3-06 |
| Requirements | STT-001 to STT-003, STT-007 to STT-009, SEC-006, LIC-003, BLD-002, TRN-003, PER-005 |
| Date | 27 November 2026 |
| Status | Decided |
| Versions checked | `whisper-rs` 0.16.0 (`whisper-rs-sys` 0.15.0), `reqwest` 0.13.5, `sha2` 0.10.9 |

## Engine (A3-03)

- `whisper-rs` 0.16 (Unlicense; whisper.cpp is MIT), statically linked, CPU only. Features: `tracing_backend`, so whisper.cpp and ggml logs go to `tracing` instead of stderr.
- **Utterance-based.** The pipeline sends audio plus `UtteranceEnd` markers. The engine transcribes the whole utterance and sends one `Final`. While the utterance grows, it sends a `Partial` every 2 s of new audio (STT-008), but only if it has caught up with the input and no other inference is running.
- **One model, one inference at a time.** Both channels share one `WhisperContext`, and each stream has its own `WhisperState`. A semaphore allows one inference at a time, because each one already uses every thread it is given. Two at once would just split the CPU. Finals queue; partials are skipped when the CPU is busy.
- **Threads:** `stt.threads`, or physical cores minus one (`num_cpus::get_physical`), at least 1 (STT-001).
- All inference runs in `spawn_blocking`. The state moves into the blocking task and back, and a panic there only costs that utterance.
- Decoding: greedy, `no_context` (each utterance stands alone, so one bad decode doesn't carry into the next), no timestamps. Blank and non-speech suppression is on. Bracketed tags such as `[BLANK_AUDIO]` and `(music)` are dropped. Utterances under 250 ms are ignored, and audio under 1 s is padded with silence.
- Before a model is loaded, its SHA-256 is checked (SEC-006). A missing or damaged model gives a plain-English error with a `RedownloadModel` action.

## Build requirements (BLD-002)

`whisper-rs-sys` builds whisper.cpp with CMake and generates bindings with bindgen at build time:

- **CMake** on `PATH`. The copy inside Visual Studio Build Tools works (`…\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin`).
- **MSVC C++ tools** (already needed for Tauri).
- **LLVM / libclang** (`winget install LLVM.LLVM`, or set `LIBCLANG_PATH`). Its bundled fallback bindings (`WHISPER_DONT_GENERATE_BINDINGS`) are generated on Linux and **do not compile on Windows**: the struct layout asserts overflow. Don't use them.
- Keep the target directory path short. Under a very long path (about 250 characters), MSVC's CMake try-compile fails with `C1041` / `C1083`.

The GitHub `windows-latest` image has CMake and LLVM preinstalled.

**Optimization flags (measured, critical).** With the Visual Studio generator, the `cmake` crate replaces `CMAKE_C_FLAGS_RELEASE` / `CMAKE_CXX_FLAGS_RELEASE` with cc-rs's flags. Those contain no `/O2`, and `/O` flags in `CFLAGS` are dropped. The result is that whisper.cpp builds **unoptimized** even in `--release`. On the i7-1255U, base.en-q5 took a p50 of **21 s** for a 10 s utterance. AVX2 alone didn't help. Setting the flag variables directly fixes it: whisper-rs-sys forwards `CMAKE_*` environment variables as defines, and the `cmake` crate leaves an already-defined flag variable alone:

```
CMAKE_C_FLAGS_RELEASE=-nologo -MD -Brepro -W0 /O2 /Ob2 /DNDEBUG
CMAKE_CXX_FLAGS_RELEASE=/utf-8 -nologo -MD -Brepro -W0 /O2 /Ob2 /DNDEBUG
```

With these and the AVX2 flags below, the p50 is **2.4 s** (PER-005 met).

**AVX2 baseline.** ggml defaults to `GGML_NATIVE=ON`, which builds for the build machine's CPU. A CI runner with AVX-512 would then produce binaries that crash on a user's AVX2-only laptop. Release builds must set:

```
GGML_NATIVE=OFF  GGML_AVX=ON  GGML_AVX2=ON  GGML_FMA=ON  GGML_F16C=ON
```

With MSVC, `GGML_NATIVE=ON` (the default) actually produced **no** AVX at all (`GGML_AVX2:BOOL=OFF` in the CMake cache). `whisper-rs-sys` forwards every `GGML_*` environment variable to CMake.

All seven variables (the two flag variables and five `GGML_*`) are set in the `[env]` block of the repo's `.cargo/config.toml` (approved by the maintainer, 27 November 2026), so dev, CI and release builds match. After changing them, delete `target/*/build/whisper-rs-sys-*` so CMake reconfigures. Debug builds use CMake's `RelWithDebInfo` config, which these variables don't cover, so whisper is slow under `cargo test` without `--release`. Run the fixture tests with `--release`.

Crate features: `veilr-stt-local/whisper` (default) and `veilr/whisper` (default). `cargo build -p veilr --no-default-features` builds the app without whisper, so the cloud mocks still work, on a machine without LLVM.

## Model manager (A3-04)

- **Manifest** (`crates/veilr-stt-local/src/manifest.rs`): `tiny.en`, `base.en`, `small.en`, `base`, `small`, each full plus q5 (`q5_1`) and q8 (`q8_0`), 15 files. They are the GGML files the whisper.cpp project publishes on Hugging Face. URLs are pinned to commit `5359861c739e955e79d9a303bcbc70fb988958b1`, and sizes and SHA-256 come from that commit's LFS metadata. Default `base.en-q5` (STT-002). License link: OpenAI Whisper, MIT (LIC-003).
- **Directory:** `%APPDATA%\com.veilr.app\models` (Tauri's app data dir). The SRS storage table (§6) says this, and so does the app id. STT-003's `%APPDATA%\Veilr\models` is the older wording; behaviour is the same.
- **Download:** into `<file>.part`. Resume uses `Range: bytes=N-`; a `200` reply restarts the file. Network errors, 5xx, 408 and 429 are retried after 1, 2 and 4 s, then the download is `Failed` and keeps its `.part` for next time. Reads time out after 30 s without data. Cancel keeps the `.part`.
- **Verify:** SHA-256 over the finished `.part` (`Verifying`). On a match it is renamed into place; on a mismatch it is deleted. A file under the final name has always passed the check. Loads hash it again, cached in memory per (size, mtime).
- **Progress:** `model://download` at most every 250 ms while bytes arrive, plus one event per state change.
- **HTTP:** `reqwest` with rustls (ring provider) and the OS certificate store, the same setup as `veilr-llm` but built separately (no Track B dependency).
- **Commands:** `stt_models_list`, `stt_model_download` (returns at once; progress via events, failures also as `error://user`), `stt_model_delete` (cancels a running download first).

## Pipeline (A3-05)

`src-tauri/src/stt/`. Per channel: audio worker → `FrameSink` → **lane thread** (Silero `Segmenter`; a thread because the detector isn't `Send`) → **driver task** (owns the engine stream) → `transcript://segment` + `TranscriptSink`.

- Engines come from an `SttRegistry` keyed by `SttEngineId`: whisper for `whisper_local`, and the contract's `MockSttEngine` for every cloud id until the join.
- Segmenter choice: VAD when `stt.vadEnabled`. Otherwise fixed 5 s / 0.5 s windows, except passthrough for Deepgram, which does its own endpointing (VAD-003).
- Timestamps are ms since the session started (STT-007). The session's start on the audio clock is taken when the session goes active. A session that was already active at launch (recovery) starts again from 0. This needs revisiting at J, when the session service owns session time.
- Partials share a segment id until their final (STT-008).
- **Errors** (STT-009): `stt://status` gets `Starting`, `Running`, `Retrying`, `Stopped` or `Failed`. Network, server, timeout, rate-limit and internal start errors are retried after 1, 2, 4, 8, 16, then every 30 s. The user sees one `error://user` per failure streak, and a cloud engine's error carries `SwitchToLocalStt`. Other errors (bad key, missing model) stop that channel and say why. A per-utterance whisper failure is only logged; the stream keeps going.
- The pipeline starts with the session, stops when it ends, and restarts when `SttSettings` change during a session. Nothing in the capture path waits on STT: full queues drop audio and log a warning.

## Fixture tests (A3-06)

`crates/veilr-stt-local/tests/whisper_fixtures.rs`, behind `--features whisper-fixture-tests`. The fixture is `tests/fixtures/jfk.wav` (11 s, public-domain speech, from whisper.cpp's samples). Models are downloaded once into `target/whisper-models` (or `VEILR_WHISPER_MODEL_DIR`) and verified like user downloads.

```powershell
cargo test -p veilr-stt-local --features whisper-fixture-tests --release -- --nocapture
```

The tests cover: the transcript text with `tiny.en-q5`; silence gives no text; partials arrive before the final; Silero VAD feeding whisper end to end; and PER-005 (p50 at most 4 s for a 10 s utterance with `base.en-q5`).

**Results, 27 November 2026, i7-1255U on battery (Balanced plan), 9 threads, optimized AVX2 build:** all 5 pass. PER-005 p50 is 2.42 s, max 2.47 s. tiny.en-q5 transcribes the fixture word for word.

Silence: whisper hallucinated "you" on 3 s of digital silence. The engine now skips audio under −60 dBFS RMS and drops segments with `no_speech_probability > 0.6`.

Threads on this hybrid CPU (2 P-cores + 8 E-cores), in the unoptimized build: 2 threads 55 s, 4 threads 27 s, 9 threads 21 s. More threads help, so the default stays at physical cores minus one. `VEILR_WHISPER_THREADS` overrides the thread count in the fixture tests.
