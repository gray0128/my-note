use std::path::PathBuf;

use gpui_kit::{AppContext, Bounds, TaskExt, WindowBounds, WindowOptions, px, size};
use s_gpui_1_workbench::bench::{print_report, run_headless_bench};
use s_gpui_1_workbench::corpus::CorpusKind;
use s_gpui_1_workbench::daemon_workbench::DaemonWorkbenchView;
use s_gpui_1_workbench::platform_shell::DesktopPlatformPolicy;
#[cfg(unix)]
use s_gpui_1_workbench::platform_shell::SingleInstanceActivator;
use s_gpui_1_workbench::workbench::WorkbenchView;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let mut run_bench = false;
    let mut bench_samples = 7usize;
    let mut initial_corpus = CorpusKind::MixedWrap;
    let mut daemon_dir: Option<PathBuf> = None;
    let mut activate_existing = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bench" => run_bench = true,
            "--activate" => activate_existing = true,
            "--samples" if i + 1 < args.len() => {
                i += 1;
                bench_samples = args[i].parse().unwrap_or(7);
            }
            "--corpus" if i + 1 < args.len() => {
                i += 1;
                if let Some(kind) = CorpusKind::parse_cli(&args[i]) {
                    initial_corpus = kind;
                } else {
                    eprintln!(
                        "未知语料 `{}`，可选：empty | 1000 | 1mib | mixed",
                        args[i]
                    );
                    std::process::exit(2);
                }
            }
            "--daemon-dir" | "--data-dir" if i + 1 < args.len() => {
                i += 1;
                daemon_dir = Some(PathBuf::from(&args[i]));
            }
            "--help" | "-h" => {
                println!(
                    "s-gpui-1-workbench — my-note GPUI 全工作台（阶段 A–D）\n\
                     用法:\n\
                       s-gpui-1-workbench [--corpus empty|1000|1mib|mixed]\n\
                       s-gpui-1-workbench --daemon-dir <MYNOTE_DATA_DIR> [--activate]\n\
                       s-gpui-1-workbench --bench [--samples N]"
                );
                return;
            }
            other => {
                eprintln!("未知参数：{other}（使用 --help 查看帮助）");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    if activate_existing {
        #[cfg(unix)]
        if let Some(dir) = &daemon_dir {
            if let Ok(true) = SingleInstanceActivator::try_activate_existing(dir) {
                return;
            }
        }
    }

    let _policy = DesktopPlatformPolicy::detect_current();

    if run_bench {
        let report = run_headless_bench(bench_samples);
        print_report(&report);
        return;
    }

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(1160.0), px(780.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            if let Some(dir) = daemon_dir.clone() {
                gpui_kit::open_window(options, cx, move |window, cx| {
                    cx.new(|cx| DaemonWorkbenchView::new(dir, window, cx))
                })
                .detach_and_log_err(cx);
            } else {
                gpui_kit::open_window(options, cx, move |window, cx| {
                    cx.new(|cx| WorkbenchView::with_default_pool(initial_corpus, window, cx))
                })
                .detach_and_log_err(cx);
            }
        });
}
