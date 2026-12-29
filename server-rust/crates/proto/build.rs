//! Generates the Rust types from the shared `.proto` files, without needing `protoc` (protox is a pure Rust
//! protobuf compiler), so the build is the same on the host and in Docker.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let protos_dir = std::env::var("WA_PROTOS_DIR").unwrap_or_else(|_| "../../../messages/protos".to_owned());
    println!("cargo:rerun-if-env-changed=WA_PROTOS_DIR");
    println!("cargo:rerun-if-changed={protos_dir}");

    println!("cargo:rerun-if-changed=private/replica.proto");
    println!("cargo:rerun-if-changed=private/spaces.proto");
    let mut descriptors = protox::compile(
        ["services.proto", "room-api.proto", "replica.proto", "spaces.proto"],
        [protos_dir.as_str(), "private"],
    )?;
    // Keep the upstream RPC name and wire types without advertising the rest of the split back.
    for file in &mut descriptors.file {
        if file.name() == "services.proto" {
            file.service.retain(|service| service.name() == "RoomManager");
            for service in &mut file.service {
                service.method.retain(|method| {
                    matches!(
                        method.name(),
                        "getWorldUsers"
                            | "ban"
                            | "getRooms"
                            | "sendAdminMessageToRoom"
                            | "sendWorldFullWarningToRoom"
                            | "sendRefreshRoomPrompt"
                            | "dispatchGlobalEvent"
                            | "dispatchExternalModuleMessage"
                    )
                });
            }
        }
    }
    let mut config = prost_build::Config::new();
    // Binary fields stay reference-counted: an uploaded file is fanned out without copies.
    config.bytes(["."]);
    tonic_prost_build::configure().compile_fds_with_config(descriptors, config)?;
    Ok(())
}
