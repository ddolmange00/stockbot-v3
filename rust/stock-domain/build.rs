use std::io::Result;

fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=proto/stock_ipc.v1.proto");
    prost_build::compile_protos(&["proto/stock_ipc.v1.proto"], &["proto"])
}
