#[path = "../boot_1a.rs"]
mod boot_1a;

fn main() -> std::process::ExitCode {
    boot_1a::main_for(boot_1a::ServiceKind::Runtime)
}
