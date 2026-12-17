fn main() -> Result<(), Box<dyn std::error::Error>> {
    let protoc_path = protoc_bin_vendored::protoc_bin_path()?;
    // SAFETY: build.rs is single-threaded before cargo spawns rustc.
    unsafe {
        std::env::set_var("PROTOC", protoc_path);
    }

    tonic_prost_build::configure()
        .build_server(true)
        .build_client(true)
        .compile_protos(
            &[
                "proto/veriledger/v1/ledger.proto",
                "proto/veriledger/v1/veriledger.proto",
            ],
            &["proto"],
        )?;

    println!("cargo:rerun-if-changed=proto/veriledger/v1/ledger.proto");
    println!("cargo:rerun-if-changed=proto/veriledger/v1/veriledger.proto");
    Ok(())
}
