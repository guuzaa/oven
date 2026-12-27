use mxc_sdk::v1::{ContainerRequest, FilesystemPolicy};
use std::path::Path;

// Disposable CI layout only. Use MXC's Process selection and default network deny.
pub fn request(work: &Path, script: &str) -> ContainerRequest {
    let path = |p: &Path| p.to_str().unwrap().to_owned();
    ContainerRequest {
        working_directory: Some(path(work)),
        filesystem: Some(FilesystemPolicy {
            readwrite_paths: vec![path(work)],
            readonly_paths: vec![path(&work.join(".git"))],
            denied_paths: vec![path(&work.join(".env"))],
            ..Default::default()
        }),
        timeout_ms: Some(15_000),
        ..ContainerRequest::new(script)
    }
}
