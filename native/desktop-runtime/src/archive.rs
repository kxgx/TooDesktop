use std::{fs, path::PathBuf};

pub fn extract_7z(source: PathBuf, destination: PathBuf) -> Result<(), String> {
    if !source.is_file() { return Err("archive_source_missing".into()); }
    if destination.exists() && !destination.is_dir() { return Err("archive_destination_invalid".into()); }
    fs::create_dir_all(&destination).map_err(|error| format!("archive_destination_unavailable:{error}"))?;
    sevenz_rust2::decompress_file(&source, &destination).map_err(|error| format!("archive_extract_failed:{error}"))
}
