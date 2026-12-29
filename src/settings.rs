//! Impostazioni in `%APPDATA%\imsRemoteBook\impostazioni.txt`, una `chiave=valore` per riga.

use std::path::{Path, PathBuf};

use ims_remote_book::plan::CheckMode;

pub struct Settings {
    pub book: Option<PathBuf>,
    pub putty: Option<PathBuf>,
    pub winscp: Option<PathBuf>,
    pub rustdesk: Option<PathBuf>,
    /// Controllo di raggiungibilità; ogni quanti minuti ripetere quello automatico (0: solo all'avvio).
    pub check: CheckMode,
    pub check_every: u32,
    /// true: apre un file .rdp con le opzioni della connessione, invece di `mstsc /v:`.
    pub rdp_file: bool,
    /// Barra laterale: nascosta, a destra, larghezza e altezza della configurazione (a 96 dpi).
    /// Il server condiviso: `nome` o `nome:porta`, vuoto se non si usa.
    pub shared_host: String,
    pub shared_user: String,
    /// Impronta del certificato accettata.
    pub shared_cert: String,
    /// Password protetta da Windows per questo utente, vuota se non va ricordata.
    pub shared_password: String,
    pub bar_hidden: bool,
    pub bar_right: bool,
    pub bar_width: i32,
    pub config_height: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { book: None, putty: None, winscp: None, rustdesk: None, check: CheckMode::Auto, check_every: 0, rdp_file: false, shared_host: String::new(), shared_user: String::new(), shared_cert: String::new(), shared_password: String::new(), bar_hidden: false, bar_right: false, bar_width: 370, config_height: 330 }
    }
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn exe_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_owned())
}

fn first_file(list: impl IntoIterator<Item = Option<PathBuf>>) -> Option<PathBuf> {
    list.into_iter().flatten().find(|p| p.is_file())
}

fn path() -> Option<PathBuf> {
    Some(env_dir("APPDATA")?.join("imsRemoteBook").join("impostazioni.txt"))
}

/// Le impostazioni di quando il programma si chiamava Rubrica (fino alla 0.4.4).
fn old_path() -> Option<PathBuf> {
    Some(env_dir("APPDATA")?.join("Rubrica").join("impostazioni.txt"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        let text = [path(), old_path()].into_iter().flatten().find_map(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "file" => s.book = Some(v.into()),
                "putty" => s.putty = Some(v.into()),
                "winscp" => s.winscp = Some(v.into()),
                "rustdesk" => s.rustdesk = Some(v.into()),
                "controlla_server" => s.check = CheckMode::parse(v).unwrap_or(if v == "false" { CheckMode::Off } else { CheckMode::Auto }),
                "controlla_minuti" => s.check_every = v.parse().unwrap_or(0),
                "condiviso_server" => s.shared_host = v.into(),
                "condiviso_utente" => s.shared_user = v.into(),
                "condiviso_certificato" => s.shared_cert = v.into(),
                "condiviso_password" => s.shared_password = v.into(),
                "rdp_file" => s.rdp_file = v == "true",
                "barra_nascosta" => s.bar_hidden = v == "true",
                "barra_a_destra" => s.bar_right = v == "true",
                "barra_larghezza" => s.bar_width = v.parse().unwrap_or(s.bar_width).clamp(0, 10_000),
                "configurazione_altezza" => s.config_height = v.parse().unwrap_or(s.config_height).clamp(0, 10_000),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = path() else { return Ok(()) };
        let show = |p: &Option<PathBuf>| p.as_deref().map_or(String::new(), |p| p.display().to_string());
        let mut text = format!(
            "controlla_server={}\ncontrolla_minuti={}\nrdp_file={}\nbarra_nascosta={}\nbarra_a_destra={}\nbarra_larghezza={}\nconfigurazione_altezza={}\n",
            self.check.key(), self.check_every, self.rdp_file, self.bar_hidden, self.bar_right, self.bar_width, self.config_height
        );
        for (k, p) in [("file", &self.book), ("putty", &self.putty), ("winscp", &self.winscp), ("rustdesk", &self.rustdesk)] {
            if p.is_some() {
                text += &format!("{k}={}\n", show(p));
            }
        }
        if !self.shared_host.is_empty() {
            text += &format!(
                "condiviso_server={}\ncondiviso_utente={}\ncondiviso_certificato={}\ncondiviso_password={}\n",
                self.shared_host, self.shared_user, self.shared_cert, self.shared_password
            );
        }
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(path, text)
    }

    /// Ultimo file usato, oppure `confCons.xml` accanto al programma o di mRemoteNG.
    pub fn find_book(&self) -> Option<PathBuf> {
        first_file([
            self.book.clone(),
            exe_dir().map(|d| d.join("confCons.xml")),
            env_dir("APPDATA").map(|d| d.join("mRemoteNG").join("confCons.xml")),
        ])
    }

    pub fn find_winscp(&self) -> Option<PathBuf> {
        let in_dir = |var: &str, n: &str| env_dir(var).map(|d| d.join(n));
        first_file([
            self.winscp.clone(),
            exe_dir().map(|d| d.join("WinSCP.exe")),
            in_dir("ProgramFiles(x86)", "WinSCP\\WinSCP.exe"),
            in_dir("ProgramFiles", "WinSCP\\WinSCP.exe"),
            in_dir("LOCALAPPDATA", "Programs\\WinSCP\\WinSCP.exe"),
        ])
    }

    pub fn find_rustdesk(&self) -> Option<PathBuf> {
        let in_dir = |var: &str| env_dir(var).map(|d| d.join("RustDesk\\rustdesk.exe"));
        // L'ultima è dove si estrae la versione portatile.
        first_file([
            self.rustdesk.clone(),
            exe_dir().map(|d| d.join("rustdesk.exe")),
            in_dir("ProgramFiles"),
            in_dir("ProgramFiles(x86)"),
            in_dir("LOCALAPPDATA"),
        ])
    }

    pub fn find_putty(&self) -> Option<PathBuf> {
        let near = |n: &str| exe_dir().map(|d| d.join(n));
        let in_dir = |var: &str, n: &str| env_dir(var).map(|d| d.join(n));
        // PuTTYNG prima: è la variante fatta per stare dentro un'altra finestra.
        first_file([
            self.putty.clone(),
            near("PuTTYNG.exe"),
            near("putty.exe"),
            in_dir("ProgramFiles", "mRemoteNG\\PuTTYNG.exe"),
            in_dir("ProgramFiles(x86)", "mRemoteNG\\PuTTYNG.exe"),
            in_dir("ProgramFiles", "PuTTY\\putty.exe"),
            in_dir("ProgramFiles(x86)", "PuTTY\\putty.exe"),
            in_dir("LOCALAPPDATA", "Programs\\PuTTY\\putty.exe"),
        ])
        .or_else(|| {
            let dirs = std::env::var_os("PATH")?;
            let found = std::env::split_paths(&dirs).map(|d| d.join("putty.exe")).find(|p| p.is_file());
            found
        })
    }
}

/// Cosa sa fare l'eseguibile di PuTTY indicato.
pub struct PuttyCaps {
    /// Dalla 0.77: riceve la password da un file o una pipe.
    pub pwfile: bool,
    /// PuTTYNG: nasce già dentro la finestra indicata.
    pub embed: bool,
}

pub fn putty_caps(putty: &Path) -> std::io::Result<PuttyCaps> {
    let data = std::fs::read(putty)?;
    let has = |needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
    Ok(PuttyCaps { pwfile: has(b"-pwfile"), embed: has(b"-hwndparent") })
}
