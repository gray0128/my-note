use std::process::Command;
use std::time::Instant;

use crate::corpus::{CorpusKind, generate_corpus};
use crate::markdown::is_blocked_image_uri;
use crate::mermaid::{rasterize_svg_to_render_image, render_mermaid_svg};

/// Best-effort current process resident memory in KiB (macOS / Linux via `ps`).
pub fn current_rss_kib() -> Option<u64> {
    let pid = std::process::id().to_string();
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

pub fn git_short_rev() -> String {
    Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

#[derive(Debug, Clone)]
pub struct StageABenchReport {
    pub platform: String,
    pub commit: String,
    pub rss_kib: Option<u64>,
    pub corpus_rows: Vec<CorpusBenchRow>,
    pub mermaid_rows: Vec<MermaidBenchRow>,
    pub blocked_uri_checks_passed: usize,
}

#[derive(Debug, Clone)]
pub struct CorpusBenchRow {
    pub name: &'static str,
    pub blocks: usize,
    pub total_bytes: usize,
    pub generate_ms: f64,
    pub estimate_layout_ms: f64,
}

#[derive(Debug, Clone)]
pub struct MermaidBenchRow {
    pub name: &'static str,
    pub samples: usize,
    pub svg_p50_ms: f64,
    pub raster_p50_ms: f64,
    pub svg_bytes: usize,
    pub width_px: u32,
    pub height_px: u32,
}

fn percentile_ms(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Run deterministic headless Stage A probe benchmarks (corpus generation,
/// virtual-list height estimation, SEC-06 URI filtering, and pure-Rust Mermaid SVG+raster).
pub fn run_headless_bench(samples: usize) -> StageABenchReport {
    let samples = samples.max(3);
    let mut corpus_rows = Vec::new();
    for kind in CorpusKind::ALL {
        let t0 = Instant::now();
        let blocks = generate_corpus(kind);
        let generate_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let mut total_bytes = 0usize;
        let mut total_height = 0.0f32;
        for b in &blocks {
            total_bytes += b.text.len();
            total_height += b.estimated_height_px(1080.0);
        }
        std::hint::black_box(total_height);
        let estimate_layout_ms = t1.elapsed().as_secs_f64() * 1000.0;

        corpus_rows.push(CorpusBenchRow {
            name: kind.cli_name(),
            blocks: blocks.len(),
            total_bytes,
            generate_ms,
            estimate_layout_ms,
        });
    }

    let diagrams = [
        (
            "flowchart",
            "flowchart LR\n    A[GPUI Workbench] -->|IPC OpenTicket| B[Local Daemon]\n    B -->|HTTP 303 Cookie| C[SEC-05 Session]\n    C -->|WS Delta| A\n    A -->|Lock Vault| D[Zeroize + Drop Textures]",
        ),
        (
            "sequence",
            "sequenceDiagram\n    participant UI as GPUI UI\n    participant Vault as VaultSession\n    participant Daemon as Local Daemon\n    UI->>Vault: Seal MNB1/MNW1\n    UI->>Vault: Zeroize Keys\n    UI-->>Daemon: Submit Ciphertext",
        ),
        (
            "state",
            "stateDiagram-v2\n    [*] --> Locked\n    Locked --> Unlocked: Passphrase\n    Unlocked --> Sealing: HideWindow\n    Sealing --> Locked: ZeroizeDone",
        ),
    ];

    let mut mermaid_rows = Vec::new();
    for (name, src) in diagrams {
        let mut svg_times = Vec::with_capacity(samples);
        let mut raster_times = Vec::with_capacity(samples);
        let mut last_svg_bytes = 0usize;
        let mut last_dims = (0u32, 0u32);

        for _ in 0..samples {
            let t0 = Instant::now();
            let svg = render_mermaid_svg(src).expect("stage A mermaid sample must render");
            svg_times.push(t0.elapsed().as_secs_f64() * 1000.0);
            last_svg_bytes = svg.len();

            let t1 = Instant::now();
            let rendered =
                rasterize_svg_to_render_image(&svg, 1024).expect("svg rasterization must succeed");
            raster_times.push(t1.elapsed().as_secs_f64() * 1000.0);
            last_dims = (rendered.width_px, rendered.height_px);
        }

        svg_times.sort_by(f64::total_cmp);
        raster_times.sort_by(f64::total_cmp);
        mermaid_rows.push(MermaidBenchRow {
            name,
            samples,
            svg_p50_ms: percentile_ms(&svg_times, 0.50),
            raster_p50_ms: percentile_ms(&raster_times, 0.50),
            svg_bytes: last_svg_bytes,
            width_px: last_dims.0,
            height_px: last_dims.1,
        });
    }

    let uri_cases = [
        ("https://example.invalid/a.png", true),
        ("http://example.invalid/a.jpg", true),
        ("//cdn.example.invalid/a.webp", true),
        ("file:///etc/passwd", true),
        ("data:image/svg+xml,<svg/>", true),
        ("data:image/png;base64,iVBORw0KGgo=", false),
    ];
    let mut blocked_uri_checks_passed = 0;
    for (uri, expected_blocked) in uri_cases {
        if is_blocked_image_uri(uri) == expected_blocked {
            blocked_uri_checks_passed += 1;
        }
    }

    StageABenchReport {
        platform: format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH),
        commit: git_short_rev(),
        rss_kib: current_rss_kib(),
        corpus_rows,
        mermaid_rows,
        blocked_uri_checks_passed,
    }
}

pub fn print_report(report: &StageABenchReport) {
    println!("=== s-gpui-1-workbench Stage A Headless Probe ===");
    println!("platform : {}", report.platform);
    println!("commit   : {}", report.commit);
    if let Some(rss) = report.rss_kib {
        println!("rss      : {:.2} MiB ({rss} KiB)", rss as f64 / 1024.0);
    }
    println!(
        "sec06_uri: {}/6 checks passed",
        report.blocked_uri_checks_passed
    );
    println!();
    println!("-- Corpora (generate + virtual height estimation @ 1080px) --");
    for row in &report.corpus_rows {
        println!(
            "  {:8} | blocks={:4} | bytes={:8} | gen={:6.2} ms | est_layout={:6.3} ms",
            row.name, row.blocks, row.total_bytes, row.generate_ms, row.estimate_layout_ms
        );
    }
    println!();
    println!("-- Offline Mermaid (oxmaid SVG + resvg BGRA raster) --");
    for row in &report.mermaid_rows {
        println!(
            "  {:10} | n={} | svg_p50={:6.2} ms | raster_p50={:6.2} ms | svg={} B | {}x{} px",
            row.name,
            row.samples,
            row.svg_p50_ms,
            row.raster_p50_ms,
            row.svg_bytes,
            row.width_px,
            row.height_px
        );
    }
}
