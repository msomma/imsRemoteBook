//! Una sessione Desktop remoto dentro una scheda, con il controllo ActiveX di Windows (mstscax).

use std::{ffi::c_void, io, mem::transmute, ptr::null_mut, sync::OnceLock};

use ims_remote_book::{confcons::Book, plan};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
    System::LibraryLoader::*,
    UI::WindowsAndMessaging::*,
};

use crate::{
    com::{Com, Dispatch, Subscription, Variant},
    win::wide,
};

/// MsRdpClient 10, 9 e 8 "NotSafeForScripting": le uniche che accettano la password.
const CLASSES: [&str; 3] = [
    "{A0C63C30-F08D-4AB4-907C-34905D770C7D}",
    "{8B918B82-7985-4C24-89DF-C33AD2BBFBCD}",
    "{A3BC03A0-041D-42E3-AD22-882B7865C9C5}",
];

type GetControl = unsafe extern "system" fn(HWND, *mut *mut c_void) -> i32;

/// ATL fa parte di Windows e fornisce la finestra che ospita i controlli ActiveX.
fn atl() -> Option<GetControl> {
    static ATL: OnceLock<Option<GetControl>> = OnceLock::new();
    // SAFETY: firme documentate di AtlAxWinInit e AtlAxGetControl; la DLL resta caricata.
    *ATL.get_or_init(|| unsafe {
        let dll = LoadLibraryExW(wide("atl.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if dll.is_null() {
            return None;
        }
        let init: unsafe extern "system" fn() -> i32 = transmute(GetProcAddress(dll, c"AtlAxWinInit".as_ptr() as _)?);
        let get: GetControl = transmute(GetProcAddress(dll, c"AtlAxGetControl".as_ptr() as _)?);
        (init() != 0).then_some(get)
    })
}

pub struct Rdp {
    pub hwnd: HWND,
    pub events: Subscription,
    client: Dispatch,
    dynamic: bool,
    size: (i32, i32),
}

/// Dimensioni accettate dal server: larghezza pari, minimo 200, massimo 8192.
fn fit(size: (i32, i32)) -> (i32, i32) {
    (size.0.clamp(200, 8192) & !1, size.1.clamp(200, 8192))
}

fn scale(dpi: u32) -> u32 {
    (dpi * 100 / 96).clamp(100, 500)
}

/// Il controllo sa condividere solo "tutti i dischi": con "Dischi locali" lo facciamo
/// soltanto se non ci sono anche unità di rete, che l'utente non ha chiesto di esporre.
fn has_network_drive() -> bool {
    // SAFETY: nessun requisito; la stringa passata termina con zero.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|n| mask & (1 << n) != 0).any(|n| {
        let root = format!("{}:\\", (b'A' + n) as char);
        unsafe { GetDriveTypeW(wide(root).as_ptr()) == 4 } // DRIVE_REMOTE
    })
}

impl Rdp {
    /// Crea il controllo dentro `parent` e avvia la connessione.
    /// Il secondo valore è un eventuale avviso per la barra di stato.
    pub fn connect(parent: HWND, size: (i32, i32), dpi: u32, book: &Book, i: usize, notify: HWND, message: u32) -> Result<(Self, &'static str), String> {
        let host = plan::host(book, i)?;
        let password = book.password(i).map_err(|e| e.to_string())?;
        let get_control = atl().ok_or("Componente ATL di Windows non disponibile")?;
        // SAFETY: "AtlAxWin" è registrata da atl(); stringhe terminate da zero.
        let hwnd = CLASSES
            .iter()
            .map(|class| unsafe {
                CreateWindowExW(
                    0, wide("AtlAxWin").as_ptr(), wide(class).as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                    0, 0, size.0, size.1, parent, null_mut(), GetModuleHandleW(null_mut()), null_mut(),
                )
            })
            .find(|h| !h.is_null())
            .ok_or("Il controllo Desktop remoto di Windows non è disponibile")?;
        let made = (|| {
            let mut p = null_mut();
            // SAFETY: `hwnd` è una finestra AtlAxWin; il riferimento passa a `Com`.
            let control = unsafe {
                if get_control(hwnd, &mut p) < 0 {
                    p = null_mut();
                }
                Com::from_raw(p)
            }
            .ok_or_else(|| io::Error::other("controllo non creato"))?;
            let client = control.dispatch()?;
            let events = control.subscribe(notify, message)?;
            let dynamic = !book.get(i, "Resolution").starts_with("Res") && !matches!(book.get(i, "Resolution"), "SmartSize" | "Fullscreen");
            let mut rdp = Self { hwnd, events, client, dynamic, size: fit(size) };
            let note = rdp.configure(&control, dpi, book, i, &host, &password)?;
            rdp.client.call("Connect", vec![])?;
            Ok((rdp, note))
        })();
        made.map_err(|e: io::Error| {
            // SAFETY: finestra creata qui sopra.
            unsafe { DestroyWindow(hwnd) };
            format!("Desktop remoto: {e}")
        })
    }

    fn configure(&mut self, control: &Com, dpi: u32, book: &Book, i: usize, host: &str, password: &str) -> io::Result<&'static str> {
        let c = &self.client;
        let on = |k| book.flag(i, k);
        c.put("Server", host)?;
        c.put("UserName", book.get(i, "Username").trim())?;
        c.put("Domain", book.get(i, "Domain").trim())?;
        c.put("ColorDepth", match book.get(i, "Colors") {
            "Colors256" => 8,
            "Colors15Bit" => 15,
            "Colors16Bit" => 16,
            "Colors24Bit" => 24,
            _ => 32,
        })?;

        let a2 = c.object("AdvancedSettings2")?;
        a2.put("RDPPort", book.port(i).unwrap_or(3389) as i32)?;
        if !password.is_empty() {
            a2.put("ClearTextPassword", password)?;
        }
        // Sicurezza e identità del server: se non si possono applicare, non ci si connette.
        c.object("AdvancedSettings5")?.put("AuthenticationLevel", match book.get(i, "RDPAuthenticationLevel") {
            "NoAuth" => 0u32,
            "AuthRequired" => 1,
            _ => 2,
        })?;
        let a7 = c.object("AdvancedSettings7")?;
        a7.put("EnableCredSspSupport", on("UseCredSsp"))?;
        a7.put("ConnectToAdministerServer", on("ConnectToConsole"))?;

        let mut note = "";
        let disks = match book.get(i, "RedirectDiskDrives") {
            "All" => true,
            "Local" if has_network_drive() => {
                note = " - dischi non condivisi: ci sono unità di rete (usa la finestra separata)";
                false
            }
            "Local" => true,
            _ => false,
        };
        a2.put("RedirectDrives", disks)?;
        a2.put("RedirectPrinters", on("RedirectPrinters"))?;
        a2.put("RedirectPorts", on("RedirectPorts"))?;
        a2.put("RedirectSmartCards", on("RedirectSmartCards"))?;
        c.object("AdvancedSettings6")?.put("RedirectClipboard", on("RedirectClipboard"))?;

        // Da qui in poi è solo aspetto: un'opzione non supportata non deve impedire l'accesso.
        let flags = [
            (!on("DisplayWallpaper"), 0x1),
            (on("DisableFullWindowDrag"), 0x2),
            (on("DisableMenuAnimations"), 0x4),
            (!on("DisplayThemes"), 0x8),
            (on("DisableCursorShadow"), 0x20),
            (on("DisableCursorBlinking"), 0x40),
            (on("EnableFontSmoothing"), 0x80),
            (on("EnableDesktopComposition"), 0x100),
        ];
        let flags: i32 = flags.iter().filter(|f| f.0).map(|f| f.1).sum();
        let _ = a2.put("PerformanceFlags", flags);
        let _ = a2.put("BitmapPeristence", on("CacheBitmaps") as i32); // refuso originale di Microsoft
        let _ = a2.put("GrabFocusOnConnect", false);
        let _ = a2.put("keepAliveInterval", 60_000);
        let _ = c.object("AdvancedSettings3").and_then(|a| a.put("EnableAutoReconnect", true));
        if let Ok(s) = c.object("SecuredSettings2") {
            let _ = s.put("AudioRedirectionMode", match book.get(i, "RedirectSound") {
                "BringToThisComputer" => 0,
                "LeaveAtRemoteComputer" => 1,
                _ => 2,
            });
            let _ = s.put("KeyboardHookMode", on("RedirectKeys") as i32);
        }
        if !matches!(book.get(i, "RDGatewayUsageMethod"), "" | "Never") {
            let user = book.get(i, "RDGatewayUseConnectionCredentials") != "No";
            let t = c.object("TransportSettings2")?;
            t.put("GatewayHostname", book.get(i, "RDGatewayHostname").trim())?;
            t.put("GatewayUsageMethod", if book.get(i, "RDGatewayUsageMethod") == "Always" { 1u32 } else { 2 })?;
            t.put("GatewayProfileUsageMethod", 1u32)?;
            if user {
                t.put("GatewayUsername", book.get(i, "Username").trim())?;
                t.put("GatewayDomain", book.get(i, "Domain").trim())?;
                t.put("GatewayPassword", password)?;
            }
        }

        let resolution = book.get(i, "Resolution");
        let fixed = resolution.strip_prefix("Res").and_then(|r| r.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
        // SAFETY: funzione senza requisiti.
        let screen = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let full = resolution == "Fullscreen";
        self.size = fit(fixed.unwrap_or(if full { screen } else { self.size }));
        c.put("DesktopWidth", self.size.0)?;
        c.put("DesktopHeight", self.size.1)?;
        let _ = a2.put("SmartSizing", resolution == "SmartSize");
        let _ = c.put("FullScreenTitle", book.get(i, "Name"));
        if full {
            let _ = c.put("FullScreen", true);
        }
        let _ = control.put_extended("DesktopScaleFactor", scale(dpi).into());
        let _ = control.put_extended("DeviceScaleFactor", 100u32.into());
        Ok(note)
    }

    pub fn is_connected(&self) -> bool {
        self.client.get("Connected").is_ok_and(|v| v.int() == 1)
    }

    pub fn is_idle(&self) -> bool {
        self.client.get("Connected").map_or(true, |v| v.int() == 0)
    }

    pub fn disconnect(&self) {
        let _ = self.client.call("Disconnect", vec![]);
    }

    pub fn full_screen(&self) {
        let _ = self.client.put("FullScreen", true);
    }

    /// Adatta il desktop remoto alla scheda; se il server non può, scala l'immagine.
    pub fn resize(&mut self, size: (i32, i32), dpi: u32) {
        let size = fit(size);
        if !self.dynamic || size == self.size || !self.is_connected() {
            return;
        }
        self.size = size;
        let (w, h) = (size.0 as u32, size.1 as u32);
        let args: Vec<Variant> = [w, h, w, h, 0, scale(dpi), 100].map(Variant::from).into();
        if self.client.call("UpdateSessionDisplaySettings", args).is_err() {
            self.dynamic = false;
            let _ = self.client.object("AdvancedSettings2").and_then(|a| a.put("SmartSizing", true));
        }
    }

    /// Testo della disconnessione, o `None` se è stata voluta (uscita dalla sessione).
    pub fn why(&self, reason: i32) -> Option<String> {
        let extended = self.client.get("ExtendedDisconnectReason").map_or(0, |v| v.int());
        // 1 e 2: chiusa dall'utente; esteso 11 e 12: disconnessione o uscita dal menu Start.
        if matches!(reason, 1 | 2) || matches!(extended, 11 | 12) {
            return None;
        }
        let args = vec![(reason as u32).into(), (extended as u32).into()];
        let text = self.client.call("GetErrorDescription", args).map_or(String::new(), |v| v.text());
        let text = text.trim();
        Some(if text.is_empty() { format!("Connessione interrotta (codice {reason})") } else { text.to_owned() })
    }
}

impl Drop for Rdp {
    fn drop(&mut self) {
        // SAFETY: finestra creata da `connect`; se il genitore l'ha già distrutta non succede nulla.
        unsafe { DestroyWindow(self.hwnd) };
    }
}
