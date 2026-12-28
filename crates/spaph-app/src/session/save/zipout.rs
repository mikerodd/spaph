//! Zipping a saved session directory into a single file.

use super::*;

pub fn zip_directory(dir: &Path, out: &Path) -> AppResult<()> {
    let root_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("session");
    zip_directory_as(dir, out, root_name)
}

pub(super) fn zip_directory_as(dir: &Path, out: &Path, root_name: &str) -> AppResult<()> {
    use std::fs::{self, File};
    use std::io::{Read, Write};

    use zip::CompressionMethod;
    use zip::ZipWriter;
    use zip::write::FileOptions;

    let file = File::create(out).map_err(|e| AppError::internal(e.to_string()))?;
    let mut zw = ZipWriter::new(file);
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);

    zw.add_directory(format!("{}/", root_name), options)
        .map_err(|e| AppError::internal(e.to_string()))?;

    fn add_dir(
        zw: &mut ZipWriter<File>,
        base: &Path,
        prefix: &str,
        options: zip::write::FileOptions<()>,
    ) -> AppResult<()> {
        for entry in fs::read_dir(base).map_err(|e| AppError::internal(e.to_string()))? {
            let entry = entry.map_err(|e| AppError::internal(e.to_string()))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let zip_path = format!("{}{}", prefix, name);
            if path.is_dir() {
                zw.add_directory(format!("{}/", zip_path), options)
                    .map_err(|e| AppError::internal(e.to_string()))?;
                add_dir(zw, &path, &format!("{}/", zip_path), options)?;
            } else {
                let mut f = File::open(&path).map_err(|e| AppError::internal(e.to_string()))?;
                let mut buf = Vec::new();
                f.read_to_end(&mut buf)
                    .map_err(|e| AppError::internal(e.to_string()))?;
                zw.start_file(zip_path, options)
                    .map_err(|e| AppError::internal(e.to_string()))?;
                zw.write_all(&buf)
                    .map_err(|e| AppError::internal(e.to_string()))?;
            }
        }
        Ok(())
    }

    add_dir(&mut zw, dir, &format!("{}/", root_name), options)?;

    zw.finish().map_err(|e| AppError::internal(e.to_string()))?;
    Ok(())
}
