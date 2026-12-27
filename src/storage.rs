//! Salvataggio sicuro: copia del file precedente, poi sostituzione in un colpo solo.

use std::{
    fs,
    io::{Result, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// Copie di sicurezza conservate accanto al file.
pub const KEEP: usize = 20;

pub fn save(path: &Path, text: &str) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let prefix = format!("{name}.imsRemoteBook-");
    if path.exists() {
        // Millisecondi a larghezza fissa: l'ordine alfabetico è anche quello temporale.
        let mut stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let mut copy = dir.join(format!("{prefix}{stamp:014}.bak"));
        while copy.exists() {
            stamp += 1;
            copy = dir.join(format!("{prefix}{stamp:014}.bak"));
        }
        fs::copy(path, copy)?;
    }
    let tmp = dir.join(format!("{name}.imsRemoteBook-tmp"));
    let written = fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    if let Err(e) = written.and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    let mut copies: Vec<_> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&prefix) && n.ends_with(".bak"))
        .collect();
    copies.sort();
    for old in copies.iter().rev().skip(KEEP) {
        let _ = fs::remove_file(dir.join(old));
    }
    Ok(())
}
