use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    // Compile the schemas in Rust so building the library or CLI does not
    // depend on a host installation of protoc.
    println!("cargo:rerun-if-changed=protos");
    let descriptors = protox::compile(
        [
            "protos/entry.proto",
            "protos/footer.proto",
            "protos/header.proto",
            "protos/metadata.proto",
            "protos/timestamp.proto",
        ],
        ["protos"],
    )?;
    prost_build::compile_fds(descriptors)?;
    Ok(())
}
