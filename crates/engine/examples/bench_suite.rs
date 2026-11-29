//! Reproducible performance regression benchmark suite for TextCraft (`cargo run -p xtask -- bench`).
//!
//! Benchmarks the core P0 user pain points in `--release` mode:
//! 1. Loading a 32 MiB (~500,000-line) document into the Rope buffer.
//! 2. 10,000 random line jumps + bounded viewport prefix reads (scrollbar scrubbing).
//! 3. Zero-copy streaming search across 32 MiB (both rare full-file scan and early-capped common query).
//! 4. 4 MiB single-line minified JSON viewport slicing safety (`line_prefix_without_eol`).
//! 5. 50-file Lazy Tab Hydration vs eager opening in `Engine`.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::hint::black_box;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use tempfile::TempDir;
use textcraft_buffer::TextBuffer;
use textcraft_encoding::{TextEncoding, write_chunks_atomic};
use textcraft_engine::{Command, Engine, load_buffer_streaming};
use textcraft_search::{SearchMode, SearchOptions, find_streaming_lines};

const VIEWPORT_LINE_CAP: usize = 8_192;
const UI_SEARCH_CAP: usize = 10_000;

fn generate_32mib_log() -> String {
    let target_bytes = 32 * 1024 * 1024;
    let mut text = String::with_capacity(target_bytes + 256);
    let mut line_no = 0usize;
    while text.len() < target_bytes {
        if line_no % 50_000 == 49_999 {
            text.push_str("2026-11-29T02:30:00Z [ERROR] critical_needle_token shard=");
        } else {
            text.push_str("2026-11-29T02:30:00Z [INFO ] worker_heartbeat_event shard=");
        }
        let digit = char::from(b'0' + u8::try_from(line_no % 10).unwrap_or(0));
        text.push(digit);
        text.push_str(" latency_ms=1.42 status=ok\n");
        line_no += 1;
    }
    text
}

fn bench_large_file_buffer_and_search() {
    let raw = generate_32mib_log();
    let mib = raw.len() as f64 / (1024.0 * 1024.0);

    let t0 = Instant::now();
    let buffer = TextBuffer::from_text(&raw);
    let load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let load_mib_s = mib / (load_ms / 1000.0).max(1e-6);
    let lines = buffer.len_lines();
    println!("[1] 32 MiB Rope Load          : {load_ms:7.2} ms  ({load_mib_s:7.1} MiB/s, {lines} lines, {mib:.2} MiB)");

    // Deterministic LCG for 10,000 random line accesses across the entire 500k-line document.
    let mut state: u64 = 0x5EED_CAFE_1234_5678;
    let jumps = 10_000usize;
    let t1 = Instant::now();
    let mut checksum = 0usize;
    for _ in 0..jumps {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let line = usize::try_from(state >> 32).unwrap_or(0) % lines.max(1);
        if let Some((prefix, truncated)) = buffer.line_prefix_without_eol(line, VIEWPORT_LINE_CAP) {
            checksum = checksum.wrapping_add(prefix.len()).wrapping_add(usize::from(truncated));
        }
    }
    black_box(checksum);
    let jump_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let jump_us = (jump_ms * 1000.0) / jumps as f64;
    println!("[2] 10k Random Line Jumps     : {jump_ms:7.2} ms  ({jump_us:6.2} us/line)");

    let opts = SearchOptions { mode: SearchMode::Literal, case_sensitive: true, whole_word: false };
    let t2 = Instant::now();
    let rare = find_streaming_lines("critical_needle_token", &opts, UI_SEARCH_CAP, |cb| {
        buffer.visit_lines(|start, text| cb(start, text));
    });
    let rare_ms = t2.elapsed().as_secs_f64() * 1000.0;
    let rare_mib_s = mib / (rare_ms / 1000.0).max(1e-6);
    let rare_count = rare.map(|r| r.matches.len()).unwrap_or(0);
    println!("[3a] Streaming Search (full)  : {rare_ms:7.2} ms  ({rare_mib_s:7.1} MiB/s, {rare_count} hits across {mib:.1} MiB)");

    let t3 = Instant::now();
    let capped = find_streaming_lines("worker_heartbeat_event", &opts, UI_SEARCH_CAP, |cb| {
        buffer.visit_lines(|start, text| cb(start, text));
    });
    let capped_ms = t3.elapsed().as_secs_f64() * 1000.0;
    let (capped_count, truncated) = capped.map(|r| (r.matches.len(), r.truncated)).unwrap_or((0, false));
    println!("[3b] Streaming Search (cap)   : {capped_ms:7.2} ms  ({capped_count} hits, truncated={truncated})");
}

fn bench_minified_single_line() {
    let target_bytes = 4 * 1024 * 1024;
    let chunk = r#"{"id":1024,"name":"textcraft","tags":["fast","rust","rope"],"ok":true},"#;
    let mut minified = String::with_capacity(target_bytes + 128);
    minified.push('[');
    while minified.len() < target_bytes {
        minified.push_str(chunk);
    }
    minified.push_str("null]");

    let buffer = TextBuffer::from_text(&minified);
    let iterations = 1_000usize;
    let t0 = Instant::now();
    let mut total_chars = 0usize;
    for _ in 0..iterations {
        if let Some((prefix, truncated)) = buffer.line_prefix_without_eol(0, VIEWPORT_LINE_CAP) {
            total_chars = total_chars.wrapping_add(prefix.len()).wrapping_add(usize::from(truncated));
        }
    }
    black_box(total_chars);
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let per_frame_us = (elapsed_ms * 1000.0) / iterations as f64;
    let mib = minified.len() as f64 / (1024.0 * 1024.0);
    println!("[4] 4 MiB Minified Line Slice : {per_frame_us:7.2} us/frame  ({iterations} frames = {elapsed_ms:.2} ms, line={mib:.2} MiB)");
}

fn bench_lazy_vs_eager_tabs() -> Result<(), String> {
    let dir = TempDir::new().map_err(|e| format!("failed to create temp dir: {e}"))?;
    let file_count = 50usize;
    let payload = "fn benchmark_line() -> usize { 42 }\n".repeat(3_600); // ~128 KiB per file (~6.4 MiB total)
    let mut paths: Vec<PathBuf> = Vec::with_capacity(file_count);
    for idx in 0..file_count {
        let path = dir.path().join(format!("module_{idx:03}.rs"));
        std::fs::write(&path, &payload).map_err(|e| format!("failed to write fixture: {e}"))?;
        paths.push(path);
    }

    let t_eager = Instant::now();
    let mut eager = Engine::new();
    for path in &paths {
        eager.execute(Command::OpenFile { path: path.clone() }).map_err(|e| e.to_string())?;
    }
    let eager_ms = t_eager.elapsed().as_secs_f64() * 1000.0;
    black_box(eager.documents().len());

    let t_lazy = Instant::now();
    let mut lazy = Engine::new();
    if let Some((first, rest)) = paths.split_first() {
        lazy.execute(Command::OpenFile { path: first.clone() }).map_err(|e| e.to_string())?;
        for path in rest {
            lazy.execute(Command::OpenFileLazy { path: path.clone() }).map_err(|e| e.to_string())?;
        }
    }
    let lazy_ms = t_lazy.elapsed().as_secs_f64() * 1000.0;

    let t_hydrate = Instant::now();
    lazy.execute(Command::SwitchTab { index: file_count - 1 }).map_err(|e| e.to_string())?;
    let hydrate_ms = t_hydrate.elapsed().as_secs_f64() * 1000.0;

    let speedup = eager_ms / lazy_ms.max(1e-6);
    println!(
        "[5] 50-File Multi-Tab Open    : lazy {lazy_ms:6.2} ms vs eager {eager_ms:6.2} ms ({speedup:5.1}x faster; 1-tab hydrate = {hydrate_ms:.2} ms)"
    );
    Ok(())
}

fn bench_streaming_io_and_v2_session() -> Result<(), String> {
    let dir = TempDir::new().map_err(|e| format!("tempdir: {e}"))?;
    let raw = generate_32mib_log();
    let mib = raw.len() as f64 / (1024.0 * 1024.0);
    let path = dir.path().join("stream_32mib.log");

    let buf_src = TextBuffer::from_text(&raw);
    let t_save = Instant::now();
    let _ = write_chunks_atomic(&path, buf_src.chunks(), TextEncoding::Utf8).map_err(|e| e.to_string())?;
    let save_ms = t_save.elapsed().as_secs_f64() * 1000.0;
    let save_mib_s = mib / (save_ms / 1000.0).max(1e-6);

    let t_load = Instant::now();
    let (loaded, _meta) = load_buffer_streaming(&path, None).map_err(|e| e.to_string())?;
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    let load_mib_s = mib / (load_ms / 1000.0).max(1e-6);
    black_box(loaded.len_lines());
    println!("[6] 32 MiB Streaming Disk I/O : load {load_ms:6.2} ms ({load_mib_s:6.1} MiB/s) | save {save_ms:6.2} ms ({save_mib_s:6.1} MiB/s)");

    let mut engine = Engine::new();
    let _ = engine.open_preloaded_document(path.clone(), loaded, TextEncoding::Utf8, false);
    engine.execute(Command::InsertText { char_idx: 0, text: "// dirty edit\n".to_owned() }).map_err(|e| e.to_string())?;

    let t_prep = Instant::now();
    let prepared = engine.prepare_session_write(vec!["ERROR".to_owned()], Vec::new());
    let prep_us = t_prep.elapsed().as_secs_f64() * 1_000_000.0;

    let session_path = dir.path().join("session.json");
    let t_write = Instant::now();
    prepared.write_to_disk(&session_path).map_err(|e| e.to_string())?;
    let write_ms = t_write.elapsed().as_secs_f64() * 1000.0;
    println!("[7] 32 MiB Dirty Session v2   : UI prep {prep_us:6.1} us (O(1) Arc Rope) | bg draft write {write_ms:6.2} ms");
    Ok(())
}

fn main() -> ExitCode {
    println!("=== TextCraft Release Performance Benchmark Suite ===");
    bench_large_file_buffer_and_search();
    bench_minified_single_line();
    if let Err(error) = bench_lazy_vs_eager_tabs() {
        eprintln!("benchmark error: {error}");
        return ExitCode::FAILURE;
    }
    if let Err(error) = bench_streaming_io_and_v2_session() {
        eprintln!("benchmark error: {error}");
        return ExitCode::FAILURE;
    }
    println!("=== Benchmark Complete ===");
    ExitCode::SUCCESS
}
