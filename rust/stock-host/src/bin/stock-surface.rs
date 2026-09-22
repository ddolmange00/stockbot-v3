fn main() -> std::process::ExitCode {
    stock_host::local::main_for(stock_runtime::lifecycle::ServiceKind::Surface)
}
