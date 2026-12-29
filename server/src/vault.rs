//! I file del server: dati cifrati da una parte, chiavi dall'altra, così la copia di una sola delle
//! due cartelle non basta a leggere le password.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use ims_remote_book::storage;

use crate::model::Data;

const LOG_MAX: u64 = 10 * 1024 * 1024;

pub struct Vault {
    data: PathBuf,
    cipher: Aes256Gcm,
    /// Tenuto aperto e bloccato: due server sugli stessi dati si cancellerebbero le modifiche.
    _lock: fs::File,
}

/// Una cartella leggibile solo da chi avvia il server.
pub fn private_dir(dir: &Path) -> Result<(), String> {
    let fail = |e| format!("{}: {e}", dir.display());
    fs::create_dir_all(dir).map_err(fail)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(fail)?;
    }
    Ok(())
}

/// Un file nuovo, mai sopra uno che c'è già.
pub fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all())).map_err(|e| format!("{}: {e}", path.display()))
}

impl Vault {
    /// `None` al posto dei dati la prima volta.
    pub fn open(data: &Path, keys: &Path) -> Result<(Vault, Option<Data>), String> {
        private_dir(data)?;
        private_dir(keys)?;
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(data.join("blocco")).map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|_| "Il server è già in esecuzione su questi dati: fermalo prima")?;
        let (file, key_file) = (data.join("archivio.dat"), keys.join("archivio.key"));
        if !key_file.exists() {
            if file.exists() {
                return Err(format!("Manca la chiave {}: senza, i dati non si possono leggere. Rimettila da una copia", key_file.display()));
            }
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).map_err(|e| e.to_string())?;
            write_new(&key_file, &STANDARD.encode(key))?;
        }
        let key = fs::read_to_string(&key_file).map_err(|e| format!("{}: {e}", key_file.display()))?;
        let key = STANDARD.decode(key.trim()).ok().filter(|k| k.len() == 32).ok_or("La chiave dell'archivio è rovinata")?;
        let vault = Vault { data: data.to_owned(), cipher: Aes256Gcm::new_from_slice(&key).unwrap(), _lock: lock };
        if !file.exists() {
            return Ok((vault, None));
        }
        let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let bytes = STANDARD.decode(text.trim()).ok().filter(|b| b.len() > 12).ok_or("L'archivio è rovinato")?;
        let plain = vault.cipher.decrypt(Nonce::from_slice(&bytes[..12]), &bytes[12..]).map_err(|_| "L'archivio è rovinato o la chiave non è la sua")?;
        Ok((vault, Some(serde_json::from_slice(&plain).map_err(|e| format!("Archivio non riconosciuto: {e}"))?)))
    }

    pub fn save(&self, data: &Data) -> Result<(), String> {
        let mut out = vec![0u8; 12];
        getrandom::fill(&mut out).map_err(|e| e.to_string())?;
        let plain = serde_json::to_vec(data).map_err(|e| e.to_string())?;
        let secret = self.cipher.encrypt(Nonce::from_slice(&out), plain.as_slice()).map_err(|_| "Cifratura non riuscita")?;
        out.extend(secret);
        storage::save(&self.data.join("archivio.dat"), &STANDARD.encode(out)).map_err(|e| format!("Il server non riesce a salvare: {e}"))
    }

    fn log_path(&self) -> PathBuf {
        self.data.join("registro.jsonl")
    }

    /// Una riga del registro: chi, da dove, che cosa. Mai una password.
    pub fn log(&self, time: u64, who: &str, from: &str, what: &str) -> Result<(), String> {
        let path = self.log_path();
        if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
            let _ = fs::rename(&path, self.data.join(format!("registro-{time}.jsonl")));
        }
        let line = serde_json::json!({ "quando": time, "chi": who, "da": from, "cosa": what }).to_string() + "\n";
        let write = fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| f.write_all(line.as_bytes()));
        write.map_err(|e| format!("Il server non riesce a scrivere il registro: {e}"))
    }

    /// Le ultime righe, dalla più recente.
    pub fn read_log(&self, max: usize) -> Vec<serde_json::Value> {
        let text = fs::read_to_string(self.log_path()).unwrap_or_default();
        text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).take(max).collect()
    }
}
