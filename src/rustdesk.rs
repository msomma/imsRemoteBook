//! RustDesk: si comanda con lo stesso messaggio che usa lui per i link `rustdesk://`, così la password
//! non passa dalla riga di comando. La finestra della sessione, che è sua, viene ospitata nella scheda.

use std::{
    cell::Cell,
    path::PathBuf,
    process::Command,
    ptr::{null, null_mut},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    System::{DataExchange::COPYDATASTRUCT, Threading::GetCurrentProcessId},
    UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
};

const ELEVATED: &str = "RustDesk è aperto come amministratore, e Windows gli impedisce di ricevere il comando.\n\nChiudilo del tutto (anche dall'icona vicino all'orologio), poi riprova: lo apre imsRemoteBook.";

/// `dwData` dei messaggi `rustdesk://` (plugin uni_links_desktop).
const URI_MESSAGE: usize = WM_USER as usize + 2;

/// Finestre di RustDesk ora nelle schede; `true` se ne abbiamo chiesto la chiusura.
static HOSTED: Mutex<Vec<(isize, bool)>> = Mutex::new(Vec::new());

fn hosted() -> MutexGuard<'static, Vec<(isize, bool)>> {
    HOSTED.lock().unwrap_or_else(|e| e.into_inner())
}

fn text(h: HWND, class: bool) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: lunghezza del buffer corretta; un handle non valido dà zero caratteri.
    let n = unsafe { if class { GetClassNameW(h, buf.as_mut_ptr(), 512) } else { GetWindowTextW(h, buf.as_mut_ptr(), 512) } };
    String::from_utf16_lossy(&buf[..n as usize])
}

fn windows_of(class: &str) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> i32 {
        (*(p as *mut Vec<HWND>)).push(h);
        1
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: `all` vive per tutta l'enumerazione, che è sincrona.
    unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
    all.retain(|h| text(*h, true) == class);
    all
}

fn is_visible(h: HWND) -> bool {
    // Non IsWindowVisible: nella scheda conta se la nasconde RustDesk, non se è nascosto il riquadro.
    // SAFETY: un handle non valido dà zero.
    unsafe { GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_VISIBLE != 0 }
}

/// La finestra principale, quella che riceve i comandi.
fn main_window() -> Option<HWND> {
    let all: Vec<HWND> = windows_of("FLUTTER_RUNNER_WIN32_WINDOW").into_iter().filter(|h| text(*h, false) == "RustDesk").collect();
    all.iter().copied().find(|h| is_visible(*h)).or(all.first().copied())
}

/// Sessioni aperte in finestre proprie, con il titolo.
fn session_windows() -> Vec<(isize, String)> {
    let all = windows_of("RustdeskMultiWindow").into_iter().filter(|h| is_visible(*h));
    all.map(|h| (h as isize, text(h, false))).filter(|(_, t)| t.contains(" - Remote Desktop - ")).collect()
}

fn hosted_titles() -> Vec<(isize, String)> {
    hosted().iter().map(|(h, _)| (*h, text(*h as HWND, false))).collect()
}

/// Consegna di un comando a RustDesk, che viene avviato se non è aperto.
struct Delivery {
    exe: PathBuf,
    uri: String,
    started: Instant,
    launched: bool,
    /// Da quando la finestra principale è pronta.
    ready: Option<Instant>,
}

impl Delivery {
    fn new(exe: PathBuf, uri: String) -> Self {
        Self { exe, uri, started: Instant::now(), launched: false, ready: None }
    }

    /// Da chiamare finché non dà `true`, cioè comando consegnato.
    fn step(&mut self) -> Result<bool, String> {
        let Some(main) = main_window() else {
            if !self.launched {
                Command::new(&self.exe).spawn().map_err(|e| format!("RustDesk non parte: {e}"))?;
                self.launched = true;
            }
            if self.started.elapsed() > Duration::from_secs(60) {
                return Err("RustDesk non si è aperto".into());
            }
            return Ok(false);
        };
        if self.launched {
            // Appena avviato: la finestra c'è prima che sia in ascolto.
            if self.ready.is_none() && is_visible(main) {
                self.ready = Some(Instant::now());
            }
            let slow = self.started.elapsed() > Duration::from_secs(30);
            if !slow && self.ready.is_none_or(|t| t.elapsed() < Duration::from_millis(2500)) {
                return Ok(false);
            }
        }
        self.send(main)?;
        if self.launched {
            // SAFETY: un handle non più valido fa solo fallire la chiamata.
            unsafe { ShowWindowAsync(main, SW_MINIMIZE) };
        }
        Ok(true)
    }

    fn send(&self, main: HWND) -> Result<(), String> {
        let data: Vec<u8> = self.uri.bytes().chain([0]).collect();
        let copy = COPYDATASTRUCT { dwData: URI_MESSAGE, cbData: data.len() as u32, lpData: data.as_ptr() as _ };
        // SAFETY: `copy` e `data` vivono oltre la chiamata, che è sincrona.
        let (ok, error) = unsafe {
            SetLastError(0);
            let ok = SendMessageTimeoutW(main, WM_COPYDATA, 0, &copy as *const _ as LPARAM, SMTO_ABORTIFHUNG, 3000, null_mut());
            (ok, GetLastError())
        };
        match (ok, error) {
            (0, ERROR_ACCESS_DENIED) => Err(ELEVATED.into()),
            (0, _) => Err("RustDesk è aperto ma non risponde: chiudilo e riprova".into()),
            _ => Ok(()),
        }
    }
}

/// Apre RustDesk in finestre sue.
pub fn open(exe: PathBuf, uri: String) -> Result<(), String> {
    let mut c = Delivery::new(exe, uri);
    if !c.step()? {
        std::thread::spawn(move || {
            while let Ok(false) = c.step() {
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    }
    Ok(())
}

fn monitor(h: HWND) -> RECT {
    // SAFETY: struttura con la dimensione dichiarata.
    unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info);
        info.rcMonitor
    }
}

fn same_size(a: &RECT, b: &RECT) -> bool {
    (a.right - a.left, a.bottom - a.top) == (b.right - b.left, b.bottom - b.top)
}

pub enum Step {
    Wait,
    Embedded,
    Closed,
    Failed(String),
}

/// Una sessione di RustDesk dentro una scheda.
pub struct Hosted {
    delivery: Delivery,
    /// `ID` o `ID@server`: come inizia il titolo della finestra.
    target: String,
    /// Quando il comando è stato consegnato, e le finestre che c'erano già.
    sent: Option<(Instant, Vec<(isize, String)>)>,
    resent: bool,
    window: Option<Window>,
}

type Borders = ([i32; 4], (i32, i32));

struct Window {
    h: HWND,
    style: isize,
    ex: isize,
    rect: RECT,
    focused: Cell<bool>,
    /// Lo schermo che occupa, quando è a schermo intero: finché dura, non sta nel riquadro.
    full: Cell<Option<RECT>>,
    /// Posizione, bordi e area interna all'ultimo controllo.
    seen: Cell<([i32; 4], Borders)>,
}

impl Hosted {
    pub fn new(exe: PathBuf, uri: String, target: String) -> Self {
        Self { delivery: Delivery::new(exe, uri), target, sent: None, resent: false, window: None }
    }

    /// Cosa scrivere nel riquadro quando la finestra non c'è.
    pub fn note(&self) -> Option<&'static str> {
        match &self.window {
            None => Some("Attendo RustDesk..."),
            Some(w) if w.full.get().is_some() => Some("RustDesk è a schermo intero: un clic qui lo riporta davanti.\n\nPer rimetterlo in questa scheda esci dallo schermo intero, oppure tasto destro sulla scheda."),
            _ => None,
        }
    }

    pub fn poll(&mut self, pane: HWND, visible: bool) -> Step {
        if let Some(w) = &self.window {
            // SAFETY: un handle non più valido fa solo fallire le chiamate.
            let alive = unsafe { IsWindow(w.h) } != 0;
            if !alive || !is_visible(w.h) {
                self.release();
                return Step::Closed;
            }
            let returned = w.keep(pane);
            if w.full.get().is_none() {
                w.track_focus(pane, visible);
            }
            return if returned { Step::Embedded } else { Step::Wait };
        }
        match self.search(pane) {
            Ok(false) => Step::Wait,
            Ok(true) => Step::Embedded,
            Err(e) => Step::Failed(e),
        }
    }

    fn search(&mut self, pane: HWND) -> Result<bool, String> {
        let Some((at, before)) = &self.sent else {
            // Una sessione in chiusura riceverebbe lei il comando nuovo.
            if hosted().iter().any(|(_, closing)| *closing) && self.delivery.started.elapsed() < Duration::from_secs(6) {
                return Ok(false);
            }
            let before = session_windows().into_iter().chain(hosted_titles()).collect();
            if self.delivery.step()? {
                self.sent = Some((Instant::now(), before));
            }
            return Ok(false);
        };
        let waited = at.elapsed();
        let new: Vec<(isize, String)> = session_windows().into_iter().filter(|w| !before.contains(w)).collect();
        // Con più sessioni in arrivo si guarda il titolo, che però può essere un nome dato in RustDesk.
        let mine = new.iter().find(|(_, t)| t.starts_with(&self.target)).or(new.first().filter(|_| waited > Duration::from_secs(2)));
        // Era già aperta in una finestra sua: RustDesk la riporta soltanto davanti, quindi è la prima
        // dell'elenco. Il titolo non basta, perché può essere un nome dato in RustDesk.
        let mut old = None;
        if waited > Duration::from_secs(2) {
            let open = session_windows();
            old = open.iter().find(|(_, t)| t.starts_with(&self.target)).or(open.first()).cloned();
        }
        if let Some((h, _)) = mine.or(old.as_ref()) {
            self.window = Some(Window::adopt(*h as HWND, pane));
            return Ok(true);
        }
        if hosted_titles().iter().any(|w| !before.contains(w) && w.1.starts_with(&self.target)) {
            return Err("RustDesk ha aperto questa sessione nella scheda di un'altra, insieme a quella.\n\nPer averle separate: in RustDesk, Impostazioni > Generale, togli la spunta a \"Apri connessione in una nuova scheda\".".into());
        }
        if self.delivery.launched && !self.resent && waited > Duration::from_secs(6) {
            self.resent = true;
            if let Some(main) = main_window() {
                self.delivery.send(main)?;
            }
        }
        if waited > Duration::from_secs(20) {
            return Err("RustDesk ha ricevuto il comando ma non ha aperto la sessione.\n\nChiudilo del tutto (anche dall'icona vicino all'orologio) e riprova: lo apre imsRemoteBook.".into());
        }
        Ok(false)
    }

    pub fn fit(&self, pane: HWND) {
        if let Some(w) = self.window.as_ref().filter(|w| w.full.get().is_none()) {
            w.fit(pane);
        }
    }

    pub fn focus(&self) {
        if let Some(w) = self.window.as_ref().filter(|w| w.full.get().is_none()) {
            w.set_focused(true);
            // SAFETY: come sopra. La tastiera va alla vista interna, che è quella di Flutter.
            unsafe {
                let view = GetWindow(w.h, GW_CHILD);
                SetFocus(if view.is_null() { w.h } else { view });
            }
        }
    }

    pub fn is_full(&self) -> bool {
        self.window.as_ref().is_some_and(|w| w.full.get().is_some())
    }

    /// Porta davanti la finestra a schermo intero.
    pub fn show_full(&self) {
        if let Some(w) = self.window.as_ref().filter(|_| self.is_full()) {
            // SAFETY: come sopra.
            unsafe {
                if IsIconic(w.h) != 0 {
                    ShowWindowAsync(w.h, SW_RESTORE);
                }
                SetWindowPos(w.h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                SetForegroundWindow(w.h);
            }
        }
    }

    /// Rimette nella scheda una finestra a schermo intero.
    pub fn bring_back(&self, pane: HWND) {
        if let Some(w) = self.window.as_ref().filter(|_| self.is_full()) {
            w.full.set(None);
            w.attach(pane);
        }
    }

    pub fn close(&mut self) {
        if let Some(w) = &self.window {
            if let Some(e) = hosted().iter_mut().find(|(h, _)| *h == w.h as isize) {
                e.1 = true;
            }
            // SAFETY: come sopra.
            unsafe { PostMessageW(w.h, WM_CLOSE, 0, 0) };
        }
    }

    /// `true` quando la finestra è tornata a RustDesk e il riquadro si può distruggere.
    pub fn finished(&mut self) -> bool {
        if self.window.as_ref().is_some_and(|w| !is_visible(w.h)) {
            self.release();
        }
        self.window.is_none()
    }

    /// Restituisce la finestra a RustDesk, che la riusa per la sessione successiva: distruggerla
    /// insieme al riquadro la renderebbe inservibile.
    pub fn release(&mut self) {
        let Some(w) = self.window.take() else { return };
        // SAFETY: come sopra.
        unsafe {
            PostMessageW(w.h, WM_NCACTIVATE, 0, 0);
            SetParent(w.h, null_mut());
            let shown = GetWindowLongPtrW(w.h, GWL_STYLE) & WS_VISIBLE as isize;
            SetWindowLongPtrW(w.h, GWL_STYLE, (w.style & !(WS_VISIBLE as isize)) | shown);
            SetWindowLongPtrW(w.h, GWL_EXSTYLE, w.ex);
            let r = w.rect;
            SetWindowPos(w.h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        hosted().retain(|(h, _)| *h != w.h as isize);
    }
}

impl Drop for Hosted {
    fn drop(&mut self) {
        self.release();
    }
}

impl Window {
    fn adopt(h: HWND, pane: HWND) -> Self {
        // SAFETY: un handle non più valido fa solo fallire le chiamate.
        unsafe {
            if IsZoomed(h) != 0 || IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut rect);
            // Uscendo dallo schermo intero RustDesk rimette lo stile di quando era nella scheda.
            let style = GetWindowLongPtrW(h, GWL_STYLE) as u32 & !(WS_CHILD | WS_POPUP) | WS_OVERLAPPEDWINDOW;
            let w = Self { h, style: style as isize, ex: GetWindowLongPtrW(h, GWL_EXSTYLE), rect, focused: Cell::new(false), full: Cell::new(None), seen: Cell::new(Default::default()) };
            hosted().push((h as isize, false));
            // RustDesk può riaprire a schermo intero una sessione che era stata chiusa così.
            let screen = monitor(h);
            if same_size(&rect, &screen) {
                w.full.set(Some(screen));
                InvalidateRect(pane, null(), 1);
            } else {
                w.attach(pane);
            }
            w
        }
    }

    fn attach(&self, pane: HWND) {
        self.focused.set(false);
        // SAFETY: come sopra.
        unsafe { crate::session::adopt(self.h, pane) };
        self.fit(pane);
    }

    /// RustDesk a schermo intero si allarga quanto lo schermo, ma da finestra interna resterebbe
    /// tagliato dal riquadro: lo si fa uscire davvero.
    fn go_full(&self, screen: RECT) {
        self.full.set(Some(screen));
        // SAFETY: come sopra.
        unsafe {
            SetParent(self.h, null_mut());
            let style = GetWindowLongPtrW(self.h, GWL_STYLE) as u32 & !WS_CHILD | WS_POPUP;
            SetWindowLongPtrW(self.h, GWL_STYLE, style as isize);
            let r = screen;
            SetWindowPos(self.h, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_SHOWWINDOW);
            SetForegroundWindow(self.h);
        }
    }

    /// Bordi (sinistra, sopra, destra, sotto) e area interna. RustDesk tiene un margine a destra e sotto.
    fn borders(&self) -> Borders {
        // SAFETY: strutture scrivibili.
        unsafe {
            let (mut win, mut client): (RECT, RECT) = std::mem::zeroed();
            let mut o = POINT { x: 0, y: 0 };
            GetWindowRect(self.h, &mut win);
            GetClientRect(self.h, &mut client);
            ClientToScreen(self.h, &mut o);
            let b = [o.x - win.left, o.y - win.top, win.right - o.x - client.right, win.bottom - o.y - client.bottom];
            (b.map(|v| v.clamp(0, 60)), (client.right, client.bottom))
        }
    }

    fn fit(&self, pane: HWND) {
        let (w, h) = crate::session::client_size(pane);
        if w <= 0 || h <= 0 {
            return;
        }
        let [l, t, r, b] = self.borders().0;
        // SAFETY: come sopra.
        unsafe { SetWindowPos(self.h, null_mut(), -l, -t, w + l + r, h + t + b, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
    }

    /// I pulsanti di RustDesk (riduci, ingrandisci) e il trascinamento della sua barra non devono
    /// portarla via; a schermo intero invece esce, e poi rientra. `true` quando rientra.
    fn keep(&self, pane: HWND) -> bool {
        // SAFETY: come sopra.
        unsafe {
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(self.h, &mut rect);
            if let Some(screen) = self.full.get() {
                if IsIconic(self.h) != 0 || same_size(&rect, &screen) {
                    return false;
                }
                self.full.set(None);
                self.attach(pane);
                SetForegroundWindow(GetAncestor(pane, GA_ROOT));
                return true;
            }
            if IsIconic(self.h) != 0 || IsZoomed(self.h) != 0 {
                ShowWindowAsync(self.h, SW_RESTORE);
                return false;
            }
            if GetAncestor(self.h, GA_PARENT) != pane {
                self.attach(pane);
                return true;
            }
            let screen = monitor(pane);
            if same_size(&rect, &screen) {
                self.go_full(screen);
                InvalidateRect(pane, null(), 1);
                return false;
            }
            // Andando a schermo intero cambia prima cornice e poi misura: rimetterla a posto a metà
            // strada annullerebbe l'ingrandimento. Si aspetta che stia ferma.
            let borders = self.borders();
            let now = ([rect.left, rect.top, rect.right, rect.bottom], borders);
            if self.seen.replace(now) != now {
                return false;
            }
            let (mut inner, mut outer) = (POINT { x: 0, y: 0 }, POINT { x: 0, y: 0 });
            ClientToScreen(self.h, &mut inner);
            ClientToScreen(pane, &mut outer);
            let moved = (inner.x, inner.y) != (outer.x, outer.y);
            if crate::session::strip_frame(self.h) || moved || borders.1 != crate::session::client_size(pane) {
                self.fit(pane);
            }
            false
        }
    }

    /// RustDesk cattura la tastiera finché crede di essere la finestra attiva. Da finestra interna non
    /// lo saprebbe più, quindi glielo diciamo noi quando il focus entra ed esce.
    fn track_focus(&self, pane: HWND, visible: bool) {
        // SAFETY: struttura con la dimensione dichiarata.
        let focused = unsafe {
            let mut info: GUITHREADINFO = std::mem::zeroed();
            info.cbSize = size_of::<GUITHREADINFO>() as u32;
            let mut pid = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
            let ours = pid == GetCurrentProcessId();
            visible && ours && GetGUIThreadInfo(GetWindowThreadProcessId(pane, null_mut()), &mut info) != 0 && (info.hwndFocus == self.h || IsChild(self.h, info.hwndFocus) != 0)
        };
        self.set_focused(focused);
    }

    fn set_focused(&self, focused: bool) {
        if self.focused.replace(focused) != focused {
            // SAFETY: come sopra.
            unsafe { PostMessageW(self.h, WM_NCACTIVATE, focused as usize, 0) };
        }
    }
}
