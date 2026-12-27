//! Le poche API di Windows che servono: credenziali, DPAPI, pipe, dischi, browser.

use std::{
    ffi::OsStr,
    io::{Error, Result},
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, Credentials::*, Cryptography::*, GetTokenInformation, TokenElevation, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY},
    Storage::FileSystem::*,
    System::{DataExchange::*, Memory::*, Pipes::*, Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION}},
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, SW_SHOWNORMAL}},
};

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn check(ok: i32) -> Result<()> {
    if ok == 0 { Err(Error::last_os_error()) } else { Ok(()) }
}

// ---- Gestione credenziali ---------------------------------------------------------------

#[derive(PartialEq)]
pub struct SavedCredential {
    user: Vec<u16>,
    comment: Vec<u16>,
    blob: Vec<u8>,
    persist: u32,
}

unsafe fn copy_wide(p: *const u16) -> Vec<u16> {
    if p.is_null() {
        return vec![0];
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    std::slice::from_raw_parts(p, n + 1).to_vec()
}

pub fn read_credential(target: &str) -> Option<SavedCredential> {
    let target = wide(target);
    let mut p: *mut CREDENTIALW = null_mut();
    // SAFETY: `target` termina con zero; il risultato è copiato prima di CredFree.
    unsafe {
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) == 0 {
            return None;
        }
        let c = &*p;
        let blob = if c.CredentialBlobSize == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
        };
        let saved = SavedCredential {
            user: copy_wide(c.UserName),
            comment: copy_wide(c.Comment),
            blob,
            persist: c.Persist,
        };
        CredFree(p as _);
        Some(saved)
    }
}

pub fn write_credential(target: &str, c: &SavedCredential) -> Result<()> {
    let mut target = wide(target);
    // SAFETY: tutti i puntatori restano validi per la durata della chiamata.
    unsafe {
        let mut cred: CREDENTIALW = std::mem::zeroed();
        cred.Type = CRED_TYPE_GENERIC;
        cred.TargetName = target.as_mut_ptr();
        cred.Comment = c.comment.as_ptr() as _;
        cred.UserName = c.user.as_ptr() as _;
        cred.CredentialBlob = c.blob.as_ptr() as _;
        cred.CredentialBlobSize = c.blob.len() as u32;
        cred.Persist = c.persist;
        check(CredWriteW(&cred, 0))
    }
}

/// Credenziale valida solo fino alla disconnessione da Windows.
pub fn session_credential(user: &str, password: &str) -> SavedCredential {
    SavedCredential {
        user: wide(user),
        comment: wide("imsRemoteBook"),
        blob: password.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        persist: CRED_PERSIST_SESSION,
    }
}

pub fn delete_credential(target: &str) {
    let target = wide(target);
    // SAFETY: stringa terminata da zero.
    unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
}

// ---- DPAPI --------------------------------------------------------------------------------

/// Password nel formato dei file .rdp (`password 51:b:`): UTF-16 protetto con DPAPI, in hex.
pub fn protect_for_rdp(password: &str) -> Result<String> {
    let mut data: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_mut_ptr() };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: `out` è allocato da Windows e liberato qui dopo la copia.
    unsafe {
        check(CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out))?;
        let hex = std::slice::from_raw_parts(out.pbData, out.cbData as usize)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        LocalFree(out.pbData as _);
        Ok(hex)
    }
}

// ---- Pipe per la password di PuTTY ----------------------------------------------------------

pub struct SecretPipe {
    pub path: String,
    handle: HANDLE,
}

// SAFETY: un HANDLE si può usare da qualsiasi thread; qui ha un solo proprietario.
unsafe impl Send for SecretPipe {}

impl Drop for SecretPipe {
    fn drop(&mut self) {
        // SAFETY: handle creato in `new` e chiuso una sola volta.
        unsafe { CloseHandle(self.handle) };
    }
}

pub fn random_name() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("generatore casuale di sistema");
    b.iter().map(|b| format!("{b:02x}")).collect()
}

impl SecretPipe {
    /// Pipe locale con nome casuale, accessibile solo all'utente proprietario.
    pub fn new() -> Result<Self> {
        let path = format!("\\\\.\\pipe\\imsRemoteBook-{}", random_name());
        let sddl = wide("D:P(A;;GA;;;OW)");
        // SAFETY: il descrittore vive fino a LocalFree, dopo la creazione della pipe.
        unsafe {
            let mut sd = null_mut();
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()))?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let handle = CreateNamedPipeW(
                wide(&path).as_ptr(),
                PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                0,
                0,
                &sa,
            );
            let err = Error::last_os_error();
            LocalFree(sd as _);
            if handle == INVALID_HANDLE_VALUE {
                return Err(err);
            }
            Ok(Self { path, handle })
        }
    }

    /// Consegna la password al solo processo `pid`, poi chiude la pipe.
    pub fn serve(self, password: &str, pid: u32, timeout: Duration) -> Result<()> {
        let end = Instant::now() + timeout;
        // SAFETY: handle valido fino al Drop; i buffer superano le chiamate.
        unsafe {
            while ConnectNamedPipe(self.handle, null_mut()) == 0 {
                match GetLastError() {
                    ERROR_PIPE_CONNECTED => break,
                    ERROR_PIPE_LISTENING if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
                    e => return Err(Error::from_raw_os_error(e as i32)),
                }
            }
            let mut client = 0;
            check(GetNamedPipeClientProcessId(self.handle, &mut client))?;
            if client != pid {
                return Err(Error::other("la pipe è stata aperta da un altro processo"));
            }
            let line = format!("{password}\n");
            let mut written = 0;
            check(WriteFile(self.handle, line.as_ptr(), line.len() as u32, &mut written, null_mut()))?;
            check(FlushFileBuffers(self.handle))
        }
    }
}

// ---- Varie ----------------------------------------------------------------------------------

/// Dischi fissi nel formato di mstsc, es. `C:\;D:\;`.
pub fn local_drives() -> String {
    // SAFETY: funzioni senza requisiti; la stringa passata termina con zero.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|n| mask & (1 << n) != 0)
        .map(|n| format!("{}:\\", (b'A' + n) as char))
        .filter(|d| unsafe { GetDriveTypeW(wide(d).as_ptr()) } == 3) // DRIVE_FIXED
        .map(|d| d + ";")
        .collect()
}

pub fn open_url(url: &str) -> Result<()> {
    let (verb, url) = (wide("open"), wide(url));
    // SAFETY: stringhe terminate da zero.
    let r = unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), url.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    if r as usize > 32 { Ok(()) } else { Err(Error::other("impossibile aprire il browser")) }
}

/// Mette un testo negli appunti; se è un segreto, chiede a Windows di non tenerlo in cronologia.
pub fn set_clipboard(owner: HWND, text: &str, secret: bool) -> Result<()> {
    let text = wide(text);
    // SAFETY: la memoria globale passa a Windows solo se SetClipboardData riesce.
    unsafe {
        check(OpenClipboard(owner))?;
        EmptyClipboard();
        let bytes = text.len() * 2;
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        let mut ok = false;
        if !mem.is_null() {
            let p = GlobalLock(mem);
            std::ptr::copy_nonoverlapping(text.as_ptr() as *const u8, p as *mut u8, bytes);
            GlobalUnlock(mem);
            ok = !SetClipboardData(13, mem).is_null(); // CF_UNICODETEXT
            if !ok {
                GlobalFree(mem);
            }
        }
        if secret && ok {
            for name in ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
                let flag = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
                if !flag.is_null() && SetClipboardData(RegisterClipboardFormatW(wide(name).as_ptr()), flag).is_null() {
                    GlobalFree(flag);
                }
            }
        }
        CloseClipboard();
        if ok { Ok(()) } else { Err(Error::other("appunti non disponibili")) }
    }
}

/// Se il processo ha i privilegi di amministratore. Se Windows non lascia nemmeno guardare, li ha.
fn is_elevated(pid: u32) -> bool {
    // SAFETY: handle locali, chiusi qui; `info` ha la dimensione dichiarata.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut token = null_mut();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token) != 0;
        let denied = !opened && GetLastError() == ERROR_ACCESS_DENIED;
        CloseHandle(process);
        if !opened {
            return denied;
        }
        let (mut info, mut size) = (TOKEN_ELEVATION { TokenIsElevated: 0 }, 0);
        let ok = GetTokenInformation(token, TokenElevation, &mut info as *mut _ as _, size_of::<TOKEN_ELEVATION>() as u32, &mut size);
        CloseHandle(token);
        ok != 0 && info.TokenIsElevated != 0
    }
}

/// `None` se RustDesk non è aperto; altrimenti se è irraggiungibile, perché ha privilegi che noi
/// non abbiamo: Windows scarta in silenzio i messaggi verso un programma più privilegiato.
pub fn rustdesk_window() -> Option<bool> {
    // La stessa finestra che cerca RustDesk per passare il comando a quello già aperto.
    // SAFETY: stringhe vive per la durata della chiamata.
    let pid = unsafe {
        let h = FindWindowW(wide("FLUTTER_RUNNER_WIN32_WINDOW").as_ptr(), wide("RustDesk").as_ptr());
        if h.is_null() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        pid
    };
    Some(is_elevated(pid) && !is_elevated(std::process::id()))
}
