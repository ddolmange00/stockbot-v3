//! `stock-surface <state-directory> --deployment …` — the supervised read-model
//! service (`local.rs::surface`), unchanged.
//! `stock-surface serve --repo-root <repo> …` — the standalone §14 HTTP/WS
//! server over the read-only legacy importer (`stock_host::surface_http`).
//! `serve` without `--repo-root` stays on the supervised path.
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if stock_host::surface_http::is_serve_invocation(&args) {
        return stock_host::surface_http::serve_main(args.into_iter().skip(1));
    }
    stock_host::local::main_for(stock_runtime::lifecycle::ServiceKind::Surface)
}
