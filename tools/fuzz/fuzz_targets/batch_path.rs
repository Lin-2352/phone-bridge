//! A batch's folder, as the other device sends it: relative, short, and never climbing out of the save folder.
#![no_main]
use std::path::Component;

use libfuzzer_sys::fuzz_target;
use pb_transport::files::{batch_path, MAX_FOLDER_DEPTH};

fuzz_target!(|folder: &str| {
    let path = batch_path(folder);
    assert!(path.components().count() <= MAX_FOLDER_DEPTH, "{path:?}");
    assert!(
        path.components().all(|c| matches!(c, Component::Normal(_))),
        "{path:?}"
    );
    assert!(!path.to_string_lossy().contains(['{', '}']), "{path:?}");
});
