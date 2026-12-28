//! Una scheda: il suo riquadro e la sessione (PuTTY o Desktop remoto) che ci vive dentro.

use std::{
    path::{Path, PathBuf},
    process::Child,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};

use ims_remote_book::{
    confcons::Book,
    plan::{self, Kind},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::ClientToScreen,
    System::Diagnostics::ToolHelp::*,
    UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
};

use crate::{launch, rdp::Rdp, rustdesk::{Hosted, Step}, settings::Settings, win::wide};

pub enum Content {
    Putty { child: Child, hwnd: HWND, embeds: bool },
    /// Una finestra di console (la WSL), ospitata da conhost.
    Console { child: Child, hwnd: HWND, started: Instant },
    Rdp(Box<Rdp>),
    RustDesk(Box<Hosted>),
    /// Un programma della cartella `plugin`, che crea la sua finestra dentro il riquadro.
    Plugin { child: Child, hwnd: HWND },
    /// Sessione finita: resta il motivo, con il pulsante per riconnettersi.
    Ended(String),
}

pub struct Session {
    /// La connessione dell'albero; nessuna per i plugin.
    pub node: Option<usize>,
    pub plugin: Option<PathBuf>,
    pub title: String,
    pub pane: HWND,
    pub content: Content,
    /// Ultimo ridimensionamento non ancora comunicato al server RDP.
    pub resized: Option<Instant>,
}

pub enum Change {
    None,
    /// Chiusa normalmente: la scheda può sparire.
    Closed,
    /// Interrotta: la scheda resta con il motivo.
    Failed,
    /// PuTTY è appena entrato nella scheda.
    Embedded,
}

pub fn client_size(h: HWND) -> (i32, i32) {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: `r` è scrivibile.
    unsafe { GetClientRect(h, &mut r) };
    (r.right, r.bottom)
}

pub fn start(book: &Book, i: usize, settings: &Settings, pane: HWND, main: HWND, dpi: u32, message: u32) -> Result<(Content, &'static str), String> {
    match plan::kind_of(book, i) {
        Some(Kind::Rdp) => {
            let (rdp, note) = Rdp::connect(pane, client_size(pane), dpi, book, i, main, message)?;
            Ok((Content::Rdp(Box::new(rdp)), note))
        }
        Some(Kind::Putty(_)) => {
            let p = launch::putty(book, i, settings, Some(pane as isize))?;
            Ok((Content::Putty { child: p.child, hwnd: null_mut(), embeds: p.embeds }, p.note))
        }
        Some(Kind::Wsl) => {
            let child = launch::wsl(book, i)?;
            Ok((Content::Console { child, hwnd: null_mut(), started: Instant::now() }, ""))
        }
        Some(Kind::RustDesk) => {
            let (exe, uri, target) = launch::rustdesk_command(book, i, settings, false)?;
            Ok((Content::RustDesk(Box::new(Hosted::new(exe, uri, target))), ""))
        }
        _ => Err("Questo protocollo non si apre in una scheda".into()),
    }
}

pub fn start_plugin(exe: &Path, pane: HWND) -> Result<Content, String> {
    let child = launch::plugin(exe, pane as isize)?;
    Ok(Content::Plugin { child, hwnd: null_mut() })
}

fn class_is_putty(h: HWND) -> bool {
    let mut buf = [0u16; 32];
    // SAFETY: lunghezza del buffer corretta.
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) } as usize;
    String::from_utf16_lossy(&buf[..n]).starts_with("PuTTY")
}

/// La finestra del terminale di un PuTTY normale (non i suoi avvisi, che restano a parte).
fn find_putty_window(pid: u32) -> HWND {
    struct Search(u32, HWND);
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> i32 {
        let s = &mut *(p as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == s.0 && IsWindowVisible(h) != 0 && class_is_putty(h) {
            s.1 = h;
            return 0;
        }
        1
    }
    let mut s = Search(pid, null_mut());
    // SAFETY: `s` vive per tutta la durata dell'enumerazione, che è sincrona.
    unsafe { EnumWindows(Some(each), &mut s as *mut _ as LPARAM) };
    s.1
}

/// Il processo `root` e tutti i suoi discendenti.
fn family(root: u32) -> Vec<u32> {
    let mut all = vec![root];
    // SAFETY: struttura con la dimensione dichiarata; l'handle viene chiuso qui.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return all;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut list = Vec::new();
        let mut more = Process32FirstW(snap, &mut e);
        while more != 0 {
            list.push((e.th32ProcessID, e.th32ParentProcessID));
            more = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
        let mut n = 0;
        while n < all.len() {
            let parent = all[n];
            for (pid, _) in list.iter().filter(|(_, p)| *p == parent) {
                if !all.contains(pid) {
                    all.push(*pid);
                }
            }
            n += 1;
        }
    }
    all
}

/// La finestra di console di `root`. Windows la attribuisce al programma che ci gira dentro,
/// non a conhost: per questo si cerca fra tutti i discendenti.
fn find_console(root: u32) -> HWND {
    struct Search(Vec<u32>, HWND);
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> i32 {
        let s = &mut *(p as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        // "ConsoleWindowClass" su Windows, "WineConsoleClass" sotto Wine.
        let mut buf = [0u16; 32];
        let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) as usize;
        if IsWindowVisible(h) != 0 && s.0.contains(&pid) && String::from_utf16_lossy(&buf[..n]).contains("Console") {
            s.1 = h;
            return 0;
        }
        1
    }
    let mut s = Search(family(root), null_mut());
    // SAFETY: `s` vive per tutta la durata dell'enumerazione, che è sincrona.
    unsafe { EnumWindows(Some(each), &mut s as *mut _ as LPARAM) };
    s.1
}

/// Porta una finestra di un altro programma dentro il riquadro.
pub unsafe fn adopt(h: HWND, pane: HWND) {
    strip_frame(h);
    if GetParent(h) != pane {
        SetParent(h, pane);
    }
    strip_frame(h);
    SetWindowPos(h, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW);
}

/// Trasforma una finestra normale in un riquadro senza cornice. `true` se c'era da cambiare.
pub unsafe fn strip_frame(h: HWND) -> bool {
    let frame = WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_POPUP;
    let edge = WS_EX_CLIENTEDGE | WS_EX_WINDOWEDGE | WS_EX_STATICEDGE | WS_EX_APPWINDOW;
    let (style, ex) = (GetWindowLongPtrW(h, GWL_STYLE) as u32, GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
    if style == 0 || (style & frame == 0 && style & WS_CHILD != 0 && ex & edge == 0) {
        return false;
    }
    SetWindowLongPtrW(h, GWL_STYLE, ((style & !frame) | WS_CHILD) as isize);
    SetWindowLongPtrW(h, GWL_EXSTYLE, (ex & !edge) as isize);
    SetWindowPos(h, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    true
}

/// Cornice rimasta (lati, sopra, sotto): va spinta fuori dal riquadro. Di solito è zero.
/// Il lato destro si assume uguale al sinistro, perché a destra c'è anche la barra di scorrimento.
unsafe fn borders(h: HWND) -> (i32, i32, i32) {
    let (mut win, mut client): (RECT, RECT) = std::mem::zeroed();
    let mut origin = POINT { x: 0, y: 0 };
    if GetWindowRect(h, &mut win) == 0 || GetClientRect(h, &mut client) == 0 || ClientToScreen(h, &mut origin) == 0 {
        return (0, 0, 0);
    }
    let bottom = win.bottom - origin.y - client.bottom;
    ((origin.x - win.left).clamp(0, 40), (origin.y - win.top).clamp(0, 100), bottom.clamp(0, 40))
}

/// La finestra che il processo `pid` ha creato dentro `pane`.
unsafe fn child_of_process(pane: HWND, pid: u32) -> HWND {
    let mut h = null_mut();
    loop {
        h = FindWindowExW(pane, h, null(), null());
        let mut owner = 0;
        if h.is_null() || (GetWindowThreadProcessId(h, &mut owner) != 0 && owner == pid) {
            return h;
        }
    }
}

impl Session {
    /// Riempie il riquadro con la finestra della sessione.
    pub fn fit(&mut self) {
        let (w, h) = client_size(self.pane);
        if w <= 0 || h <= 0 {
            return;
        }
        let inner = match &self.content {
            Content::Putty { hwnd, .. } | Content::Console { hwnd, .. } | Content::Plugin { hwnd, .. } => *hwnd,
            Content::Rdp(r) => r.hwnd,
            Content::RustDesk(r) => return r.fit(self.pane),
            Content::Ended(_) => return,
        };
        if !inner.is_null() {
            // SAFETY: un handle non più valido fa solo fallire la chiamata.
            unsafe {
                let (x, top, bottom) = if !matches!(self.content, Content::Rdp(_)) { borders(inner) } else { (0, 0, 0) };
                SetWindowPos(inner, null_mut(), -x, -top, w + 2 * x, h + top + bottom, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
            self.resized = Some(Instant::now());
        }
    }

    pub fn focus(&self) {
        let h = match &self.content {
            Content::Putty { hwnd, .. } | Content::Console { hwnd, .. } | Content::Plugin { hwnd, .. } => *hwnd,
            Content::Rdp(r) => r.hwnd,
            Content::RustDesk(r) => return r.focus(),
            Content::Ended(_) => self.pane,
        };
        if !h.is_null() {
            // SAFETY: come sopra.
            unsafe { SetFocus(h) };
        }
    }

    pub fn is_live(&self) -> bool {
        !matches!(self.content, Content::Ended(_))
    }

    /// Controllo periodico dello stato.
    pub fn poll(&mut self, visible: bool, dpi: u32) -> Change {
        match &mut self.content {
            Content::Putty { child, hwnd, embeds } => {
                if let Ok(Some(status)) = child.try_wait() {
                    if status.success() {
                        return Change::Closed;
                    }
                    self.content = Content::Ended("PuTTY si è chiuso in modo imprevisto".into());
                    return Change::Failed;
                }
                if !hwnd.is_null() {
                    // PuTTY può rimettersi la cornice da solo quando cambia dimensione.
                    // SAFETY: un handle non più valido fa solo fallire le chiamate.
                    if unsafe { strip_frame(*hwnd) } {
                        self.fit();
                    }
                    return Change::None;
                }
                // SAFETY: chiamate su finestre che possono sparire: in quel caso falliscono e basta.
                unsafe {
                    let found = if *embeds { child_of_process(self.pane, child.id()) } else { find_putty_window(child.id()) };
                    if found.is_null() {
                        return Change::None;
                    }
                    adopt(found, self.pane);
                    *hwnd = found;
                }
                self.fit();
                Change::Embedded
            }
            Content::Console { child, hwnd, started } => {
                if let Ok(Some(_)) = child.try_wait() {
                    if started.elapsed() > Duration::from_secs(3) {
                        return Change::Closed;
                    }
                    let text = "La WSL si è chiusa subito: controlla che la distribuzione esista (wsl -l) e che l'utente sia giusto";
                    self.content = Content::Ended(text.into());
                    return Change::Failed;
                }
                let new = hwnd.is_null();
                if new {
                    *hwnd = find_console(child.id());
                    if hwnd.is_null() {
                        return Change::None;
                    }
                }
                // SAFETY: un handle non più valido fa solo fallire le chiamate.
                unsafe {
                    if new {
                        adopt(*hwnd, self.pane);
                    } else if !strip_frame(*hwnd) {
                        return Change::None;
                    }
                }
                self.fit();
                if new { Change::Embedded } else { Change::None }
            }
            Content::Rdp(rdp) => {
                if let Some(reason) = rdp.events.events.disconnected.take() {
                    return match rdp.why(reason) {
                        None => Change::Closed,
                        Some(text) => {
                            self.content = Content::Ended(text);
                            Change::Failed
                        }
                    };
                }
                if visible && self.resized.is_some_and(|t| t.elapsed() > Duration::from_millis(500)) && rdp.is_connected() {
                    self.resized = None;
                    rdp.resize(client_size(self.pane), dpi);
                }
                Change::None
            }
            Content::RustDesk(r) => match r.poll(self.pane, visible) {
                Step::Wait => Change::None,
                Step::Embedded => Change::Embedded,
                Step::Closed => Change::Closed,
                Step::Failed(text) => {
                    self.content = Content::Ended(text);
                    Change::Failed
                }
            },
            Content::Plugin { child, hwnd } => {
                if let Ok(Some(status)) = child.try_wait() {
                    if status.success() && !hwnd.is_null() {
                        return Change::Closed;
                    }
                    self.content = Content::Ended("Il plugin si è chiuso in modo imprevisto".into());
                    return Change::Failed;
                }
                if !hwnd.is_null() {
                    return Change::None;
                }
                // SAFETY: riquadro nostro.
                *hwnd = unsafe { child_of_process(self.pane, child.id()) };
                if hwnd.is_null() {
                    return Change::None;
                }
                self.fit();
                Change::Embedded
            }
            Content::Ended(_) => Change::None,
        }
    }

    /// Chiede la fine della sessione. Il riquadro va distrutto quando `finished` è vero.
    pub fn close(&mut self) {
        match &mut self.content {
            Content::Putty { child, .. } => {
                let _ = child.kill();
            }
            // La chiusura della finestra avvisa anche i programmi che ci girano dentro.
            // SAFETY: come sopra.
            Content::Console { hwnd, .. } | Content::Plugin { hwnd, .. } if !hwnd.is_null() => unsafe {
                PostMessageW(*hwnd, WM_CLOSE, 0, 0);
            },
            Content::Console { child, .. } | Content::Plugin { child, .. } => {
                let _ = child.kill();
            }
            Content::Rdp(r) => r.disconnect(),
            Content::RustDesk(r) => r.close(),
            Content::Ended(_) => {}
        }
    }

    /// Per una sessione che non si è chiusa in tempo.
    pub fn kill(&mut self) {
        match &mut self.content {
            Content::Putty { child, .. } | Content::Console { child, .. } | Content::Plugin { child, .. } => {
                let _ = child.kill();
            }
            Content::RustDesk(r) => r.release(),
            _ => {}
        }
    }

    pub fn finished(&mut self) -> bool {
        match &mut self.content {
            Content::Putty { child, .. } | Content::Console { child, .. } | Content::Plugin { child, .. } => !matches!(child.try_wait(), Ok(None)),
            Content::Rdp(r) => r.is_idle(),
            Content::RustDesk(r) => r.finished(),
            Content::Ended(_) => true,
        }
    }
}

pub fn set_text(h: HWND, s: &str) {
    // SAFETY: stringa terminata da zero.
    unsafe { SetWindowTextW(h, wide(s).as_ptr()) };
}
