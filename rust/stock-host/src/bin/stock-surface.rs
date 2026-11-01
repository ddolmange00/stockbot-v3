//! `stock-surface <state-directory> --deployment …` — the supervised read-model
//! service (`local.rs::surface`), unchanged.
//! `stock-surface serve --repo-root <repo> …` — the standalone §14 HTTP/WS
//! server over the read-only legacy importer (`stock_host::surface_http`).
//! `serve` without `--repo-root` stays on the supervised path.
//! `stock-surface desk-collect --observe-dir <dir> --state-dir <dir> …` — one run of the desk's
//! network market axes into `desk_sections.sqlite` (`stock_host::desk_collect`).
//! `stock-surface owner-requests --observe-dir <dir> --state-dir <dir> …` — one settlement of the
//! owner-request ledger (`stock_host::desk_collect::owner_requests`).
//! `stock-surface kr-company-news --data-root <data> --producer-env-file <env> …` — one daily pass
//! of the KR coverage's Naver news searches into analysis `company_news.v1`
//! (`stock_host::desk_collect::kr_company_news`).
//! `stock-surface interest-symbols --repo-root <repo> --runtime-state <dir> --shadow-config <file>
//! --market KR|US --out <file>` — the runner's interest in one market as a symbols file
//! (`stock_host::surface_http::interest`).
//! `stock-surface report-worker --repo-root <repo> [--once]` — the company-report worker
//! (`stock_host::report::worker`, plan/impl/COMPANY-REPORT.md), a process apart from the keyless
//! desk. `stock-surface report-bundle --repo-root <repo> --market KR|US --symbol S` prints one
//! instrument's public-data bundle (diagnosis).
//! `stock-surface ai-select --repo-root <repo> --market KR|US --runtime-state <dir> --shadow-config
//! <file>` — one run of the AI final selection of a market's next session
//! (`stock_host::report::select`, plan/impl/DESK-1101-RUN.md P1-4·P1-5; `--dry-run` calls nothing).
//! `stock-surface desk-prepare --repo-root <repo> --market KR|US --runtime-state <dir> --shadow-config
//! <file>` — one premarket pass of the instrument page's prepared answers
//! (`stock_host::surface_http::prepared`, FIX-1025 E12).
/// The system allocator, counted for the desk's once-a-minute `OPEN_CENSUS` (DESK-1101-RUN P3-3:
/// how much of the desk's private bytes is live allocations). This binary only — the runner's
/// allocator is untouched.
#[global_allocator]
static HEAP: stock_host::open_census::CountingAlloc = stock_host::open_census::CountingAlloc;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("desk-collect") => {
            return stock_host::desk_collect::cli::main(args.into_iter().skip(1));
        }
        Some("kr-company-news") => {
            return stock_host::desk_collect::kr_company_news::main(args.into_iter().skip(1));
        }
        Some("interest-symbols") => {
            return stock_host::surface_http::interest::main(args.into_iter().skip(1));
        }
        Some("owner-requests") => {
            return stock_host::desk_collect::owner_requests::main(args.into_iter().skip(1));
        }
        Some("report-worker") => return stock_host::report::worker::main(args.into_iter().skip(1)),
        Some("report-bundle") => return stock_host::report::bundle::main(args.into_iter().skip(1)),
        Some("ai-select") => return stock_host::report::select::main(args.into_iter().skip(1)),
        // The desk's premarket answers (FIX-1025 E12, `surface_http::prepared`).
        Some("desk-prepare") => {
            return stock_host::surface_http::prepared::main(args.into_iter().skip(1));
        }
        _ => {}
    }
    if stock_host::surface_http::is_serve_invocation(&args) {
        return stock_host::surface_http::serve_main(args.into_iter().skip(1));
    }
    stock_host::local::main_for(stock_runtime::lifecycle::ServiceKind::Surface)
}
