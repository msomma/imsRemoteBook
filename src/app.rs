//! Finestra principale: albero e configurazione a sinistra, sessioni in schede a destra.
//!
//! Regola per i RefCell: SendMessage richiama subito `wndproc`, quindi nessun prestito deve
//! restare aperto mentre si parla con una finestra.

mod branches;
mod shared;

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    ptr::{null, null_mut},
    rc::Rc,
    time::{Duration, Instant},
};

use ims_remote_book::{
    check::{Checker, Target},
    confcons::{Book, Error},
    plan::{self, CheckMode, Kind},
    props::{self, Edit, Prop, PROPS, SSH_KEY},
    storage,
    shared::{DELETE as MAY_DELETE, EDIT as MAY_EDIT},
    tree::{self, Message, Node},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Ole::OleInitialize},
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

use crate::{
    launch,
    plugin::{self, Plugin},
    session::{self, set_text, Change, Content, Session},
    settings::Settings,
    table::{self, Line, Table},
    win::{self, wide},
};

use shared::{After, Shared};

// Stili dei controlli STATIC.
const SS_CENTER: u32 = 1;
const SS_NOPREFIX: u32 = 0x80;
const SS_CENTERIMAGE: u32 = 0x200;

const WM_SESSION: u32 = WM_APP + 1;
/// Inviato a un riquadro: clic nella finestra che ospita.
const WM_CLICKED: u32 = WM_APP + 2;
const TIMER: usize = 1;
const ROOT: isize = -1;

// Comandi di menu, pulsanti e controlli.
const OPEN: u16 = 1;
const SAVE: u16 = 2;
const RELOAD: u16 = 3;
const EXIT: u16 = 4;
const CONNECT: u16 = 10;
const CONNECT_NEW: u16 = 11;
const CONNECT_WINDOW: u16 = 12;
const CONNECT_MONITORS: u16 = 18;
const TRANSFER: u16 = 19;
const RECONNECT: u16 = 13;
const FULLSCREEN: u16 = 14;
const CLOSE_TAB: u16 = 15;
const CLOSE_OTHERS: u16 = 16;
const NEXT_TAB: u16 = 17;
const NEW: u16 = 20;
const NEW_FOLDER: u16 = 21;
const DUPLICATE: u16 = 22;
const RENAME: u16 = 23;
const DELETE: u16 = 24;
const SORT: u16 = 25;
const SORT_DOWN: u16 = 28;
/// Il pulsante: tutto l'albero, alternando i due versi.
const SORT_ALL: u16 = 29;
const MOVE_UP: u16 = 34;
const MOVE_DOWN: u16 = 35;
const EXPAND: u16 = 26;
const COLLAPSE: u16 = 27;
const COPY_HOST: u16 = 30;
const COPY_USER: u16 = 31;
const COPY_PASSWORD: u16 = 32;
const COPY_AUTHORIZE: u16 = 33;
const PICK_PUTTY: u16 = 40;
const RDP_FILE: u16 = 41;
const ABOUT: u16 = 42;
const INHERIT_ALL: u16 = 46;
const BROWSE_KEY: u16 = 47;
const PICK_WINSCP: u16 = 48;
const PICK_RUSTDESK: u16 = 51;
const CHECK_MANUAL: u16 = 61;
const CHECK_OFF: u16 = 62;
/// Nell'ordine di `props::CHECKS`.
const HOST_DEFAULT: u16 = 70;
const HOST_AUTO: u16 = 71;
const HOST_MANUAL: u16 = 72;
const HOST_OFF: u16 = 73;
/// Frequenza del controllo automatico, in minuti. Non meno di 5: molte connessioni a vuoto possono
/// far scattare le difese di un server (per esempio fail2ban).
const CHECK_TIMES: &[(u16, u32, &str)] = &[
    (80, 0, "Automatico: solo all'&avvio"), (81, 5, "Automatico: all'avvio e ogni &5 minuti"), (82, 15, "Automatico: all'avvio e ogni &15 minuti"),
    (83, 30, "Automatico: all'avvio e ogni &30 minuti"), (84, 60, "Automatico: all'avvio e ogni &ora"),
];
const CHECK_NOW: u16 = 50;
const CHECK_HOST: u16 = 52;
const BAR_HIDE: u16 = 44;
const BAR_SIDE: u16 = 45;
const INHERIT: u16 = 43;
const SHARED_IN: u16 = 80;
const SHARED_OUT: u16 = 81;
const SHARED_REFRESH: u16 = 82;
const SHARED_PASSWORD: u16 = 83;
const SHARED_ADMIN: u16 = 84;
const SHARE_ALL: u16 = 85;
const ID_SEARCH: u16 = 100;
const ID_EDITOR: u16 = 101;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    /// Divisorio fra colonna sinistra e sessioni.
    Column,
    /// Divisorio fra albero e configurazione.
    Row,
    Node(usize),
    /// Il nodo di un plugin.
    Extra(usize),
}

/// Posizione di una voce trascinata rispetto a quella sotto il puntatore.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Before,
    Inside,
    After,
}

/// Una connessione o cartella, pronta per l'albero.
struct Item {
    node: usize,
    parent: Option<usize>,
    text: Vec<u16>,
    image: i32,
    open: bool,
    bold: bool,
    dot: u32,
}

enum Row {
    Category(&'static str),
    Prop(&'static Prop),
    /// Un dettaglio di un plugin: si legge soltanto.
    Fixed,
}

/// Un nodo di un plugin nell'albero, che nel suo lParam ha `extra_param` del posto in elenco. I posti
/// non si riusano: così un numero vale sempre per lo stesso nodo.
struct Slot {
    plugin: usize,
    id: String,
    /// 0 se ora non è nell'albero.
    item: HTREEITEM,
    open: bool,
}

fn extra_param(slot: usize) -> isize {
    -2 - slot as isize
}

fn extra_slot(param: isize) -> Option<usize> {
    (param < ROOT).then(|| (-2 - param) as usize)
}

fn extra_icon(name: &str) -> i32 {
    match name {
        "folder" => 1,
        "server" => 7,
        "pc" => 8,
        "info" => 9,
        _ => 0,
    }
}

struct Editor {
    hwnd: HWND,
    node: usize,
    prop: &'static Prop,
    /// Valori delle voci, se è un elenco a discesa.
    values: Vec<String>,
}

struct App {
    main: HWND,
    tree: HWND,
    search: HWND,
    list: HWND,
    help: HWND,
    tabs: HWND,
    status: HWND,
    empty: HWND,
    captions: [HWND; 2],
    buttons: Vec<HWND>,
    /// Freccia che nasconde e riapre la barra laterale.
    toggle: HWND,
    dpi: Cell<u32>,
    font: Cell<HFONT>,
    bold: Cell<HFONT>,
    images: Cell<HIMAGELIST>,

    settings: RefCell<Settings>,
    path: RefCell<Option<PathBuf>>,
    book: RefCell<Option<Book>>,
    /// Contenuto del file come l'abbiamo letto o scritto l'ultima volta.
    on_disk: RefCell<String>,
    dirty: Cell<bool>,
    current: Cell<Option<usize>>,
    items: RefCell<HashMap<usize, HTREEITEM>>,
    plugins: RefCell<Vec<Plugin>>,
    slots: RefCell<Vec<Slot>>,
    /// Il nodo di un plugin scelto nell'albero; vale solo se `current` è vuoto.
    extra: Cell<Option<usize>>,
    shared: RefCell<Shared>,
    shared_busy: Cell<bool>,
    branches: RefCell<branches::State>,
    /// Il nodo condiviso di cui il server ha appena mandato le password.
    granted: Cell<Option<usize>>,
    /// Le connessioni del file come sono state lette o salvate l'ultima volta.
    saved: RefCell<String>,
    /// Stiamo cambiando noi l'albero: ignora le sue notifiche.
    building: Cell<bool>,
    rows: RefCell<Vec<Row>>,
    collapsed: RefCell<HashSet<&'static str>>,
    editor: RefCell<Option<Editor>>,
    sessions: RefCell<Vec<Session>>,
    closing: RefCell<Vec<(Session, Instant)>>,
    active: Cell<Option<usize>>,
    drag: Cell<Drag>,
    /// L'ultimo "Ordina" è stato dalla A alla Z: il prossimo sarà al contrario.
    sorted: Cell<bool>,
    /// Una sessione sta lavorando e può far girare messaggi: rimanda tutto ciò che tocca i dati.
    busy: Cell<bool>,
    relayout: Cell<bool>,
    /// Giri del timer mancanti ai ridisegni della sessione visibile.
    repaint: Cell<u8>,
    checker: RefCell<Checker>,
    next_check: Cell<Option<Instant>>,
    dots: Cell<HIMAGELIST>,
    /// Posizione dei divisori, in pixel a 96 dpi.
    column: Cell<i32>,
    config: Cell<i32>,
    /// Finestra che aveva il focus quando il programma è passato in secondo piano.
    last_focus: Cell<HWND>,
}

thread_local! {
    static APP: OnceCell<&'static App> = const { OnceCell::new() };
}

pub fn send(h: HWND, m: u32, w: usize, l: isize) -> isize {
    // SAFETY: chi chiama passa parametri coerenti con il messaggio.
    unsafe { SendMessageW(h, m, w, l) }
}

fn text_of(h: HWND) -> String {
    // SAFETY: buffer dimensionato sulla lunghezza dichiarata.
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn lparam_point(l: LPARAM) -> POINT {
    POINT { x: l as i16 as i32, y: (l >> 16) as i16 as i32 }
}

fn cursor() -> POINT {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: `p` è scrivibile.
    unsafe { GetCursorPos(&mut p) };
    p
}

pub fn child(parent: HWND, class: &str, text: &str, style: u32, ex: u32, id: u16) -> HWND {
    // SAFETY: classi di sistema o registrate in `run`; stringhe terminate da zero.
    unsafe {
        CreateWindowExW(
            ex, wide(class).as_ptr(), wide(text).as_ptr(), WS_CHILD | WS_CLIPSIBLINGS | style,
            0, 0, 0, 0, parent, id as usize as HMENU, GetModuleHandleW(null()), null(),
        )
    }
}

fn message(parent: HWND, text: &str, flags: u32) -> i32 {
    // SAFETY: stringhe terminate da zero.
    unsafe { MessageBoxW(parent, wide(text).as_ptr(), wide("imsRemoteBook").as_ptr(), flags) }
}

fn image_for(b: &Book, i: usize) -> i32 {
    match plan::kind_of(b, i) {
        Some(Kind::Rdp) => 2,
        Some(Kind::Putty(_)) => 3,
        Some(Kind::Web(_)) => 0,
        Some(Kind::Wsl) => 5,
        Some(Kind::RustDesk) => 6,
        None => 4,
    }
}

const REPAINT: u8 = 5;

// ---- Avvio -------------------------------------------------------------------------------------

pub fn run() {
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
        message(null_mut(), &format!("Errore interno, il programma si chiude.\n\n{place}"), MB_ICONERROR);
    }));
    // SAFETY: inizializzazione Win32 ordinaria, su un solo thread.
    unsafe {
        OleInitialize(null_mut());
        let icc = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_TREEVIEW_CLASSES | ICC_LISTVIEW_CLASSES | ICC_TAB_CLASSES | ICC_BAR_CLASSES };
        InitCommonControlsEx(&icc);
        let instance = GetModuleHandleW(null());
        for (name, proc, brush) in [
            ("ImsRemoteBookMain", wndproc as unsafe extern "system" fn(_, _, _, _) -> _, COLOR_BTNFACE),
            ("ImsRemoteBookPane", paneproc, COLOR_WINDOW),
        ] {
            let name = wide(name);
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.style = if brush == COLOR_WINDOW { CS_HREDRAW | CS_VREDRAW } else { 0 };
            c.lpfnWndProc = Some(proc);
            c.hInstance = instance;
            c.hIcon = LoadIconW(instance, 1 as _);
            c.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            c.hbrBackground = (brush + 1) as usize as HBRUSH;
            c.lpszClassName = name.as_ptr();
            RegisterClassW(&c);
        }
        let main = CreateWindowExW(
            0, wide("ImsRemoteBookMain").as_ptr(), wide("imsRemoteBook").as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, null_mut(), menu(), instance, null(),
        );
        if main.is_null() {
            message(null_mut(), "Impossibile creare la finestra", MB_ICONERROR);
            return;
        }
        let app: &'static App = Box::leak(Box::new(App::new(main)));
        APP.with(|a| a.set(app).ok());
        app.new_dpi(GetDpiForWindow(main));
        let mut area: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut _ as _, 0);
        let (w, h) = (app.px(1200).min(area.right - area.left), app.px(780).min(area.bottom - area.top));
        SetWindowPos(main, null_mut(), 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER);
        app.menu_state();
        ShowWindow(main, SW_SHOWDEFAULT);
        SetTimer(main, TIMER, 150, None);
        SetFocus(app.search);

        let arg = std::env::args_os().nth(1).map(PathBuf::from);
        let file = arg.or_else(|| app.settings.borrow().find_book());
        match file {
            Some(p) => app.open(p),
            None => {
                app.fill_tree();
                app.status("Apri un file confCons.xml dal menu File");
            }
        }
        app.shared_begin();
        let (plugins, bad) = plugin::start_all(main);
        *app.plugins.borrow_mut() = plugins;
        if !bad.is_empty() {
            app.status(&bad.join(" - "));
        }

        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if !app.shortcut(&m) {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
    launch::cleanup();
}

fn menu() -> HMENU {
    let bar: [(&str, &[(u16, &str)]); 6] = [
        ("&File", &[(OPEN, "&Apri...\tCtrl+O"), (SAVE, "&Salva\tCtrl+S"), (RELOAD, "&Ricarica\tCtrl+R"), (0, ""), (EXIT, "&Esci")]),
        ("&Modifica", &[
            (NEW, "&Nuova connessione\tCtrl+N"), (NEW_FOLDER, "Nuova &cartella"), (DUPLICATE, "&Duplica\tCtrl+D"),
            (RENAME, "&Rinomina\tF2"), (DELETE, "&Elimina\tCanc"), (0, ""), (SORT, "&Ordina per nome, A-Z"), (SORT_DOWN, "Ordina per nome, &Z-A"),
            (MOVE_UP, "Sposta &su\tCtrl+Su"), (MOVE_DOWN, "Sposta &giù\tCtrl+Giù"),
            (0, ""), (COPY_HOST, "Copia &host"), (COPY_USER, "Copia &utente"), (COPY_PASSWORD, "Copia &password"),
        ]),
        ("&Vista", &[(BAR_HIDE, "&Nascondi la barra laterale\tF9"), (BAR_SIDE, "Barra laterale a &destra")]),
        ("&Sessioni", &[
            (CONNECT, "&Connetti\tInvio"), (CONNECT_NEW, "Connetti in un'&altra scheda"), (CONNECT_WINDOW, "Connetti in una &finestra separata"),
            (CONNECT_MONITORS, "Connetti su tutti i &monitor (RDP)"), (TRANSFER, "&Trasferisci file (SSH, RustDesk)"),
            (0, ""), (RECONNECT, "&Riconnetti"), (FULLSCREEN, "&Schermo intero (RDP)"), (NEXT_TAB, "Scheda s&uccessiva\tCtrl+Tab"), (CLOSE_TAB, "C&hiudi scheda\tCtrl+W"),
            (CLOSE_OTHERS, "Chiudi le &altre schede"),
        ]),
        ("S&trumenti", &[
            (CHECK_NOW, "Controlla &adesso quali server rispondono\tF5"), (0, ""),
            (PICK_PUTTY, "Scegli &PuTTY..."), (PICK_WINSCP, "Scegli &WinSCP..."), (PICK_RUSTDESK, "Scegli &RustDesk..."), (RDP_FILE, "Finestra separata: usa le &opzioni della connessione (.rdp)"),
            (0, ""), (SHARED_IN, "&Server condiviso...")]),
        ("&Aiuto", &[(ABOUT, "&Informazioni")]),
    ];
    // SAFETY: menu creati e collegati qui; la finestra ne diventa proprietaria.
    unsafe {
        let m = CreateMenu();
        for (title, entries) in bar {
            let p = popup(entries);
            if entries[0].0 == CHECK_NOW {
                let mut list: Vec<(u16, &str)> = CHECK_TIMES.iter().map(|(id, _, text)| (*id, *text)).collect();
                list.extend([(0, ""), (CHECK_MANUAL, "&Manuale: solo con F5 o tasto destro"), (CHECK_OFF, "&Disattivato")]);
                InsertMenuW(p, 0, MF_BYPOSITION | MF_POPUP, popup(&list) as usize, wide("&Controllo di raggiungibilità").as_ptr());
            }
            AppendMenuW(m, MF_POPUP, p as usize, wide(title).as_ptr());
        }
        m
    }
}

fn popup(entries: &[(u16, &str)]) -> HMENU {
    // SAFETY: come sopra.
    unsafe {
        let m = CreatePopupMenu();
        for (id, text) in entries {
            let flags = if *id == 0 { MF_SEPARATOR } else { MF_STRING };
            AppendMenuW(m, flags, *id as usize, wide(text).as_ptr());
        }
        m
    }
}

/// I pallini dell'albero: 1 ancora ignoto (grigio), 2 risponde (verde pieno), 3 non risponde
/// (anello rosso, distinguibile anche senza colori). Lo 0 non viene mai disegnato.
pub unsafe fn dot_images(size: i32) -> HIMAGELIST {
    let list = ImageList_Create(size, size, ILC_COLOR32, 4, 0);
    let (center, outer) = ((size - 1) as f32 / 2.0, size as f32 * 0.30);
    for (rgb, inner) in [(0, outer), (0xA8A8A8u32, outer * 0.55), (0x2FA84Fu32, 0.0), (0xD13B3Bu32, outer * 0.5)] {
        let cover = |r: f32, d: f32| (r + 0.5 - d).clamp(0.0, 1.0);
        let pixels: Vec<u32> = (0..size * size)
            .map(|n| {
                let d = ((n % size) as f32 - center).hypot((n / size) as f32 - center);
                let hole = if inner > 0.0 { cover(inner, d) } else { 0.0 };
                let a = cover(outer, d) * (1.0 - hole);
                let part = |shift: u32| (((rgb >> shift) & 0xFF) as f32 * a) as u32;
                ((a * 255.0) as u32) << 24 | part(16) << 16 | part(8) << 8 | part(0)
            })
            .collect();
        let bitmap = CreateBitmap(size, size, 1, 32, pixels.as_ptr() as _);
        ImageList_Add(list, bitmap, null_mut());
        DeleteObject(bitmap);
    }
    list
}

impl App {
    fn new(main: HWND) -> Self {
        let tree_style = TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT | TVS_SHOWSELALWAYS | TVS_EDITLABELS;
        let tree = child(main, "SysTreeView32", "", WS_VISIBLE | WS_TABSTOP | tree_style, WS_EX_CLIENTEDGE, 0);
        let search = child(main, "EDIT", "", WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, ID_SEARCH);
        let cue = wide("Cerca per nome, host, utente o cartella");
        send(search, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
        let list = child(main, "SysListView32", "", WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_SINGLESEL | LVS_NOCOLUMNHEADER | LVS_SHOWSELALWAYS, WS_EX_CLIENTEDGE, 0);
        let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
        send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
        for n in 0..2 {
            // SAFETY: struttura azzerata, campi validi impostati sotto.
            let mut c: LVCOLUMNW = unsafe { std::mem::zeroed() };
            c.mask = LVCF_WIDTH | LVCF_SUBITEM;
            c.iSubItem = n;
            c.cx = 100;
            send(list, LVM_INSERTCOLUMNW, n as usize, &c as *const _ as isize);
        }
        let tabs = child(main, "SysTabControl32", "", TCS_OWNERDRAWFIXED | TCS_FOCUSNEVER, 0, 0);
        let button = |id, text| child(main, "BUTTON", text, WS_VISIBLE | BS_PUSHBUTTON as u32, 0, id);
        let settings = Settings::load();
        let (column, config) = (Cell::new(settings.bar_width), Cell::new(settings.config_height));
        Self {
            toggle: button(BAR_HIDE, ""),
            main,
            tree,
            search,
            list,
            help: child(main, "STATIC", "", WS_VISIBLE | SS_NOPREFIX, WS_EX_STATICEDGE, 0),
            tabs,
            status: child(main, "msctls_statusbar32", "", WS_VISIBLE | SBARS_SIZEGRIP, 0, 0),
            empty: child(main, "STATIC", "\n\n\nDoppio clic su una connessione per aprirla qui.", WS_VISIBLE | SS_CENTER, 0, 0),
            captions: ["Connessioni", "Configurazione"].map(|t| child(main, "STATIC", t, WS_VISIBLE | SS_CENTERIMAGE, 0, 0)),
            buttons: vec![
                button(NEW, "Nuova"), button(NEW_FOLDER, "Cartella"), button(EXPAND, "Espandi"),
                button(COLLAPSE, "Comprimi"), button(SORT_ALL, "Ordina"),
            ],
            dpi: Cell::new(96),
            font: Cell::new(null_mut()),
            bold: Cell::new(null_mut()),
            images: Cell::new(0),
            settings: RefCell::new(settings),
            path: RefCell::default(),
            book: RefCell::default(),
            on_disk: RefCell::default(),
            dirty: Cell::default(),
            current: Cell::default(),
            items: RefCell::default(),
            plugins: RefCell::default(),
            slots: RefCell::default(),
            extra: Cell::new(None),
            shared: RefCell::default(),
            shared_busy: Cell::default(),
            branches: RefCell::default(),
            granted: Cell::default(),
            saved: RefCell::default(),
            building: Cell::default(),
            rows: RefCell::default(),
            collapsed: RefCell::default(),
            editor: RefCell::default(),
            sessions: RefCell::default(),
            closing: RefCell::default(),
            active: Cell::default(),
            drag: Cell::new(Drag::None),
            sorted: Cell::new(false),
            busy: Cell::default(),
            relayout: Cell::default(),
            repaint: Cell::default(),
            checker: RefCell::default(),
            next_check: Cell::default(),
            dots: Cell::new(0),
            column,
            config,
            last_focus: Cell::new(null_mut()),
        }
    }

    fn px(&self, n: i32) -> i32 {
        n * self.dpi.get() as i32 / 96
    }

    fn status(&self, s: &str) {
        send(self.status, SB_SETTEXTW, 0, wide(s).as_ptr() as isize);
    }

    fn report(&self, r: Result<String, String>) {
        match r {
            Ok(s) => self.status(&s),
            Err(s) => {
                self.status(&s);
                message(self.main, &s, MB_ICONWARNING);
            }
        }
    }

    fn new_dpi(&self, dpi: u32) {
        self.dpi.set(dpi);
        // SAFETY: strutture azzerate con la dimensione dichiarata; font e immagini vecchi
        // vengono eliminati dopo essere stati sostituiti.
        unsafe {
            let mut m: NONCLIENTMETRICSW = std::mem::zeroed();
            m.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
            SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, m.cbSize, &mut m as *mut _ as _, 0, dpi);
            let mut f = m.lfMessageFont;
            let old = [self.font.replace(CreateFontIndirectW(&f)), self.bold.get()];
            f.lfWeight = 600;
            self.bold.set(CreateFontIndirectW(&f));
            let all = [self.tree, self.search, self.list, self.help, self.status, self.empty, self.toggle];
            for h in all.iter().chain(&self.buttons) {
                send(*h, WM_SETFONT, self.font.get() as usize, 1);
            }
            // Le schede si misurano in grassetto, perché quella attiva lo è.
            for h in self.captions.into_iter().chain([self.tabs]) {
                send(h, WM_SETFONT, self.bold.get() as usize, 1);
            }
            for f in old.into_iter().filter(|f| !f.is_null()) {
                DeleteObject(f);
            }
            let images = self.load_images();
            send(self.tree, TVM_SETIMAGELIST, TVSIL_NORMAL as usize, images);
            let dots = dot_images(self.px(14));
            send(self.tree, TVM_SETIMAGELIST, TVSIL_STATE as usize, dots);
            let old = self.dots.replace(dots);
            if old != 0 {
                ImageList_Destroy(old);
            }
            let old = self.images.replace(images);
            if old != 0 {
                ImageList_Destroy(old);
            }
        }
        send(self.tree, TVM_SETITEMHEIGHT, self.px(20) as usize, 0);
        let tables: Vec<Rc<Table>> = self.sessions.borrow().iter().filter_map(|s| if let Content::Table(t) = &s.content { Some(t.clone()) } else { None }).collect();
        tables.iter().for_each(|t| t.set_font(self.font.get(), dpi));
        send(self.tabs, TCM_SETPADDING, 0, (self.px(5) << 16 | self.px(22)) as isize);
        self.layout();
    }

    /// 0 mondo, 1 cartella, 2 Desktop remoto, 3 PuTTY, 4 sconosciuto. Usa le icone dei programmi.
    unsafe fn load_images(&self) -> HIMAGELIST {
        let list = ImageList_Create(self.px(16), self.px(16), ILC_COLOR32 | ILC_MASK, 10, 0);
        let stock = |id| {
            let mut i: SHSTOCKICONINFO = std::mem::zeroed();
            i.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
            SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_SMALLICON, &mut i);
            i.hIcon
        };
        let of_exe = |path: Option<PathBuf>| {
            let mut icon = null_mut();
            if let Some(p) = path {
                ExtractIconExW(wide(p).as_ptr(), 0, null_mut(), &mut icon, 1);
            }
            if icon.is_null() { stock(SIID_APPLICATION) } else { icon }
        };
        let (putty, rustdesk) = (self.settings.borrow().find_putty(), self.settings.borrow().find_rustdesk());
        for icon in [stock(SIID_WORLD), stock(SIID_FOLDER), of_exe(Some(launch::mstsc_path())), of_exe(putty), stock(SIID_DOCNOASSOC), of_exe(Some(launch::wsl_path())), of_exe(rustdesk), stock(SIID_SERVER), stock(SIID_DESKTOPPC), stock(SIID_INFO)] {
            let icon = if icon.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { icon };
            ImageList_ReplaceIcon(list, -1, icon);
            DestroyIcon(icon);
        }
        list
    }

    // ---- Disposizione --------------------------------------------------------------------------

    /// (larghezza colonna, y del divisorio orizzontale, altezza utile)
    fn metrics(&self) -> (i32, i32, i32, i32) {
        // SAFETY: strutture scrivibili.
        unsafe {
            let (mut r, mut s): (RECT, RECT) = std::mem::zeroed();
            GetClientRect(self.main, &mut r);
            GetWindowRect(self.status, &mut s);
            let bottom = r.bottom - (s.bottom - s.top);
            let col = self.px(self.column.get()).clamp(self.px(220), (r.right - self.px(200)).max(self.px(220)));
            let split = (bottom - self.px(self.config.get())).clamp(self.px(180), (bottom - self.px(120)).max(self.px(180)));
            (col, split, r.right, bottom)
        }
    }

    /// (nascosta, a destra)
    fn bar(&self) -> (bool, bool) {
        let s = self.settings.borrow();
        (s.bar_hidden, s.bar_right)
    }

    /// Area delle sessioni. Da nascosta, della barra resta una striscia con la freccia.
    fn pane_rect(&self) -> RECT {
        let (col, _, right, bottom) = self.metrics();
        let top = if self.sessions.borrow().is_empty() { 0 } else { self.px(28) };
        let (hidden, on_right) = self.bar();
        let taken = if hidden { self.px(20) } else { col + self.px(5) };
        if on_right {
            RECT { left: 0, top, right: right - taken, bottom }
        } else {
            RECT { left: taken, top, right, bottom }
        }
    }

    fn layout(&self) {
        // SAFETY: solo spostamenti di finestre nostre.
        unsafe {
            if IsIconic(self.main) != 0 {
                return;
            }
            self.end_edit(true);
            send(self.status, WM_SIZE, 0, 0);
            let (col, split, right, bottom) = self.metrics();
            let p = |n| self.px(n);
            let (hidden, on_right) = self.bar();
            let x0 = if on_right { right - col - p(4) } else { 0 };
            let bar = [self.search, self.tree, self.list, self.help];
            for h in bar.iter().chain(&self.captions).chain(&self.buttons) {
                ShowWindow(*h, if hidden { SW_HIDE } else { SW_SHOW });
            }
            set_text(self.toggle, if hidden == on_right { "«" } else { "»" });
            let place = |h: HWND, x: i32, y, w: i32, hh: i32| {
                SetWindowPos(h, null_mut(), x, y, w.max(0), hh.max(0), SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS);
            };
            let m = p(4);
            place(self.captions[0], x0 + p(8), 0, col - p(8) - p(22), p(22));
            if hidden {
                place(self.toggle, if on_right { right - p(20) } else { 0 }, 0, p(20), p(28));
            } else {
                place(self.toggle, x0 + col - p(20), p(1), p(20), p(20));
            }
            let bw = (col - m) / self.buttons.len() as i32;
            for (n, b) in self.buttons.iter().enumerate() {
                place(*b, x0 + m + bw * n as i32, p(22), bw, p(25));
            }
            place(self.search, x0 + m, p(50), col - m, p(23));
            place(self.tree, x0 + m, p(76), col - m, split - p(76));
            place(self.captions[1], x0 + p(8), split + p(5), col - p(8), p(22));
            let help = p(46);
            place(self.list, x0 + m, split + p(27), col - m, bottom - split - p(27) - help - m);
            place(self.help, x0 + m, bottom - help, col - m, help);
            self.fit_columns();

            let pane = self.pane_rect();
            let any = !self.sessions.borrow().is_empty();
            ShowWindow(self.tabs, if any { SW_SHOW } else { SW_HIDE });
            ShowWindow(self.empty, if any { SW_HIDE } else { SW_SHOW });
            place(self.tabs, pane.left, 0, pane.right - pane.left, p(28));
            place(self.empty, pane.left, pane.top, pane.right - pane.left, bottom - pane.top);
            let panes: Vec<HWND> = self.sessions.borrow().iter().map(|s| s.pane).collect();
            for h in panes {
                place(h, pane.left, pane.top, pane.right - pane.left, bottom - pane.top);
            }
            self.repaint.set(REPAINT);
        }
    }

    fn fit_columns(&self) {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: `r` è scrivibile. La larghezza non dipende dalla barra di scorrimento, così
        // compaiono solo le barre che servono.
        let bar = unsafe {
            GetWindowRect(self.list, &mut r);
            GetSystemMetricsForDpi(SM_CXVSCROLL, self.dpi.get())
        };
        let w = (r.right - r.left - bar - self.px(6)).max(0);
        send(self.list, LVM_SETCOLUMNWIDTH, 0, (w * 45 / 100) as isize);
        send(self.list, LVM_SETCOLUMNWIDTH, 1, (w - w * 45 / 100) as isize);
    }

    fn splitter_at(&self, p: POINT) -> Drag {
        let (col, split, right, bottom) = self.metrics();
        let (hidden, on_right) = self.bar();
        // Distanza dal bordo a cui è attaccata la barra.
        let from_edge = if on_right { right - 1 - p.x } else { p.x };
        if p.y > bottom || hidden {
            Drag::None
        } else if (col..col + self.px(5)).contains(&from_edge) {
            Drag::Column
        } else if from_edge < col && (split..split + self.px(5)).contains(&p.y) {
            Drag::Row
        } else {
            Drag::None
        }
    }

    // ---- File ----------------------------------------------------------------------------------

    fn open(&self, path: PathBuf) {
        if !self.may_discard() {
            return;
        }
        if self.shared_sending() {
            return self.status("Le modifiche alle connessioni condivise stanno ancora partendo: riprova fra un momento");
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => return self.report(Err(format!("Non riesco a leggere {}: {e}", path.display()))),
        };
        let mut parsed = Book::parse(&text, None);
        let mut label = "Password del file di connessioni:";
        while matches!(parsed, Err(Error::WrongPassword)) {
            let Some(password) = ask_password(self.main, "File protetto", label) else {
                return self.status("Apertura annullata");
            };
            parsed = Book::parse(&text, Some(&password));
            label = "Password errata, riprova:";
        }
        let mut book = match parsed {
            Ok(b) => b,
            Err(e) => return self.report(Err(e.to_string())),
        };
        self.shared_fill(&mut book);
        // Le schede aperte seguono la loro connessione tramite l'Id, che resta nel file.
        let ids: HashMap<String, usize> = book.order().into_iter().map(|i| (book.get(i, "Id").to_owned(), i)).collect();
        let orphans: Vec<usize> = {
            let old = self.book.borrow();
            let mut sessions = self.sessions.borrow_mut();
            let mut missing = Vec::new();
            for (n, s) in sessions.iter_mut().enumerate() {
                let Some(node) = s.node else { continue };
                let id = old.as_ref().map_or("", |b| b.get(node, "Id"));
                match ids.get(id) {
                    Some(i) => s.node = Some(*i),
                    None => missing.push(n),
                }
            }
            missing
        };
        for n in orphans.into_iter().rev() {
            self.close_tab(n);
        }
        if let Some(r) = book.roots.first().copied().filter(|_| book.roots.len() == 1) {
            book.nodes[r].expanded = true;
        }
        let total = book.order().iter().filter(|i| !book.nodes[**i].is_folder && !book.is_shared(**i)).count();
        let note = if book.default_key { " - attenzione: il file non ha una password propria" } else { "" };
        *self.saved.borrow_mut() = book.local_state();
        *self.book.borrow_mut() = Some(book);
        *self.on_disk.borrow_mut() = text;
        *self.path.borrow_mut() = Some(path.clone());
        self.settings.borrow_mut().book = Some(path);
        self.current.set(None);
        self.set_dirty(false);
        self.fill_tree();
        self.fill_props();
        self.status(&format!("{total} connessioni{note}"));
        self.next_check.set(Some(Instant::now()));
        self.save_settings();
    }

    fn save_settings(&self) {
        let r = self.settings.borrow().save();
        if let Err(e) = r {
            self.status(&format!("Impostazioni non salvate: {e}"));
        }
    }

    fn set_dirty(&self, on: bool) {
        self.dirty.set(on);
        let name = self.path.borrow().as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let title = name.map_or("imsRemoteBook".into(), |n| format!("{}{n} - imsRemoteBook", if on { "*" } else { "" }));
        set_text(self.main, &title);
    }

    fn save(&self) -> bool {
        self.end_edit(true);
        let known = self.path.borrow().clone();
        let picked = || rfd::FileDialog::new().set_title("Dove salvare le connessioni").add_filter("Connessioni", &["xml"]).set_file_name("confCons.xml").save_file();
        let Some(path) = known.or_else(|| self.book.borrow().is_some().then(picked).flatten()) else { return false };
        let changed = std::fs::read_to_string(&path).is_ok_and(|now| now != *self.on_disk.borrow());
        if changed {
            let q = "Il file è stato modificato da un altro programma (forse mRemoteNG) dopo che l'hai aperto.\n\nVuoi sovrascriverlo con la tua versione? La versione attuale resterà nella copia di sicurezza.";
            if message(self.main, q, MB_ICONWARNING | MB_YESNO | MB_DEFBUTTON2) != IDYES {
                return false;
            }
        }
        let Some(xml) = self.book.borrow().as_ref().map(Book::to_xml) else { return false };
        if let Err(e) = storage::save(&path, &xml) {
            self.report(Err(format!("Salvataggio non riuscito: {e}")));
            return false;
        }
        *self.on_disk.borrow_mut() = xml;
        let local = self.book.borrow().as_ref().map(Book::local_state).unwrap_or_default();
        *self.saved.borrow_mut() = local;
        if self.path.borrow().is_none() {
            *self.path.borrow_mut() = Some(path.clone());
            self.settings.borrow_mut().book = Some(path);
            self.save_settings();
        }
        self.set_dirty(false);
        self.status("Salvato (la versione precedente è nella copia .bak accanto al file)");
        true
    }

    /// Prima di perdere le modifiche chiede cosa fare. `false` = annulla l'operazione.
    fn may_discard(&self) -> bool {
        self.end_edit(true);
        if !self.dirty.get() {
            return true;
        }
        match message(self.main, "Vuoi salvare le modifiche alle connessioni?", MB_ICONQUESTION | MB_YESNOCANCEL) {
            IDYES => self.save(),
            IDNO => true,
            _ => false,
        }
    }

    // ---- Albero --------------------------------------------------------------------------------

    fn is_filtered(&self) -> bool {
        !text_of(self.search).trim().is_empty()
    }

    fn fill_tree(&self) {
        let query = text_of(self.search);
        let filtered = !query.trim().is_empty();
        let live: HashSet<usize> = self.sessions.borrow().iter().filter_map(|s| s.node).collect();
        let (root_name, list, shared) = {
            let book = self.book.borrow();
            let Some(b) = book.as_ref() else {
                drop(book);
                return self.build_tree(None, Vec::new(), None, &query);
            };
            let shown = if filtered { b.search(&query) } else { b.order() };
            let items: Vec<Item> = shown
                .into_iter()
                .map(|i| Item {
                    node: i,
                    parent: b.nodes[i].parent,
                    text: wide(b.get(i, "Name")),
                    image: if b.nodes[i].is_folder { 1 } else { image_for(b, i) },
                    open: b.nodes[i].is_folder && (filtered || b.nodes[i].expanded),
                    bold: live.contains(&i),
                    dot: self.dot(b, i),
                })
                .collect();
            (wide(&b.name), items, b.shared)
        };
        self.build_tree(Some(root_name), list, shared, &query);
    }

    fn insert_item(&self, parent: HTREEITEM, text: &[u16], image: i32, param: isize, bold: bool, dot: u32) -> HTREEITEM {
        // SAFETY: struttura azzerata; `text` vive oltre la chiamata, che lo copia.
        let mut t: TVINSERTSTRUCTW = unsafe { std::mem::zeroed() };
        t.hParent = parent;
        t.hInsertAfter = TVI_LAST;
        t.Anonymous.item = TVITEMW {
            mask: TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_PARAM | TVIF_STATE,
            hItem: 0,
            state: if bold { TVIS_BOLD } else { 0 } | dot << 12,
            stateMask: TVIS_BOLD | TVIS_STATEIMAGEMASK,
            pszText: text.as_ptr() as _,
            cchTextMax: 0,
            iImage: image,
            iSelectedImage: image,
            cChildren: 0,
            lParam: param,
        };
        send(self.tree, TVM_INSERTITEMW, 0, &t as *const _ as isize)
    }

    fn build_tree(&self, root_name: Option<Vec<u16>>, list: Vec<Item>, shared: Option<usize>, query: &str) {
        self.building.set(true);
        send(self.tree, WM_SETREDRAW, 0, 0);
        send(self.tree, TVM_DELETEITEM, 0, TVI_ROOT);
        let expand = |h: HTREEITEM| send(self.tree, TVM_EXPAND, TVE_EXPAND as usize, h);
        let root = root_name.map_or(0, |name| self.insert_item(TVI_ROOT, &name, 0, ROOT, false, 0));
        let mut map = HashMap::new();
        for it in &list {
            // Il ramo condiviso sta accanto al file, non dentro.
            let top = if shared == Some(it.node) { TVI_ROOT } else { root };
            let parent = it.parent.and_then(|p| map.get(&p).copied()).unwrap_or(top);
            map.insert(it.node, self.insert_item(parent, &it.text, it.image, it.node as isize, it.bold, it.dot));
        }
        expand(root);
        for it in list.iter().filter(|i| i.open) {
            expand(map[&it.node]);
        }
        self.add_extras(query);
        if self.current.get().is_some() {
            self.extra.set(None);
        }
        let extra = self.extra.get().map(|n| self.slots.borrow()[n].item).filter(|h| *h != 0);
        let target = self.current.get().and_then(|c| map.get(&c).copied()).or(extra).unwrap_or(root);
        if target == root {
            self.extra.set(None);
        }
        *self.items.borrow_mut() = map;
        send(self.tree, TVM_SELECTITEM, TVGN_CARET as usize, target);
        send(self.tree, WM_SETREDRAW, 1, 0);
        send(self.tree, TVM_ENSUREVISIBLE, 0, target);
        self.building.set(false);
    }

    // ---- Rami dei plugin -----------------------------------------------------------------------------

    /// Mette in fondo all'albero i rami dei plugin.
    fn add_extras(&self, query: &str) {
        self.slots.borrow_mut().iter_mut().for_each(|s| s.item = 0);
        let filtered = !query.trim().is_empty();
        let count = self.plugins.borrow().len();
        for p in 0..count {
            let nodes = self.plugins.borrow()[p].nodes.clone();
            let shown = tree::search(&nodes, query);
            let mut open = Vec::new();
            for n in nodes.iter().zip(shown).filter(|(_, on)| *on).map(|(n, _)| n) {
                let slot = self.slot(p, n);
                let parent = if n.parent.is_empty() { TVI_ROOT } else { self.item_of(p, &n.parent) };
                let item = self.insert_item(parent, &wide(&n.text), extra_icon(&n.icon), extra_param(slot), false, n.dot);
                let mut slots = self.slots.borrow_mut();
                slots[slot].item = item;
                if slots[slot].open || filtered {
                    open.push(item);
                }
            }
            for item in open {
                send(self.tree, TVM_EXPAND, TVE_EXPAND as usize, item);
            }
        }
    }

    fn slot(&self, plugin: usize, n: &Node) -> usize {
        let mut slots = self.slots.borrow_mut();
        slots.iter().position(|s| s.plugin == plugin && s.id == n.id).unwrap_or_else(|| {
            slots.push(Slot { plugin, id: n.id.clone(), item: 0, open: n.is('o') });
            slots.len() - 1
        })
    }

    fn item_of(&self, plugin: usize, id: &str) -> HTREEITEM {
        self.slots.borrow().iter().find(|s| s.plugin == plugin && s.id == id).map_or(0, |s| s.item)
    }

    /// Il nodo di un posto, se il plugin lo mostra ancora.
    fn extra_node(&self, slot: usize) -> Option<Node> {
        let slots = self.slots.borrow();
        let s = slots.get(slot)?;
        self.plugins.borrow()[s.plugin].nodes.iter().find(|n| n.id == s.id).cloned()
    }

    fn chosen_extra(&self) -> Option<(usize, Node)> {
        let slot = self.extra.get().filter(|_| self.current.get().is_none())?;
        Some((slot, self.extra_node(slot)?))
    }

    /// Manda al plugin un comando su un suo nodo.
    fn tell(&self, slot: usize, word: &str, more: &[&str]) {
        let Some((plugin, id)) = self.slots.borrow().get(slot).map(|s| (s.plugin, s.id.clone())) else { return };
        // Per `run` il comando viene prima dell'id.
        let fields: Vec<&str> = if word == "run" { [&["run"], more, &[&id]].concat() } else { [&[word, &id], more].concat() };
        self.plugins.borrow_mut()[plugin].send(&fields);
    }

    fn plugins_tick(&self) {
        let mut news = Vec::new();
        for (p, plugin) in self.plugins.borrow_mut().iter_mut().enumerate().filter(|(_, p)| p.alive) {
            loop {
                match plugin.inbox.try_recv() {
                    Ok(Message::Tree(nodes)) => plugin.pending = Some(nodes),
                    Ok(m) => news.push((p, m)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => {
                        plugin.alive = false;
                        plugin.pending = Some(Vec::new());
                        news.push((p, Message::Status(format!("Il plugin {} si è chiuso: riavvia il programma per riaprirlo", plugin.name))));
                        break;
                    }
                }
            }
        }
        // Rifare l'albero interromperebbe chi sta scrivendo un nome o trascinando.
        let hold = send(self.tree, TVM_GETEDITCONTROL, 0, 0) != 0 || matches!(self.drag.get(), Drag::Node(_) | Drag::Extra(_));
        let count = if hold { 0 } else { self.plugins.borrow().len() };
        for p in 0..count {
            let nodes = self.plugins.borrow_mut()[p].pending.take();
            if let Some(n) = nodes {
                self.show_extras(p, n);
            }
        }
        for (p, m) in news {
            match m {
                Message::Status(text) => self.status(&text),
                Message::Expand(id) => self.reveal(p, &id, false),
                Message::Edit(id) => self.reveal(p, &id, true),
                Message::Open(id) => {
                    let slot = self.slots.borrow().iter().position(|s| s.plugin == p && s.id == id);
                    if let Some((slot, node)) = slot.and_then(|s| Some((s, self.extra_node(s).filter(|n| n.is('t'))?))) {
                        self.open_table(slot, &node);
                    }
                }
                Message::Tree(_) => {}
            }
        }
    }

    fn show_extras(&self, p: usize, new: Vec<Node>) {
        let old = std::mem::replace(&mut self.plugins.borrow_mut()[p].nodes, new.clone());
        if old == new {
            return;
        }
        // Le barre cambiano di continuo: per loro non si tocca l'albero.
        if tree::still(&old) == tree::still(&new) {
            return self.update_tables();
        }
        let same = old.len() == new.len() && old.iter().zip(&new).all(|(a, b)| a.id == b.id && a.parent == b.parent);
        if same && !self.is_filtered() {
            for (a, b) in old.iter().zip(&new).filter(|(a, b)| (&a.text, a.dot, &a.icon) != (&b.text, b.dot, &b.icon)) {
                debug_assert_eq!(a.id, b.id);
                self.set_item(self.item_of(p, &b.id), &wide(&b.text), extra_icon(&b.icon), false, b.dot);
            }
        } else {
            // Ricostruire non deve far scorrere ciò che si sta guardando.
            let top = self.param_of(send(self.tree, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE as usize, 0));
            self.fill_tree();
            let item = match top {
                Some(ROOT) | None => 0,
                Some(t) => match extra_slot(t) {
                    Some(n) => self.slots.borrow()[n].item,
                    None => self.items.borrow().get(&(t as usize)).copied().unwrap_or(0),
                },
            };
            if item != 0 {
                send(self.tree, TVM_SELECTITEM, TVGN_FIRSTVISIBLE as usize, item);
            }
        }
        let data = |nodes: &[Node], id: &str| nodes.iter().find(|n| n.id == id).map(|n| (n.text.clone(), n.data.clone()));
        let chosen = self.extra.get().filter(|_| self.current.get().is_none()).map(|n| self.slots.borrow()[n].id.clone());
        if chosen.is_some_and(|id| data(&old, &id) != data(&new, &id)) {
            self.fill_props();
        }
        self.update_tables();
    }

    /// Apre un nodo e lo mostra, o comincia a rinominarlo.
    fn reveal(&self, p: usize, id: &str, edit: bool) {
        if self.is_filtered() {
            set_text(self.search, "");
        }
        let found = self.slots.borrow().iter().position(|s| s.plugin == p && s.id == id && s.item != 0);
        let Some(slot) = found else { return };
        let item = self.slots.borrow()[slot].item;
        self.current.set(None);
        self.extra.set(Some(slot));
        self.building.set(true);
        send(self.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
        self.building.set(false);
        if edit {
            self.fill_props();
            return self.rename();
        }
        self.slots.borrow_mut()[slot].open = true;
        send(self.tree, TVM_EXPAND, TVE_EXPAND as usize, item);
        send(self.tree, TVM_ENSUREVISIBLE, 0, item);
        self.fill_props();
    }

    fn extra_menu(&self, slot: Option<usize>) {
        let Some(slot) = slot else { return };
        let Some(node) = self.extra_node(slot).filter(|n| !n.menu.is_empty()) else { return };
        // SAFETY: menu creato e distrutto qui.
        let id = unsafe {
            let m = CreatePopupMenu();
            for (n, (command, text)) in node.menu.iter().enumerate() {
                let flags = if command.is_empty() { MF_SEPARATOR } else if command.starts_with('-') { MF_STRING | MF_GRAYED } else { MF_STRING };
                // Una scorciatoia si allinea a destra; `&` è testo, non una sottolineatura.
                AppendMenuW(m, flags, n + 1, wide(text.replace('&', "&&")).as_ptr());
            }
            let p = cursor();
            let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, self.main, null());
            DestroyMenu(m);
            id
        };
        // Il plugin può aver cambiato il menu mentre era aperto: vale quello che si è letto.
        if let Some((command, _)) = node.menu.get((id as usize).wrapping_sub(1)) {
            self.tell(slot, "run", &[command]);
        }
    }

    /// Esegue un comando del nodo scelto, se il suo menu lo prevede.
    fn extra_run(&self, command: &str) -> bool {
        let Some((slot, _)) = self.chosen_extra().filter(|(_, n)| n.menu.iter().any(|m| m.0 == command)) else { return false };
        self.tell(slot, "run", &[command]);
        true
    }

    /// Seleziona nell'albero il nodo di un plugin, senza aprirlo.
    fn select_extra(&self, slot: usize) {
        self.end_edit(true);
        self.current.set(None);
        self.extra.set(Some(slot));
        let item = self.slots.borrow()[slot].item;
        if item != 0 {
            self.building.set(true);
            send(self.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
            self.building.set(false);
        }
        self.fill_props();
    }

    // ---- Riepiloghi ----------------------------------------------------------------------------------

    fn open_table(&self, slot: usize, node: &Node) {
        let open = self.sessions.borrow().iter().position(|s| s.extra == Some(slot));
        if let Some(n) = open {
            return self.show_tab(n, true);
        }
        let pane = child(self.main, "ImsRemoteBookPane", "", WS_CLIPCHILDREN, 0, 0);
        let table = Rc::new(Table::new(pane));
        table.set_font(self.font.get(), self.dpi.get());
        self.sessions.borrow_mut().push(Session { node: None, extra: Some(slot), title: node.text.clone(), pane, content: Content::Table(table), resized: None });
        let n = self.sessions.borrow().len() - 1;
        self.sync_tabs();
        self.layout();
        self.update_tables();
        self.show_tab(n, true);
    }

    fn table_of(&self, want: impl Fn(&Table) -> bool) -> Option<(usize, Rc<Table>)> {
        let list = self.sessions.try_borrow().ok()?;
        let found = list.iter().find_map(|s| match &s.content {
            Content::Table(t) if want(t) => Some((s.extra?, t.clone())),
            _ => None,
        });
        found
    }

    /// Riporta nei riepiloghi aperti ciò che i plugin hanno detto; chiude quelli dei nodi spariti.
    fn update_tables(&self) {
        let all: Vec<(usize, HWND, String, Rc<Table>)> = self.sessions.borrow().iter().filter_map(|s| match &s.content {
            Content::Table(t) => Some((s.extra?, s.pane, s.title.clone(), t.clone())),
            _ => None,
        }).collect();
        for (slot, pane, title, table) in all {
            let position = self.sessions.borrow().iter().position(|s| s.pane == pane);
            let (Some(n), node) = (position, self.extra_node(slot)) else { continue };
            let Some(node) = node else {
                self.close_tab(n);
                continue;
            };
            if node.text != title {
                self.sessions.borrow_mut()[n].title = node.text.clone();
                self.sync_tabs();
            }
            let plugin = self.slots.borrow()[slot].plugin;
            let nodes = self.plugins.borrow()[plugin].nodes.clone();
            if tree::is_card(&nodes, &node) {
                let lines = node.data.iter().filter(|d| !d.1.is_empty()).enumerate();
                let lines = lines.map(|(n, (k, v))| Line { slot, dot: if n == 0 { node.dot } else { 0 }, cells: vec![k.clone(), v.clone()] }).collect();
                table.set_card(true, node.bars);
                table.update(&node.note, vec!["Dettaglio".into(), "Valore".into()], lines);
                self.table_buttons(&table);
                continue;
            }
            table.set_card(false, node.bars.clone());
            let leaves = tree::leaves(&nodes, &node.id);
            let spread = leaves.iter().any(|l| l.parent != node.id);
            let mut columns = vec!["Nome".to_owned()];
            if spread {
                columns.push("In".into());
            }
            let fixed = columns.len();
            for (k, _) in leaves.iter().flat_map(|l| &l.data) {
                if !columns[fixed..].contains(k) {
                    columns.push(k.clone());
                }
            }
            let lines = leaves.iter().map(|l| {
                let mut cells = vec![l.text.clone()];
                if spread {
                    cells.push(nodes.iter().find(|n| n.id == l.parent).map_or(String::new(), |n| n.text.clone()));
                }
                cells.extend(columns[fixed..].iter().map(|c| l.data.iter().find(|(k, _)| k == c).map_or(String::new(), |d| d.1.clone())));
                Line { slot: self.slot(plugin, l), dot: l.dot, cells }
            }).collect();
            table.update(&node.note, columns, lines);
            self.table_buttons(&table);
        }
    }

    /// I comandi della riga scelta che diventano pulsanti; senza scelta, quelli della prima, spenti.
    fn line_commands(&self, table: &Table) -> Vec<(String, String, bool)> {
        // La scheda di una sola voce non ha niente da scegliere: i comandi sono i suoi.
        let chosen = table.target();
        let Some(node) = chosen.or(table.first()).and_then(|s| self.extra_node(s)) else { return Vec::new() };
        node.menu
            .iter()
            .filter(|(c, _)| !c.is_empty() && c != "open")
            .take(table::MAX_BUTTONS)
            .map(|(c, t)| (c.clone(), t.split('\t').next().unwrap_or("").to_owned(), chosen.is_some() && !c.starts_with('-')))
            .collect()
    }

    fn table_buttons(&self, table: &Table) {
        let wanted: Vec<(String, bool)> = self.line_commands(table).into_iter().map(|(_, t, on)| (t, on)).collect();
        table.set_buttons(&wanted);
    }

    /// Doppio clic o Invio su una riga di un riepilogo.
    fn open_line(&self, list: HWND) {
        if let Some(slot) = self.table_of(|t| t.list == list).and_then(|(_, t)| t.target()) {
            if let Some(node) = self.extra_node(slot).filter(|n| n.is('t')) {
                self.open_table(slot, &node);
            }
            self.tell(slot, "open", &[]);
        }
    }

    /// Clic su un pulsante di un riepilogo.
    fn table_command(&self, pane: HWND, id: u16) {
        // SAFETY: semplice interrogazione.
        let Some((slot, table)) = self.table_of(|t| unsafe { GetParent(t.list) } == pane) else { return };
        if id == table::REFRESH {
            return self.tell(slot, "open", &[]);
        }
        let command = self.line_commands(&table).into_iter().nth((id - table::BUTTON) as usize);
        if let (Some(line), Some((command, _, true))) = (table.target(), command) {
            self.tell(line, "run", &[&command]);
        }
        // Il pulsante premuto può spegnersi: la tastiera torna all'elenco.
        // SAFETY: finestra nostra.
        unsafe { SetFocus(table.list) };
    }

    fn extra_has_children(&self) -> bool {
        let Some((slot, n)) = self.chosen_extra() else { return false };
        let plugin = self.slots.borrow()[slot].plugin;
        let found = self.plugins.borrow()[plugin].nodes.iter().any(|c| c.parent == n.id);
        found
    }

    fn param_of(&self, item: HTREEITEM) -> Option<isize> {
        if item == 0 {
            return None;
        }
        // SAFETY: struttura azzerata.
        let mut t: TVITEMW = unsafe { std::mem::zeroed() };
        t.mask = TVIF_PARAM;
        t.hItem = item;
        send(self.tree, TVM_GETITEMW, 0, &mut t as *mut _ as isize);
        Some(t.lParam)
    }

    /// Seleziona un nodo nell'albero e ne mostra le proprietà.
    fn select(&self, node: usize) {
        self.end_edit(true);
        self.current.set(Some(node));
        self.extra.set(None);
        let item = self.items.borrow().get(&node).copied();
        if let Some(h) = item {
            self.building.set(true);
            send(self.tree, TVM_SELECTITEM, TVGN_CARET as usize, h);
            self.building.set(false);
        }
        self.fill_props();
    }

    fn search_changed(&self) {
        let query = text_of(self.search);
        let first = {
            let book = self.book.borrow();
            book.as_ref().filter(|_| !query.trim().is_empty()).and_then(|b| b.search(&query).into_iter().find(|i| !b.nodes[*i].is_folder))
        };
        if first.is_some() {
            self.current.set(first);
        } else if !query.trim().is_empty() {
            // Mai lasciare scelta una connessione che la ricerca nasconde: Invio la aprirebbe.
            let count = self.plugins.borrow().len();
            let extra = (0..count).find_map(|p| {
                let nodes = self.plugins.borrow()[p].nodes.clone();
                tree::best(&nodes, &query).map(|n| self.slot(p, &nodes[n]))
            });
            self.current.set(None);
            self.extra.set(extra);
        }
        self.fill_tree();
        self.fill_props();
    }

    /// Pallino da mostrare: 0 nessuno, poi come in `dot_images`.
    fn dot(&self, b: &Book, i: usize) -> u32 {
        if plan::check_mode(b, i, self.settings.borrow().check) == CheckMode::Off {
            return 0;
        }
        match plan::probe_target(b, i).map(|t| self.checker.borrow().state.get(&t).copied()) {
            None => 0,
            Some(None) => 1,
            Some(Some(true)) => 2,
            Some(Some(false)) => 3,
        }
    }

    /// Controlla i server: tutti, o quelli di `node` (anche una cartella). Se non è `asked`
    /// dall'utente, solo quelli in automatico. Restituisce quanti indirizzi sono.
    fn check_servers(&self, node: Option<usize>, asked: bool) -> usize {
        let targets: Vec<Target> = {
            let (b, general) = (self.book.borrow(), self.settings.borrow().check);
            let Some(b) = b.as_ref() else { return 0 };
            let wanted = |i: &usize| match plan::check_mode(b, *i, general) {
                CheckMode::Auto => true,
                CheckMode::Manual => asked,
                CheckMode::Off => false,
            };
            let inside = |i: &usize| node.is_none_or(|n| *i == n || b.is_inside(*i, n));
            let all: HashSet<Target> = b.order().into_iter().filter(inside).filter(wanted).filter_map(|i| plan::probe_target(b, i)).collect();
            all.into_iter().collect()
        };
        let count = targets.len();
        if asked {
            self.checker.borrow_mut().forget(&targets);
            self.update_dots(&targets.iter().cloned().collect());
        }
        self.checker.borrow_mut().start(targets);
        count
    }

    fn update_dots(&self, targets: &HashSet<Target>) {
        let nodes: Vec<usize> = {
            let b = self.book.borrow();
            b.as_ref().map_or(Vec::new(), |b| b.order().into_iter().filter(|i| plan::probe_target(b, *i).is_some_and(|t| targets.contains(&t))).collect())
        };
        for i in nodes {
            self.update_item(i);
        }
    }

    /// Parte periodica del controllo: raccoglie i risultati e, quando è ora, ricomincia.
    fn check_tick(&self) {
        let changed = self.checker.borrow_mut().collect();
        if !changed.is_empty() {
            self.update_dots(&changed);
        }
        let due = self.next_check.get().is_some_and(|t| t <= Instant::now());
        // SAFETY: semplice interrogazione.
        if due && unsafe { IsIconic(self.main) } == 0 {
            self.check_servers(None, false);
            let every = self.settings.borrow().check_every;
            self.next_check.set((every > 0).then(|| Instant::now() + Duration::from_secs(every as u64 * 60)));
        }
    }

    /// Una modalità, o la frequenza, è cambiata nelle opzioni generali.
    fn check_options(&self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings.borrow_mut());
        self.next_check.set(Some(Instant::now()));
        self.menu_state();
        self.save_settings();
        self.fill_tree();
    }

    fn update_item(&self, node: usize) {
        let info = {
            let b = self.book.borrow();
            let Some(b) = b.as_ref() else { return };
            (wide(b.get(node, "Name")), if b.nodes[node].is_folder { 1 } else { image_for(b, node) }, self.dot(b, node))
        };
        let bold = self.sessions.borrow().iter().any(|s| s.node == Some(node));
        let Some(h) = self.items.borrow().get(&node).copied() else { return };
        self.set_item(h, &info.0, info.1, bold, info.2);
    }

    fn set_item(&self, h: HTREEITEM, text: &[u16], image: i32, bold: bool, dot: u32) {
        // SAFETY: struttura azzerata; il testo vive oltre la chiamata.
        let mut t: TVITEMW = unsafe { std::mem::zeroed() };
        t.mask = TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_STATE;
        t.hItem = h;
        t.pszText = text.as_ptr() as _;
        t.iImage = image;
        t.iSelectedImage = image;
        t.state = if bold { TVIS_BOLD } else { 0 } | dot << 12;
        t.stateMask = TVIS_BOLD | TVIS_STATEIMAGEMASK;
        send(self.tree, TVM_SETITEMW, 0, &t as *const _ as isize);
    }

    /// Nodo sotto un punto dello schermo: `None` fuori, `Some(ROOT)` sulla radice.
    fn hit(&self, screen: POINT) -> Option<(HTREEITEM, isize)> {
        // SAFETY: strutture locali scrivibili.
        unsafe {
            let mut h: TVHITTESTINFO = std::mem::zeroed();
            h.pt = screen;
            ScreenToClient(self.tree, &mut h.pt);
            let item = send(self.tree, TVM_HITTEST, 0, &mut h as *mut _ as isize);
            if item == 0 {
                return None;
            }
            Some((item, self.param_of(item)?))
        }
    }

    /// Dove finirebbe una voce lasciata qui: vicino ai bordi di un'altra si va prima o dopo, al
    /// centro di una cartella ci si entra.
    fn drop_place(&self) -> Option<(HTREEITEM, isize, Place)> {
        let (item, target) = self.hit(cursor())?;
        let extra = matches!(self.drag.get(), Drag::Extra(_));
        // Ognuno a casa sua: le connessioni fra le connessioni, i nodi di un plugin fra i suoi.
        let (folder, root) = match extra_slot(target) {
            Some(slot) if extra => {
                let Drag::Extra(from) = self.drag.get() else { return None };
                let same = { let s = self.slots.borrow(); s[from].plugin == s[slot].plugin };
                let n = self.extra_node(slot).filter(|n| same && (n.is('f') || n.is('m')))?;
                (n.is('f'), !n.is('m'))
            }
            None if !extra => (target >= 0 && self.book.borrow().as_ref().is_some_and(|b| b.nodes[target as usize].is_folder), target == ROOT || self.is_shared_root(target as usize)),
            _ => return None,
        };
        // SAFETY: il messaggio vuole la voce all'inizio del rettangolo che riempie.
        let part = unsafe {
            let mut r: RECT = std::mem::zeroed();
            *(&mut r as *mut RECT as *mut HTREEITEM) = item;
            send(self.tree, TVM_GETITEMRECT, 0, &mut r as *mut _ as isize);
            let mut p = cursor();
            ScreenToClient(self.tree, &mut p);
            (p.y - r.top) * 100 / (r.bottom - r.top).max(1)
        };
        let open = send(self.tree, TVM_GETITEMSTATE, item as usize, TVIS_EXPANDED as isize) as u32 & TVIS_EXPANDED != 0;
        let place = match part {
            _ if root => Place::Inside,
            ..25 if folder => Place::Before,
            // Sotto una cartella aperta c'è il suo contenuto: "dopo" non si capirebbe.
            76.. if folder && !open => Place::After,
            _ if folder => Place::Inside,
            ..50 => Place::Before,
            _ => Place::After,
        };
        Some((item, target, place))
    }

    fn show_drop(&self, place: Option<(HTREEITEM, Place)>) {
        let inside = place.filter(|p| p.1 == Place::Inside).map_or(0, |p| p.0);
        let beside = place.filter(|p| p.1 != Place::Inside);
        send(self.tree, TVM_SELECTITEM, TVGN_DROPHILITE as usize, inside);
        send(self.tree, TVM_SETINSERTMARK, beside.is_some_and(|p| p.1 == Place::After) as usize, beside.map_or(0, |p| p.0));
    }

    fn drop_extra(&self, slot: usize, target: isize, place: Place) {
        let Some(to) = extra_slot(target).filter(|t| *t != slot) else { return };
        let id = self.slots.borrow()[to].id.clone();
        let place = match place {
            Place::Before => "before",
            Place::Inside => "inside",
            Place::After => "after",
        };
        self.tell(slot, "move", &[&id, place]);
    }

    fn drop_node(&self, node: usize) {
        let Some((_, target, place)) = self.drop_place().filter(|d| d.1 >= ROOT) else { return };
        let to = usize::try_from(target).ok().filter(|t| self.is_shared(*t));
        match (self.is_shared(node), to) {
            (true, None) => return self.status("Le connessioni condivise restano sul server: non si spostano nel tuo file"),
            (false, Some(t)) => return self.share_node(node, t, place),
            _ => {}
        }
        if let Some(t) = to {
            let (from, into) = {
                let b = self.book.borrow();
                let Some(b) = b.as_ref() else { return };
                (b.nodes[node].parent, if place == Place::Inside { Some(t) } else { b.nodes[t].parent })
            };
            if into.is_none_or(|i| !self.allowed(i, MAY_EDIT)) || (from != into && !self.allowed(node, MAY_DELETE)) {
                return;
            }
        }
        let moved = {
            let mut book = self.book.borrow_mut();
            let Some(b) = book.as_mut() else { return };
            if target == ROOT {
                b.move_to(node, None, None)
            } else {
                let t = target as usize;
                if place == Place::Inside {
                    b.nodes[t].expanded |= t != node;
                    b.move_to(node, Some(t), None)
                } else {
                    b.move_beside(node, t, place == Place::Before)
                }
            }
        };
        if moved {
            self.changed();
            self.fill_tree();
            self.fill_props();
        }
    }

    // ---- Configurazione --------------------------------------------------------------------------

    fn fill_props(&self) {
        let mut cells: Vec<(Vec<u16>, Vec<u16>)> = Vec::new();
        let mut rows = Vec::new();
        if let (Some(b), Some(i)) = (self.book.borrow().as_ref(), self.current.get().filter(|c| !self.is_shared_root(*c))) {
            let collapsed = self.collapsed.borrow();
            let mut category = "";
            for p in PROPS.iter().filter(|p| p.applies(b, i)) {
                if p.category != category {
                    category = p.category;
                    let mark = if collapsed.contains(category) { "+" } else { "–" };
                    cells.push((wide(format!("{mark} {category}")), vec![0]));
                    rows.push(Row::Category(category));
                }
                if !collapsed.contains(category) {
                    let inherited = if p.from_folder(b, i) { "  (dalla cartella)" } else { "" };
                    cells.push((wide(format!("    {}", p.label(b, i))), wide(p.display(b, i) + inherited)));
                    rows.push(Row::Prop(p));
                }
            }
        }
        if let Some((_, n)) = self.chosen_extra().filter(|(_, n)| !n.data.is_empty()) {
            cells.push((wide(format!("– {}", n.text)), vec![0]));
            rows.push(Row::Fixed);
            for (k, v) in &n.data {
                cells.push((wide(format!("    {k}")), wide(v)));
                rows.push(Row::Fixed);
            }
        }
        *self.rows.borrow_mut() = rows;
        let top = send(self.list, LVM_GETTOPINDEX, 0, 0);
        let selected = send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        send(self.list, WM_SETREDRAW, 0, 0);
        send(self.list, LVM_DELETEALLITEMS, 0, 0);
        for (n, (label, value)) in cells.iter().enumerate() {
            // SAFETY: struttura azzerata; i testi vivono oltre le chiamate.
            let mut it: LVITEMW = unsafe { std::mem::zeroed() };
            it.mask = LVIF_TEXT;
            it.iItem = n as i32;
            it.pszText = label.as_ptr() as _;
            send(self.list, LVM_INSERTITEMW, 0, &it as *const _ as isize);
            it.iSubItem = 1;
            it.pszText = value.as_ptr() as _;
            send(self.list, LVM_SETITEMW, 0, &it as *const _ as isize);
        }
        if !cells.is_empty() {
            send(self.list, LVM_ENSUREVISIBLE, cells.len() - 1, 0);
            send(self.list, LVM_ENSUREVISIBLE, (top.max(0) as usize).min(cells.len() - 1), 0);
        }
        if selected >= 0 && (selected as usize) < cells.len() {
            self.select_row(selected as usize);
        }
        send(self.list, WM_SETREDRAW, 1, 0);
        self.show_help(selected);
    }

    fn select_row(&self, row: usize) {
        // SAFETY: struttura azzerata.
        let mut it: LVITEMW = unsafe { std::mem::zeroed() };
        it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        it.state = it.stateMask;
        send(self.list, LVM_SETITEMSTATE, row, &it as *const _ as isize);
    }

    fn show_help(&self, row: isize) {
        let text = match self.rows.borrow().get(row as usize) {
            Some(Row::Prop(p)) => {
                let label = match (self.book.borrow().as_ref(), self.current.get()) {
                    (Some(b), Some(i)) => p.label(b, i),
                    _ => p.label,
                };
                format!("{label}\n{}", p.help)
            },
            _ => String::new(),
        };
        set_text(self.help, &text);
    }

    fn click_row(&self, row: usize) {
        let category = match self.rows.borrow().get(row) {
            Some(Row::Category(c)) => Some(*c),
            _ => None,
        };
        match category {
            Some(c) => {
                {
                    let mut set = self.collapsed.borrow_mut();
                    if !set.remove(c) {
                        set.insert(c);
                    }
                }
                self.fill_props();
            }
            None => self.begin_edit(row),
        }
    }

    fn begin_edit(&self, row: usize) {
        self.end_edit(true);
        let Some(node) = self.current.get() else { return };
        let Some(Row::Prop(prop)) = self.rows.borrow().get(row).map(|r| match r {
            Row::Prop(p) => Row::Prop(p),
            Row::Category(c) => Row::Category(c),
            Row::Fixed => Row::Fixed,
        }) else { return };
        if !self.allowed(node, MAY_EDIT) {
            return;
        }
        let password = matches!(prop.edit, Edit::Password);
        // Chi non può leggerla può comunque scriverne una nuova.
        let blind = password && self.is_shared(node) && self.shared_off(node).contains(&COPY_PASSWORD);
        if password && !blind && self.wait_secret(node, true, After::Edit(row)) {
            return;
        }
        let value = {
            let b = self.book.borrow();
            let Some(b) = b.as_ref() else { return };
            match prop.edit {
                Edit::Password if blind => {
                    self.status("Non puoi leggere la password attuale: scrivine una nuova o lascia vuoto");
                    String::new()
                }
                Edit::Password => match b.password(node) {
                    Ok(p) => p,
                    Err(e) => {
                        self.status(&e.to_string());
                        return;
                    }
                },
                _ => prop.value(b, node),
            }
        };
        if prop.key == SSH_KEY && value.is_empty() {
            return self.browse_key(node);
        }
        // SAFETY: strutture locali; finestre create e possedute da `main`.
        unsafe {
            let mut r = RECT { left: LVIR_BOUNDS as i32, top: 1, right: 0, bottom: 0 };
            send(self.list, LVM_GETSUBITEMRECT, row, &mut r as *mut _ as isize);
            MapWindowPoints(self.list, self.main, &mut r as *mut _ as *mut POINT, 2);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let mut values = Vec::new();
            let hwnd = if prop.choices().is_empty() {
                let kind = match prop.edit {
                    Edit::Password => ES_PASSWORD,
                    Edit::Port => ES_NUMBER,
                    _ => 0,
                };
                let e = child(self.main, "EDIT", "", WS_BORDER | (ES_AUTOHSCROLL | kind) as u32, 0, ID_EDITOR);
                send(e, WM_SETFONT, self.font.get() as usize, 0);
                if matches!(prop.edit, Edit::Password) {
                    send(e, EM_SETPASSWORDCHAR, '•' as usize, 0);
                }
                set_text(e, &value);
                send(e, EM_SETSEL, 0, -1);
                SetWindowPos(e, HWND_TOP, r.left, r.top - 1, w, h + 2, SWP_SHOWWINDOW);
                e
            } else {
                let c = child(self.main, "COMBOBOX", "", CBS_DROPDOWNLIST as u32 | WS_VSCROLL, 0, ID_EDITOR);
                send(c, WM_SETFONT, self.font.get() as usize, 0);
                let mut options: Vec<(String, String)> = prop.choices().iter().map(|(k, l)| (k.to_string(), l.to_string())).collect();
                // Un valore che non conosciamo resta selezionabile, così non si perde.
                if !options.iter().any(|(k, _)| k.eq_ignore_ascii_case(&value)) {
                    options.push((value.clone(), value.clone()));
                }
                for (_, l) in &options {
                    send(c, CB_ADDSTRING, 0, wide(l).as_ptr() as isize);
                }
                let pos = options.iter().position(|(k, _)| k.eq_ignore_ascii_case(&value)).unwrap_or(0);
                send(c, CB_SETCURSEL, pos, 0);
                values = options.into_iter().map(|(k, _)| k).collect();
                SetWindowPos(c, HWND_TOP, r.left, r.top - 1, w, self.px(260), SWP_SHOWWINDOW);
                c
            };
            *self.editor.borrow_mut() = Some(Editor { hwnd, node, prop, values });
            SetFocus(hwnd);
            if !prop.choices().is_empty() {
                send(hwnd, CB_SHOWDROPDOWN, 1, 0);
            }
        }
    }

    fn end_edit(&self, keep: bool) {
        // Togliendo l'editor prima di distruggerlo, la sua perdita di focus non rientra qui.
        let Some(ed) = self.editor.borrow_mut().take() else { return };
        let value = if ed.values.is_empty() {
            text_of(ed.hwnd)
        } else {
            let n = send(ed.hwnd, CB_GETCURSEL, 0, 0).max(0) as usize;
            ed.values[n].clone()
        };
        // SAFETY: finestra creata da begin_edit.
        unsafe { DestroyWindow(ed.hwnd) };
        if keep {
            self.apply(ed.node, ed.prop, &value);
        }
        self.drop_secret(ed.node);
    }

    fn apply(&self, node: usize, prop: &Prop, value: &str) {
        let unread = matches!(prop.edit, Edit::Password) && value.is_empty() && self.is_shared(node) && self.book.borrow().as_ref().is_some_and(|b| b.password(node).is_err());
        if unread || !self.allowed(node, MAY_EDIT) {
            return;
        }
        let r = match self.book.borrow_mut().as_mut() {
            Some(b) => props::apply(b, node, prop, value),
            None => return,
        };
        match r {
            Ok(false) => {}
            Ok(true) => {
                self.changed();
                self.update_item(node);
                self.fill_props();
                if matches!(prop.key, "Hostname" | "Port" | "Protocol") {
                    self.check_servers(Some(node), false);
                }
                if prop.key == plan::CHECK {
                    self.fill_tree();
                    self.check_servers(Some(node), false);
                }
                if prop.key == SSH_KEY && !value.is_empty() {
                    if let Err(e) = launch::check_key(value) {
                        self.report(Err(e));
                    }
                }
            }
            Err(e) => self.status(&e),
        }
    }

    fn selected_prop(&self) -> Option<&'static Prop> {
        let row = send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        match self.rows.borrow().get(row as usize) {
            Some(Row::Prop(p)) => Some(p),
            _ => None,
        }
    }

    fn browse_key(&self, node: usize) {
        let picked = rfd::FileDialog::new().set_title("Chiave privata SSH").add_filter("Chiavi di PuTTY", &["ppk"]).add_filter("Tutti i file", &["*"]).pick_file();
        if let (Some(file), Some(prop)) = (picked, PROPS.iter().find(|p| p.key == SSH_KEY)) {
            self.apply(node, prop, &file.display().to_string());
        }
    }

    fn inherit_all(&self) {
        let (Some(prop), Some(node)) = (self.selected_prop(), self.current.get()) else { return };
        if !self.allowed(node, MAY_EDIT) {
            return;
        }
        let name = self.book.borrow().as_ref().map_or(String::new(), |b| b.get(node, "Name").to_owned());
        let what = prop.inherited_label();
        let q = format!("Tutto il contenuto della cartella \"{name}\" userà il valore della cartella per: {what}.\n\nContinuare?");
        if message(self.main, &q, MB_ICONQUESTION | MB_YESNO) != IDYES {
            return;
        }
        let count = self.book.borrow_mut().as_mut().map_or(0, |b| props::inherit_all(b, node, prop));
        self.changed();
        self.fill_tree();
        self.status(&format!("{count} connessioni ora ereditano: {what}"));
    }

    /// Copia il comando che fa accettare la chiave al server.
    fn copy_authorize(&self) {
        let key = match (self.book.borrow().as_ref(), self.current.get()) {
            (Some(b), Some(i)) => plan::ssh_key(b, i),
            _ => return,
        };
        let r = key
            .ok_or_else(|| "Scegli prima la chiave SSH nella configurazione".to_owned())
            .and_then(|k| launch::check_key(&k))
            .and_then(|text| plan::authorize_command(&text))
            .and_then(|c| win::set_clipboard(self.main, &c, false).map_err(|e| e.to_string()))
            .map(|_| "Comando copiato: incollalo nel terminale del server per autorizzare la chiave".into());
        self.report(r);
    }

    fn toggle_inherit(&self) {
        let row = send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        let key = match self.rows.borrow().get(row as usize) {
            Some(Row::Prop(p)) => p.attr(),
            _ => return,
        };
        if self.current.get().is_some_and(|c| !self.allowed(c, MAY_EDIT)) {
            return;
        }
        if let (Some(b), Some(i)) = (self.book.borrow_mut().as_mut(), self.current.get()) {
            let on = b.inherits(i, key);
            b.set_inherit(i, key, !on);
        }
        self.changed();
        self.fill_props();
    }

    fn props_menu(&self) {
        let Some(p) = self.selected_prop() else { return };
        let (mut entries, mut on) = (Vec::new(), false);
        if let (Some(b), Some(i)) = (self.book.borrow().as_ref(), self.current.get()) {
            if p.key == SSH_KEY {
                entries.push((BROWSE_KEY, "Scegli il file..."));
            }
            // Nome e host sono propri di ogni connessione; il controllo segue già la cartella.
            if !matches!(p.key, "Name" | "Hostname" | plan::CHECK) {
                if b.nodes[i].parent.is_some() && b.nodes[i].parent != b.shared {
                    entries.push((INHERIT, "Eredita dalla cartella"));
                    on = b.inherits(i, p.attr());
                }
                if b.nodes[i].is_folder {
                    entries.push((INHERIT_ALL, "Usa per tutto il contenuto della cartella..."));
                }
            }
        }
        if !entries.is_empty() {
            self.track(&entries, &[], if on { INHERIT } else { 0 }, None);
        }
    }

    // ---- Sessioni ----------------------------------------------------------------------------------

    fn connect(&self, node: usize, always_new: bool) {
        self.end_edit(true);
        let open = self.sessions.borrow().iter().position(|s| s.node == Some(node));
        if let Some(n) = open.filter(|_| !always_new) {
            self.show_tab(n, true);
            let ended = !self.sessions.borrow()[n].is_live();
            if ended {
                self.reconnect(n);
            }
            return;
        }
        let info = {
            let b = self.book.borrow();
            let Some(b) = b.as_ref() else { return };
            if b.nodes[node].is_folder {
                return;
            }
            // Il browser ha una finestra propria.
            let web = matches!(plan::kind_of(b, node), Some(Kind::Web(_)) | None);
            plan::check_address(b, node).map(|_| (b.get(node, "Name").to_owned(), web))
        };
        let (title, web) = match info {
            Ok(i) => i,
            Err(e) => return self.report(Err(e)),
        };
        if web {
            return self.connect_window(node, false);
        }
        let pane = child(self.main, "ImsRemoteBookPane", "", WS_CLIPCHILDREN, 0, 0);
        let session = Session { node: Some(node), extra: None, title, pane, content: Content::Ended("Connessione in corso...".into()), resized: None };
        let n = {
            let mut s = self.sessions.borrow_mut();
            s.push(session);
            s.len() - 1
        };
        self.sync_tabs();
        self.layout();
        self.show_tab(n, false);
        self.reconnect(n);
        self.update_item(node);
    }

    /// Avvia (o riavvia) la sessione della scheda `n`.
    fn reconnect(&self, n: usize) {
        let Some((Some(node), pane, title)) = self.sessions.borrow().get(n).map(|s| (s.node, s.pane, s.title.clone())) else { return };
        if self.wait_secret(node, false, After::Reconnect(pane)) {
            return;
        }
        let old = std::mem::replace(&mut self.sessions.borrow_mut()[n].content, Content::Ended("Connessione in corso...".into()));
        if let Content::Rdp(r) = &old {
            // SAFETY: finestra nostra.
            unsafe { ShowWindow(r.hwnd, SW_HIDE) };
        }
        let mut old = Session { node: None, extra: None, title: String::new(), pane: null_mut(), content: old, resized: None };
        old.close();
        self.closing.borrow_mut().push((old, Instant::now()));
        // SAFETY: riquadro nostro.
        unsafe { InvalidateRect(pane, null(), 1) };
        self.pane_button(pane, false);
        self.busy.set(true);
        let result = {
            let (book, settings) = (self.book.borrow(), self.settings.borrow());
            match book.as_ref() {
                Some(b) => session::start(b, node, &settings, pane, self.main, self.dpi.get(), WM_SESSION),
                None => Err("Nessun file aperto".into()),
            }
        };
        self.busy.set(false);
        let Some(n) = self.sessions.borrow().iter().position(|s| s.pane == pane) else { return };
        match result {
            Ok((content, note)) => {
                {
                    let mut s = self.sessions.borrow_mut();
                    s[n].content = content;
                }
                self.fit(n);
                self.status(&format!("{title}{note}"));
                if self.active.get() == Some(n) {
                    self.focus_session(n);
                }
            }
            Err(e) => {
                self.status(&e);
                self.sessions.borrow_mut()[n].content = Content::Ended(e);
                self.pane_button(pane, true);
            }
        }
        self.redraw_tabs();
    }

    /// Il pulsante "Riconnetti" compare solo nelle schede con la sessione finita.
    fn pane_button(&self, pane: HWND, show: bool) {
        // SAFETY: finestre nostre.
        unsafe {
            let b = GetDlgItem(pane, RECONNECT as i32);
            if show && b.is_null() {
                let b = child(pane, "BUTTON", "Riconnetti", WS_VISIBLE, 0, RECONNECT);
                send(b, WM_SETFONT, self.font.get() as usize, 0);
                self.place_pane_button(pane);
            } else if !show && !b.is_null() {
                DestroyWindow(b);
            }
            InvalidateRect(pane, null(), 1);
        }
    }

    fn place_pane_button(&self, pane: HWND) {
        // SAFETY: finestre nostre.
        unsafe {
            let b = GetDlgItem(pane, RECONNECT as i32);
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(pane, &mut r);
            if !b.is_null() {
                SetWindowPos(b, null_mut(), (r.right - self.px(120)) / 2, self.px(150), self.px(120), self.px(30), SWP_NOZORDER);
            }
        }
    }

    fn fit(&self, n: usize) {
        // SetWindowPos sul controllo RDP è sincrono ma non rientra nei nostri dati.
        if let Some(s) = self.sessions.borrow_mut().get_mut(n) {
            s.fit();
        }
    }

    fn focus_session(&self, n: usize) {
        if let Ok(s) = self.sessions.try_borrow() {
            if let Some(s) = s.get(n) {
                s.focus();
            }
        }
    }

    fn is_rdp(&self, node: usize) -> bool {
        self.book.borrow().as_ref().is_some_and(|b| !b.nodes[node].is_folder && plan::kind_of(b, node) == Some(Kind::Rdp))
    }

    fn transfer(&self, node: usize) {
        if self.wait_secret(node, false, After::Transfer) {
            return;
        }
        let r = match self.book.borrow().as_ref() {
            Some(b) => launch::transfer(b, node, &self.settings.borrow()),
            None => return,
        };
        self.report(r);
    }

    fn connect_window(&self, node: usize, all_monitors: bool) {
        self.end_edit(true);
        if self.wait_secret(node, false, After::Window(all_monitors)) {
            return;
        }
        let r = {
            let (book, settings) = (self.book.borrow(), self.settings.borrow());
            let Some(b) = book.as_ref() else { return };
            launch::connect(b, node, &settings, all_monitors)
        };
        self.report(r);
    }

    /// Riallinea il controllo a schede con l'elenco delle sessioni.
    fn sync_tabs(&self) {
        let titles: Vec<Vec<u16>> = self.sessions.borrow().iter().map(|s| wide(&s.title)).collect();
        send(self.tabs, TCM_DELETEALLITEMS, 0, 0);
        for (n, t) in titles.iter().enumerate() {
            // SAFETY: struttura azzerata; il testo vive oltre la chiamata.
            let mut it: TCITEMW = unsafe { std::mem::zeroed() };
            it.mask = TCIF_TEXT;
            it.pszText = t.as_ptr() as _;
            send(self.tabs, TCM_INSERTITEMW, n, &it as *const _ as isize);
        }
        if let Some(a) = self.active.get() {
            send(self.tabs, TCM_SETCURSEL, a, 0);
        }
    }

    fn redraw_tabs(&self) {
        // SAFETY: finestra nostra.
        unsafe { InvalidateRect(self.tabs, null(), 1) };
    }

    fn show_tab(&self, n: usize, focus: bool) {
        let panes: Vec<HWND> = self.sessions.borrow().iter().map(|s| s.pane).collect();
        if n >= panes.len() {
            return;
        }
        self.active.set(Some(n));
        send(self.tabs, TCM_SETCURSEL, n, 0);
        // Con un clic la barra si è già disegnata prima di avvisarci, con la scheda di prima in evidenza.
        self.redraw_tabs();
        // SAFETY: riquadri nostri. Prima si mostra il nuovo, poi si nascondono gli altri: niente sfarfallio.
        unsafe {
            ShowWindow(panes[n], SW_SHOW);
            for (i, p) in panes.iter().enumerate() {
                if i != n {
                    ShowWindow(*p, SW_HIDE);
                }
            }
        }
        self.fit(n);
        self.repaint.set(REPAINT);
        let (node, extra) = { let s = self.sessions.borrow(); (s[n].node, s[n].extra) };
        match (node, extra) {
            (Some(node), _) if self.current.get() != Some(node) => self.select(node),
            (_, Some(slot)) if self.current.get().is_some() || self.extra.get() != Some(slot) => self.select_extra(slot),
            _ => {}
        }
        if focus {
            self.focus_session(n);
        }
    }

    fn close_tab(&self, n: usize) {
        if n >= self.sessions.borrow().len() {
            return;
        }
        let mut s = self.sessions.borrow_mut().remove(n);
        let node = s.node;
        // SAFETY: riquadro nostro.
        unsafe {
            if IsChild(s.pane, GetFocus()) != 0 {
                SetFocus(self.tree);
            }
            ShowWindow(s.pane, SW_HIDE);
        }
        s.close();
        self.closing.borrow_mut().push((s, Instant::now()));
        let left = self.sessions.borrow().len();
        let active = match self.active.get() {
            _ if left == 0 => None,
            Some(a) if a > n => Some(a - 1),
            a => a.map(|a| a.min(left - 1)),
        };
        self.active.set(active);
        self.sync_tabs();
        self.layout();
        if let Some(a) = active {
            self.show_tab(a, false);
        }
        if let Some(node) = node {
            self.update_item(node);
        }
    }

    fn close_all(&self) {
        // Il conteggio va letto prima: close_tab modifica l'elenco.
        let count = self.sessions.borrow().len();
        for n in (0..count).rev() {
            self.close_tab(n);
        }
    }

    fn tick(&self) {
        let count = self.sessions.borrow().len();
        let mut closed = Vec::new();
        for n in 0..count {
            self.busy.set(true);
            let change = {
                let mut s = self.sessions.borrow_mut();
                s[n].poll(self.active.get() == Some(n), self.dpi.get())
            };
            self.busy.set(false);
            match change {
                Change::None => {}
                Change::Closed => closed.push(n),
                Change::Failed => {
                    let pane = self.sessions.borrow()[n].pane;
                    self.pane_button(pane, true);
                    self.redraw_tabs();
                }
                Change::Embedded => {
                    self.repaint.set(REPAINT);
                    // SAFETY: semplice interrogazione.
                    let front = unsafe { GetForegroundWindow() } == self.main;
                    if front && self.active.get() == Some(n) && self.editor.borrow().is_none() && send(self.tree, TVM_GETEDITCONTROL, 0, 0) == 0 {
                        self.focus_session(n);
                    }
                }
            }
        }
        for n in closed.into_iter().rev() {
            self.close_tab(n);
        }
        self.plugins_tick();
        self.shared_tick();
        self.check_tick();
        let left = self.repaint.get();
        self.repaint.set(left.saturating_sub(1));
        if left == REPAINT || left == 1 {
            // Un terminale di un altro processo, rimasto nascosto, ridisegna solo ciò che gli viene
            // chiesto; lo si fa qui, quando il cambio di scheda è già sullo schermo. La
            // seconda volta è per le console, che si ridimensionano con comodo.
            let pane = self.active.get().and_then(|a| self.sessions.borrow().get(a).map(|s| s.pane));
            if let Some(p) = pane {
                // SAFETY: riquadro nostro.
                unsafe { RedrawWindow(p, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN) };
            }
        }
        if self.relayout.take() {
            self.layout();
        }
        // Il controllo RDP va distrutto solo a disconnessione avvenuta.
        let done: Vec<Session> = {
            let mut list = self.closing.borrow_mut();
            let mut done = Vec::new();
            let mut k = 0;
            while k < list.len() {
                if list[k].0.finished() || list[k].1.elapsed() > Duration::from_secs(5) {
                    let mut s = list.remove(k).0;
                    if !s.finished() {
                        s.kill();
                    }
                    done.push(s);
                } else {
                    k += 1;
                }
            }
            done
        };
        for s in done {
            let pane = s.pane;
            drop(s);
            // SAFETY: riquadro nostro, non più in elenco.
            unsafe { DestroyWindow(pane) };
        }
    }

    fn tab_rect(&self, n: usize) -> RECT {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        send(self.tabs, TCM_GETITEMRECT, n, &mut r as *mut _ as isize);
        r
    }

    /// Scheda sotto il puntatore, e se il puntatore è sulla sua ✕.
    fn tab_at(&self, screen: POINT) -> Option<(usize, bool)> {
        let mut h = TCHITTESTINFO { pt: screen, flags: 0 };
        // SAFETY: `h` è scrivibile.
        unsafe { ScreenToClient(self.tabs, &mut h.pt) };
        let n = send(self.tabs, TCM_HITTEST, 0, &mut h as *mut _ as isize);
        (n >= 0).then(|| (n as usize, h.pt.x > self.tab_rect(n as usize).right - self.px(20)))
    }

    unsafe fn draw_tab(&self, d: &DRAWITEMSTRUCT) {
        let n = d.itemID as usize;
        let Some((title, live)) = self.sessions.borrow().get(n).map(|s| (wide(&s.title), s.is_live())) else { return };
        let active = self.active.get() == Some(n);
        let (back, front) = if active { (COLOR_WINDOW, COLOR_WINDOWTEXT) } else { (COLOR_3DLIGHT, COLOR_BTNTEXT) };
        FillRect(d.hDC, &d.rcItem, GetSysColorBrush(back));
        SetBkMode(d.hDC, TRANSPARENT as i32);
        SetTextColor(d.hDC, GetSysColor(if live || active { front } else { COLOR_GRAYTEXT }));
        let old = SelectObject(d.hDC, if active { self.bold.get() } else { self.font.get() });
        let mut r = d.rcItem;
        r.left += self.px(8);
        r.right -= self.px(20);
        DrawTextW(d.hDC, title.as_ptr(), -1, &mut r, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        r.left = r.right;
        r.right = d.rcItem.right;
        DrawTextW(d.hDC, wide("×").as_ptr(), -1, &mut r, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        SelectObject(d.hDC, old);
    }

    // ---- Comandi ----------------------------------------------------------------------------------

    /// Mostra un menu contestuale; `off` elenca le voci disattivate, `tick` quella spuntata.
    fn track(&self, entries: &[(u16, &str)], off: &[u16], tick: u16, check: Option<(u16, bool)>) {
        // SAFETY: menu creato e distrutto qui.
        unsafe {
            let m = popup(entries);
            if let Some((tick, now)) = check {
                let list: Vec<(u16, &str)> = props::CHECKS.iter().enumerate().map(|(n, (_, l))| (HOST_DEFAULT + n as u16, *l)).collect();
                AppendMenuW(m, MF_SEPARATOR, 0, null());
                AppendMenuW(m, if now { MF_STRING } else { MF_GRAYED }, CHECK_HOST as usize, wide("Controlla adesso se risponde").as_ptr());
                AppendMenuW(m, MF_POPUP, popup(&list) as usize, wide("Controllo di raggiungibilità").as_ptr());
                CheckMenuItem(m, tick as u32, MF_BYCOMMAND | MF_CHECKED);
            }
            for id in off {
                EnableMenuItem(m, *id as u32, MF_BYCOMMAND | MF_GRAYED);
            }
            if tick != 0 {
                CheckMenuItem(m, tick as u32, MF_BYCOMMAND | MF_CHECKED);
            }
            let p = cursor();
            let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, self.main, null());
            DestroyMenu(m);
            if id != 0 {
                self.command(id as u16);
            }
        }
    }

    fn shared_menu(&self) {
        let end = [(0, ""), (SHARED_OUT, "Togli le connessioni condivise...")];
        let mut all = if self.shared_online() {
            vec![
                (NEW, "Nuova connessione"), (NEW_FOLDER, "Nuova cartella"), (SORT, "Ordina per nome, A-Z"), (SORT_DOWN, "Ordina per nome, Z-A"),
                (SHARE_ALL, "Copia qui tutte le connessioni del mio file..."), (0, ""), (SHARED_REFRESH, "Aggiorna"), (SHARED_PASSWORD, "Cambia la mia password..."),
            ]
        } else {
            vec![(SHARED_IN, "Entra...")]
        };
        if self.shared_online() && self.shared_is_admin() {
            all.push((SHARED_ADMIN, "Gestione utenti e permessi"));
        }
        all.extend(end);
        let mut off = self.current.get().map_or(Vec::new(), |c| self.shared_off(c));
        if off.contains(&NEW) {
            off.push(SHARE_ALL);
        }
        self.track(&all, &off, 0, None);
    }

    fn tree_menu(&self) {
        if self.current.get().is_some_and(|c| self.is_shared_root(c)) {
            return self.shared_menu();
        }
        // Il controllo non si propone dove non c'è nulla da controllare: (voce scelta, controllabile).
        let general = self.settings.borrow().check;
        let check = match (self.book.borrow().as_ref(), self.current.get()) {
            (Some(b), Some(i)) if general != CheckMode::Off && (b.nodes[i].is_folder || plan::probe_target(b, i).is_some()) => {
                let own = plan::check_choice(b, i).0.filter(|_| !plan::check_choice(b, i).1);
                let tick = HOST_DEFAULT + props::CHECKS.iter().position(|(k, _)| *k == own.map_or("", |m| m.key())).unwrap_or(0) as u16;
                Some((tick, b.nodes[i].is_folder || plan::check_mode(b, i, general) != CheckMode::Off))
            }
            _ => None,
        };
        let connection = matches!((self.book.borrow().as_ref(), self.current.get()), (Some(b), Some(i)) if !b.nodes[i].is_folder);
        let rdp = self.current.get().is_some_and(|i| self.is_rdp(i));
        let edit = [(NEW, "Nuova connessione"), (NEW_FOLDER, "Nuova cartella"), (DUPLICATE, "Duplica"), (RENAME, "Rinomina"), (DELETE, "Elimina")];
        let order = [(0, ""), (SORT, "Ordina per nome, A-Z"), (SORT_DOWN, "Ordina per nome, Z-A"), (MOVE_UP, "Sposta su\tCtrl+Su"), (MOVE_DOWN, "Sposta giù\tCtrl+Giù")];
        if connection {
            let mut all = vec![(CONNECT, "Connetti"), (CONNECT_NEW, "Connetti in un'altra scheda"), (CONNECT_WINDOW, "Connetti in una finestra separata")];
            if rdp {
                all.push((CONNECT_MONITORS, "Connetti su tutti i monitor"));
            }
            let (ssh, rustdesk, key) = match (self.book.borrow().as_ref(), self.current.get()) {
                (Some(b), Some(i)) => (plan::is_ssh(b, i), plan::kind_of(b, i) == Some(Kind::RustDesk), plan::ssh_key(b, i).is_some()),
                _ => (false, false, false),
            };
            if ssh || rustdesk {
                all.push((TRANSFER, "Trasferisci file"));
            }
            all.push((0, ""));
            all.extend(edit);
            all.extend(order);
            all.extend([(0, ""), (COPY_HOST, "Copia host"), (COPY_USER, "Copia utente"), (COPY_PASSWORD, "Copia password")]);
            if ssh && key {
                all.push((COPY_AUTHORIZE, "Copia comando per autorizzare la chiave"));
            }
            let off = self.current.get().map_or(Vec::new(), |c| self.shared_off(c));
            self.track(&all, &off, 0, check);
        } else {
            let mut all = edit.to_vec();
            all.extend(order);
            let off = self.current.get().map_or(vec![DUPLICATE, RENAME, DELETE, MOVE_UP, MOVE_DOWN], |c| self.shared_off(c));
            self.track(&all, &off, 0, check);
        }
    }

    fn menu_state(&self) {
        let (file, (hidden, right)) = (self.settings.borrow().rdp_file, self.bar());
        let (check, every) = (self.settings.borrow().check, self.settings.borrow().check_every);
        let modes = [(CHECK_MANUAL, CheckMode::Manual), (CHECK_OFF, CheckMode::Off)];
        let times = CHECK_TIMES.iter().map(|(id, m, _)| (*id, *m == every && check == CheckMode::Auto));
        let all = [(RDP_FILE, file), (BAR_HIDE, hidden), (BAR_SIDE, right)].into_iter().chain(modes.map(|(id, m)| (id, m == check))).chain(times);
        for (id, on) in all {
            // SAFETY: menu della nostra finestra.
            unsafe { CheckMenuItem(GetMenu(self.main), id as u32, if on { MF_CHECKED } else { MF_UNCHECKED }) };
        }
    }

    fn set_bar(&self, hidden: bool, right: bool) {
        self.end_edit(true);
        {
            let mut s = self.settings.borrow_mut();
            (s.bar_hidden, s.bar_right) = (hidden, right);
        }
        self.menu_state();
        self.layout();
        self.save_settings();
        // Il focus non deve restare su un controllo nascosto.
        match self.active.get() {
            Some(a) if hidden => self.focus_session(a),
            // SAFETY: finestre nostre.
            _ => unsafe {
                SetFocus(if hidden { self.main } else { self.tree });
            },
        }
    }

    fn insert_node(&self, make: impl FnOnce(&mut Book, Option<usize>) -> usize) {
        self.end_edit(true);
        let folder = self.book.borrow().as_ref().and_then(|b| self.current.get().and_then(|c| if b.nodes[c].is_folder { Some(c) } else { b.nodes[c].parent }));
        if folder.is_some_and(|f| !self.allowed(f, MAY_EDIT)) {
            return;
        }
        let node = {
            let mut book = self.book.borrow_mut();
            let Some(b) = book.as_mut() else { return self.status("Apri prima un file di connessioni") };
            if let Some(f) = folder {
                b.nodes[f].expanded = true;
            }
            make(b, folder)
        };
        self.current.set(Some(node));
        self.changed();
        if self.is_filtered() {
            set_text(self.search, ""); // la notifica ricostruisce l'albero
        } else {
            self.fill_tree();
        }
        self.fill_props();
        self.rename();
    }

    fn rename(&self) {
        let extra = self.chosen_extra().filter(|(_, n)| n.is('r')).map(|(slot, _)| self.slots.borrow()[slot].item);
        let item = self.current.get().and_then(|c| self.items.borrow().get(&c).copied()).or(extra);
        if let Some(h) = item {
            // SAFETY: finestra nostra.
            unsafe { SetFocus(self.tree) };
            send(self.tree, TVM_EDITLABELW, 0, h);
        }
    }

    fn delete(&self) {
        if let Some((slot, _)) = self.chosen_extra() {
            return self.tell(slot, "delete", &[]);
        }
        let Some(node) = self.current.get().filter(|c| !self.is_shared_root(*c)) else { return };
        if !self.allowed(node, MAY_DELETE) {
            return;
        }
        let question = {
            let b = self.book.borrow();
            let Some(b) = b.as_ref() else { return };
            let inside = b.order().into_iter().filter(|i| b.is_inside(*i, node) && !b.nodes[*i].is_folder).count();
            let name = b.get(node, "Name");
            if b.nodes[node].is_folder { format!("Eliminare la cartella \"{name}\" e le {inside} connessioni che contiene?") } else { format!("Eliminare la connessione \"{name}\"?") }
        };
        if message(self.main, &question, MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2) != IDYES {
            return;
        }
        self.end_edit(false);
        let gone: Vec<usize> = {
            let (b, s) = (self.book.borrow(), self.sessions.borrow());
            let b = b.as_ref().unwrap();
            (0..s.len()).filter(|n| s[*n].node.is_some_and(|i| b.is_inside(i, node))).collect()
        };
        for n in gone.into_iter().rev() {
            self.close_tab(n);
        }
        let parent = {
            let mut b = self.book.borrow_mut();
            let b = b.as_mut().unwrap();
            b.remove(node);
            b.nodes[node].parent
        };
        self.current.set(parent);
        self.changed();
        self.fill_tree();
        self.fill_props();
    }

    fn set_all_expanded(&self, on: bool) {
        if let Some(b) = self.book.borrow_mut().as_mut() {
            b.nodes.iter_mut().for_each(|n| n.expanded = on);
        }
        if !on {
            // Aprire tutto si ferma alle connessioni: per un plugin può voler dire collegarsi ovunque.
            self.slots.borrow_mut().iter_mut().for_each(|s| s.open = false);
        }
        self.fill_tree();
    }

    fn copy(&self, key: &str) {
        if let Some(c) = self.current.get().filter(|_| key == "Password") {
            if self.wait_secret(c, true, After::Copy) {
                return;
            }
        }
        let value = match (self.book.borrow().as_ref(), self.current.get()) {
            (Some(b), Some(i)) if key == "Password" => b.password(i).map_err(|e| e.to_string()),
            (Some(b), Some(i)) => Ok(b.get(i, key).to_owned()),
            _ => return,
        };
        self.report(value.and_then(|v| win::set_clipboard(self.main, &v, key == "Password").map_err(|e| e.to_string())).map(|_| "Copiato".into()));
    }

    fn command(&self, id: u16) {
        let current = self.current.get();
        let active = self.active.get();
        match id {
            OPEN => {
                let picked = rfd::FileDialog::new().add_filter("Connessioni mRemoteNG", &["xml"]).pick_file();
                if let Some(p) = picked {
                    self.open(p);
                }
            }
            SAVE => {
                self.save();
            }
            RELOAD => {
                let p = self.path.borrow().clone();
                if let Some(p) = p {
                    self.open(p);
                }
            }
            // SAFETY: messaggio alla nostra finestra.
            EXIT => unsafe {
                PostMessageW(self.main, WM_CLOSE, 0, 0);
            },
            CONNECT | CONNECT_NEW => {
                if let Some(c) = current {
                    self.connect(c, id == CONNECT_NEW);
                } else if let Some((slot, node)) = self.chosen_extra() {
                    if node.is('t') {
                        self.open_table(slot, &node);
                    }
                    self.tell(slot, "open", &[]);
                }
            }
            CONNECT_WINDOW => {
                if let Some(c) = current {
                    self.connect_window(c, false);
                }
            }
            CONNECT_MONITORS => match current {
                Some(c) if self.is_rdp(c) => self.connect_window(c, true),
                _ => self.status("Scegli prima una connessione RDP"),
            },
            RECONNECT => {
                if let Some(a) = active {
                    self.reconnect(a);
                }
            }
            FULLSCREEN => {
                let sessions = self.sessions.borrow();
                if let Some(Content::Rdp(r)) = active.and_then(|a| sessions.get(a)).map(|s| &s.content) {
                    r.full_screen();
                }
                if let Some(s) = active.and_then(|a| sessions.get(a)) {
                    if let Content::RustDesk(r) = &s.content {
                        r.bring_back(s.pane);
                    }
                }
            }
            CLOSE_TAB => {
                if let Some(a) = active {
                    self.close_tab(a);
                }
            }
            CLOSE_OTHERS => {
                if let Some(a) = active {
                    let count = self.sessions.borrow().len();
                    for n in (0..count).rev().filter(|n| *n != a) {
                        self.close_tab(n);
                    }
                }
            }
            NEXT_TAB => {
                let count = self.sessions.borrow().len();
                if let Some(a) = active {
                    self.show_tab((a + 1) % count, false);
                }
            }
            NEW if self.extra_run("new") => {}
            NEW_FOLDER if self.extra_run("folder") => {}
            NEW => self.insert_node(|b, f| b.add(f, false)),
            NEW_FOLDER => self.insert_node(|b, f| b.add(f, true)),
            DUPLICATE => {
                if let Some(c) = current.filter(|c| !self.is_shared_root(*c)) {
                    self.insert_node(|b, _| b.duplicate(c));
                }
            }
            RENAME => self.rename(),
            DELETE => self.delete(),
            SORT | SORT_DOWN | SORT_ALL => {
                self.end_edit(true);
                if id != SORT_ALL && current.is_some_and(|c| !self.allowed(c, MAY_EDIT)) {
                    return;
                }
                let descending = id == SORT_DOWN || (id == SORT_ALL && self.sorted.get());
                if id == SORT_ALL {
                    self.sorted.set(!descending);
                }
                {
                    let mut book = self.book.borrow_mut();
                    let Some(b) = book.as_mut() else { return };
                    // Su una connessione si ordina la cartella che la contiene.
                    let folder = current.filter(|_| id != SORT_ALL).and_then(|c| if b.nodes[c].is_folder { Some(c) } else { b.nodes[c].parent });
                    b.sort(folder, descending);
                }
                self.changed();
                self.fill_tree();
            }
            MOVE_UP | MOVE_DOWN => {
                self.end_edit(true);
                if self.is_filtered() {
                    return self.status("Per spostare le voci svuota prima la ricerca");
                }
                if current.is_some_and(|c| !self.allowed(c, MAY_EDIT)) {
                    return;
                }
                let moved = match (self.book.borrow_mut().as_mut(), current) {
                    (Some(b), Some(c)) => b.shift(c, id == MOVE_UP),
                    _ => false,
                };
                if moved {
                    self.changed();
                    self.fill_tree();
                }
            }
            EXPAND => self.set_all_expanded(true),
            COLLAPSE => self.set_all_expanded(false),
            COPY_HOST => self.copy("Hostname"),
            COPY_USER => self.copy("Username"),
            COPY_PASSWORD => self.copy("Password"),
            INHERIT => self.toggle_inherit(),
            INHERIT_ALL => self.inherit_all(),
            BROWSE_KEY => {
                if let Some(c) = current {
                    self.browse_key(c);
                }
            }
            COPY_AUTHORIZE => self.copy_authorize(),
            TRANSFER => {
                self.end_edit(true);
                let node = current.filter(|c| self.book.borrow().as_ref().is_some_and(|b| !b.nodes[*c].is_folder));
                match node {
                    Some(c) => self.transfer(c),
                    None => self.report(Err("Scegli prima una connessione SSH o RustDesk".into())),
                }
            }
            SHARED_IN => self.shared_login(""),
            SHARED_OUT => self.shared_out(),
            SHARED_REFRESH => self.shared_refresh(),
            SHARED_PASSWORD => self.shared_password(),
            SHARED_ADMIN => self.shared_admin(),
            SHARE_ALL => self.share_all(),
            CHECK_MANUAL => self.check_options(|s| s.check = CheckMode::Manual),
            CHECK_OFF => self.check_options(|s| s.check = CheckMode::Off),
            _ if CHECK_TIMES.iter().any(|(t, ..)| *t == id) => {
                let minutes = CHECK_TIMES.iter().find(|(t, ..)| *t == id).map_or(0, |t| t.1);
                self.check_options(|s| (s.check, s.check_every) = (CheckMode::Auto, minutes));
            }
            HOST_DEFAULT | HOST_AUTO | HOST_MANUAL | HOST_OFF => {
                self.end_edit(true);
                if let (Some(i), Some(prop)) = (current, PROPS.iter().find(|p| p.key == plan::CHECK)) {
                    self.apply(i, prop, props::CHECKS[(id - HOST_DEFAULT) as usize].0);
                }
            }
            CHECK_NOW | CHECK_HOST => {
                self.end_edit(true);
                if id == CHECK_NOW {
                    self.plugins.borrow_mut().iter_mut().for_each(|p| p.send(&["refresh"]));
                }
                let text = if self.settings.borrow().check == CheckMode::Off {
                    "Il controllo di raggiungibilità è disattivato: si cambia dal menu Strumenti".to_owned()
                } else {
                    match self.check_servers(current.filter(|_| id == CHECK_HOST), true) {
                        0 => "Nessun server da controllare".to_owned(),
                        1 => "Controllo di 1 server in corso".to_owned(),
                        n => format!("Controllo di {n} server in corso"),
                    }
                };
                self.status(&text);
            }
            PICK_WINSCP => {
                let picked = rfd::FileDialog::new().add_filter("WinSCP", &["exe"]).pick_file();
                if let Some(p) = picked {
                    self.status(&format!("WinSCP: {}", p.display()));
                    self.settings.borrow_mut().winscp = Some(p);
                    self.save_settings();
                }
            }
            PICK_RUSTDESK => {
                let picked = rfd::FileDialog::new().add_filter("RustDesk", &["exe"]).pick_file();
                if let Some(p) = picked {
                    self.status(&format!("RustDesk: {}", p.display()));
                    self.settings.borrow_mut().rustdesk = Some(p);
                    self.save_settings();
                }
            }
            PICK_PUTTY => {
                let picked = rfd::FileDialog::new().add_filter("PuTTY", &["exe"]).pick_file();
                if let Some(p) = picked {
                    self.status(&format!("PuTTY: {}", p.display()));
                    self.settings.borrow_mut().putty = Some(p);
                    self.save_settings();
                }
            }
            BAR_HIDE => {
                let (hidden, right) = self.bar();
                self.set_bar(!hidden, right);
            }
            BAR_SIDE => {
                let (hidden, right) = self.bar();
                self.set_bar(hidden, !right);
            }
            RDP_FILE => {
                {
                    let mut s = self.settings.borrow_mut();
                    s.rdp_file = !s.rdp_file;
                }
                self.menu_state();
                self.save_settings();
            }
            ABOUT => {
                let putty = self.settings.borrow().find_putty().map_or("non trovato".into(), |p| p.display().to_string());
                let text = format!("imsRemoteBook {}\n\nConnessioni RDP e SSH dai file confCons.xml di mRemoteNG.\n\nPuTTY: {putty}", env!("CARGO_PKG_VERSION"));
                message(self.main, &text, MB_ICONINFORMATION);
            }
            _ => {}
        }
    }

    /// Scorciatoie, solo quando il focus è su un nostro controllo: dentro una sessione i tasti
    /// appartengono al server remoto.
    fn shortcut(&self, m: &MSG) -> bool {
        if m.message == WM_MBUTTONUP && m.hwnd == self.tabs {
            if let Some((n, _)) = self.tab_at(cursor()) {
                self.close_tab(n);
            }
            return true;
        }
        if m.message != WM_KEYDOWN {
            return false;
        }
        let key = m.wParam as u16;
        let editor = self.editor.borrow().as_ref().map(|e| e.hwnd);
        if editor == Some(m.hwnd) {
            match key {
                VK_RETURN | VK_TAB => self.end_edit(true),
                VK_ESCAPE => self.end_edit(false),
                _ => return false,
            }
            // SAFETY: finestra nostra.
            unsafe { SetFocus(self.list) };
            return true;
        }
        if ![self.main, self.tree, self.search, self.list, self.tabs, self.toggle].contains(&m.hwnd) {
            return false;
        }
        // SAFETY: semplice lettura dello stato dei tasti.
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } < 0;
        let command = match key {
            VK_F5 => CHECK_NOW,
            VK_F9 => BAR_HIDE,
            VK_F2 if m.hwnd != self.search => RENAME,
            VK_TAB if ctrl => NEXT_TAB,
            VK_UP if ctrl && m.hwnd == self.tree => MOVE_UP,
            VK_DOWN if ctrl && m.hwnd == self.tree => MOVE_DOWN,
            k if ctrl => match k as u8 {
                b'O' => OPEN,
                b'S' => SAVE,
                b'R' => RELOAD,
                b'N' => NEW,
                b'D' => DUPLICATE,
                b'W' => CLOSE_TAB,
                b'F' => {
                    let (hidden, right) = self.bar();
                    if hidden {
                        self.set_bar(false, right);
                    }
                    // SAFETY: finestra nostra.
                    unsafe { SetFocus(self.search) };
                    send(self.search, EM_SETSEL, 0, -1);
                    return true;
                }
                _ => return false,
            },
            VK_RETURN if self.table_of(|t| t.list == m.hwnd).is_some() => {
                self.open_line(m.hwnd);
                return true;
            }
            VK_RETURN if m.hwnd == self.list => {
                let row = send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                if row >= 0 {
                    self.click_row(row as usize);
                }
                return true;
            }
            VK_RETURN => {
                let folder = matches!((self.book.borrow().as_ref(), self.current.get()), (Some(b), Some(i)) if b.nodes[i].is_folder)
                    || (self.extra_has_children() && !self.chosen_extra().is_some_and(|(_, n)| n.is('t')));
                if folder && m.hwnd == self.tree {
                    let h = send(self.tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0);
                    send(self.tree, TVM_EXPAND, TVE_TOGGLE as usize, h);
                    return true;
                }
                CONNECT
            }
            VK_DELETE if m.hwnd == self.tree => DELETE,
            VK_ESCAPE if m.hwnd == self.search => {
                set_text(self.search, "");
                return true;
            }
            VK_DOWN if m.hwnd == self.search => {
                // SAFETY: finestra nostra.
                unsafe { SetFocus(self.tree) };
                return true;
            }
            _ => return false,
        };
        self.command(command);
        true
    }

    unsafe fn notify(&self, l: LPARAM) -> LRESULT {
        let h = &*(l as *const NMHDR);
        if h.hwndFrom == self.tree {
            if self.building.get() {
                return 0;
            }
            match h.code {
                TVN_SELCHANGEDW => {
                    self.end_edit(true);
                    let param = (*(l as *const NMTREEVIEWW)).itemNew.lParam;
                    self.current.set((param >= 0).then_some(param as usize));
                    self.extra.set(extra_slot(param));
                    self.fill_props();
                    // Se la connessione è già aperta, porta in primo piano la sua scheda.
                    let open = self.sessions.borrow().iter().position(|s| s.node.is_some_and(|n| n as isize == param) || (s.extra.is_some() && s.extra == extra_slot(param)));
                    if let Some(n) = open.filter(|n| self.active.get() != Some(*n)) {
                        self.show_tab(n, false);
                    }
                }
                TVN_ITEMEXPANDEDW => {
                    let n = &*(l as *const NMTREEVIEWW);
                    let open = n.action == TVE_EXPAND;
                    if let Some(slot) = extra_slot(n.itemNew.lParam) {
                        // Anche durante una ricerca: aprendo un nodo si vuole vedere cosa contiene.
                        self.slots.borrow_mut()[slot].open = open;
                        self.tell(slot, if open { "expand" } else { "collapse" }, &[]);
                    } else if n.itemNew.lParam != ROOT && !self.is_filtered() {
                        if let Some(b) = self.book.borrow_mut().as_mut() {
                            b.nodes[n.itemNew.lParam as usize].expanded = n.action == TVE_EXPAND;
                        }
                    }
                }
                TVN_BEGINLABELEDITW => {
                    let d = &*(l as *const NMTVDISPINFOW);
                    let on = match extra_slot(d.item.lParam) {
                        Some(n) => self.extra_node(n).is_some_and(|n| n.is('r')),
                        None => d.item.lParam != ROOT && !self.is_shared_root(d.item.lParam as usize) && self.allowed(d.item.lParam as usize, MAY_EDIT),
                    };
                    return !on as LRESULT;
                }
                TVN_ENDLABELEDITW => {
                    let d = &*(l as *const NMTVDISPINFOW);
                    if d.item.pszText.is_null() {
                        return 0;
                    }
                    let mut n = 0;
                    while *d.item.pszText.add(n) != 0 {
                        n += 1;
                    }
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(d.item.pszText, n));
                    if let Some(slot) = extra_slot(d.item.lParam) {
                        // Il nome cambia quando il plugin lo conferma.
                        self.tell(slot, "rename", &[&name]);
                        return 0;
                    }
                    let node = d.item.lParam as usize;
                    let changed = match self.book.borrow_mut().as_mut() {
                        Some(b) => props::apply(b, node, &PROPS[0], &name),
                        None => return 0,
                    };
                    match changed {
                        Ok(true) => {
                            self.changed();
                            self.fill_props();
                            return 1;
                        }
                        Ok(false) => {}
                        Err(e) => self.status(&e),
                    }
                }
                TVN_BEGINDRAGW if !self.is_filtered() => {
                    let param = (*(l as *const NMTREEVIEWW)).itemNew.lParam;
                    let drag = match extra_slot(param) {
                        Some(n) if self.extra_node(n).is_some_and(|n| n.is('m')) => Drag::Extra(n),
                        None if param != ROOT && !self.is_shared_root(param as usize) => Drag::Node(param as usize),
                        _ => return 0,
                    };
                    self.drag.set(drag);
                    SetCapture(self.main);
                }
                NM_DBLCLK => {
                    if let Some((_, param)) = self.hit(cursor()) {
                        if param >= 0 && self.is_shared_root(param as usize) && !self.shared_online() {
                            PostMessageW(self.main, WM_COMMAND, SHARED_IN as usize, 0);
                            return 1;
                        }
                        let folder = match extra_slot(param) {
                            Some(slot) => self.extra_has_children() && !self.extra_node(slot).is_some_and(|n| n.is('t')),
                            None => param == ROOT || self.book.borrow().as_ref().is_none_or(|b| b.nodes[param as usize].is_folder),
                        };
                        if !folder {
                            // Dopo il doppio clic l'albero si riprende il focus: connetti subito dopo.
                            PostMessageW(self.main, WM_COMMAND, CONNECT as usize, 0);
                            return 1;
                        }
                    }
                }
                NM_RCLICK => {
                    if let Some((item, param)) = self.hit(cursor()) {
                        send(self.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
                        if param < ROOT { self.extra_menu(self.extra.get()) } else { self.tree_menu() }
                    }
                    return 1;
                }
                _ => {}
            }
        } else if h.hwndFrom == self.list {
            match h.code {
                NM_CLICK => {
                    let a = &*(l as *const NMITEMACTIVATE);
                    if a.iItem >= 0 {
                        self.click_row(a.iItem as usize);
                    }
                }
                NM_RCLICK => self.props_menu(),
                LVN_ITEMCHANGED => {
                    let n = &*(l as *const NMLISTVIEW);
                    if n.uNewState & LVIS_SELECTED != 0 {
                        self.show_help(n.iItem as isize);
                    }
                }
                NM_CUSTOMDRAW => {
                    let d = &mut *(l as *mut NMLVCUSTOMDRAW);
                    match d.nmcd.dwDrawStage {
                        CDDS_PREPAINT => return CDRF_NOTIFYITEMDRAW as LRESULT,
                        CDDS_ITEMPREPAINT => {
                            let rows = self.rows.borrow();
                            if let Some(Row::Category(_)) = rows.get(d.nmcd.dwItemSpec) {
                                d.clrTextBk = GetSysColor(COLOR_BTNFACE);
                                SelectObject(d.nmcd.hdc, self.bold.get());
                                return CDRF_NEWFONT as LRESULT;
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        } else if h.hwndFrom == self.tabs {
            match h.code {
                NM_CLICK => {
                    if let Some((n, true)) = self.tab_at(cursor()) {
                        self.close_tab(n);
                    } else if let Some(a) = self.active.get() {
                        self.focus_session(a);
                    }
                }
                TCN_SELCHANGE => {
                    let n = send(self.tabs, TCM_GETCURSEL, 0, 0);
                    // Un clic sulla ✕ di un'altra scheda la chiude soltanto.
                    if n >= 0 && !matches!(self.tab_at(cursor()), Some((_, true))) {
                        self.show_tab(n as usize, true);
                    }
                }
                NM_RCLICK => {
                    if let Some((n, _)) = self.tab_at(cursor()) {
                        self.show_tab(n, false);
                        let (full, on) = match &self.sessions.borrow()[n].content {
                            Content::Rdp(_) => ("Schermo intero", true),
                            Content::RustDesk(r) => ("Riporta RustDesk nella scheda", r.is_full()),
                            _ => ("Schermo intero", false),
                        };
                        if self.sessions.borrow()[n].extra.is_some() {
                            self.track(&[(CLOSE_TAB, "Chiudi"), (CLOSE_OTHERS, "Chiudi le altre")], &[], 0, None);
                            return 0;
                        }
                        let entries = [(RECONNECT, "Riconnetti"), (CONNECT_NEW, "Apri un'altra scheda uguale"), (FULLSCREEN, full), (0, ""), (CLOSE_TAB, "Chiudi"), (CLOSE_OTHERS, "Chiudi le altre")];
                        self.track(&entries, if on { &[] } else { &[FULLSCREEN] }, 0, None);
                    }
                }
                _ => {}
            }
        }
        0
    }
}

// ---- Procedure di finestra --------------------------------------------------------------------------

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Durante la creazione della finestra App non esiste ancora.
    let Some(app) = APP.with(|a| a.get().copied()) else { return DefWindowProcW(h, m, w, l) };
    if app.busy.get() {
        match m {
            WM_SIZE => app.relayout.set(true),
            WM_TIMER | WM_SESSION | WM_COMMAND | WM_NOTIFY | WM_CLOSE | WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_ACTIVATE => {}
            _ => return DefWindowProcW(h, m, w, l),
        }
        return 0;
    }
    match m {
        WM_SIZE => app.layout(),
        WM_GETMINMAXINFO => {
            let i = &mut *(l as *mut MINMAXINFO);
            i.ptMinTrackSize = POINT { x: app.px(640), y: app.px(480) };
        }
        WM_DPICHANGED => {
            let r = &*(l as *const RECT);
            SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            app.new_dpi(w as u16 as u32);
        }
        WM_COMMAND => {
            let (id, code) = (w as u16, (w >> 16) as u32);
            match id {
                ID_SEARCH if code == EN_CHANGE => app.search_changed(),
                ID_EDITOR if code == EN_KILLFOCUS || code == CBN_KILLFOCUS => app.end_edit(true),
                ID_SEARCH | ID_EDITOR => {}
                // Menu e pulsanti hanno codice 0. Gli avvisi della casella con cui l'albero rinomina arrivano
                // anche qui, con un numero suo che può essere quello di un comando (1: Apri).
                _ if code == 0 => app.command(id),
                _ => {}
            }
        }
        WM_NOTIFY => return app.notify(l),
        WM_DRAWITEM => {
            app.draw_tab(&*(l as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_TIMER | WM_SESSION => app.tick(),
        WM_SETCURSOR if w as HWND == h => {
            let mut p = cursor();
            ScreenToClient(h, &mut p);
            let shape = match app.splitter_at(p) {
                Drag::Column => IDC_SIZEWE,
                Drag::Row => IDC_SIZENS,
                _ => return DefWindowProcW(h, m, w, l),
            };
            SetCursor(LoadCursorW(null_mut(), shape));
            return 1;
        }
        WM_LBUTTONDOWN => {
            let d = app.splitter_at(lparam_point(l));
            if d != Drag::None {
                app.drag.set(d);
                SetCapture(h);
            }
        }
        WM_MOUSEMOVE => {
            let p = lparam_point(l);
            match app.drag.get() {
                Drag::None => {}
                Drag::Column => {
                    let (_, _, right, _) = app.metrics();
                    let width = if app.bar().1 { right - p.x } else { p.x };
                    app.column.set(width * 96 / app.dpi.get() as i32);
                    app.layout();
                }
                Drag::Row => {
                    let (_, _, _, bottom) = app.metrics();
                    app.config.set((bottom - p.y) * 96 / app.dpi.get() as i32);
                    app.layout();
                }
                Drag::Node(_) | Drag::Extra(_) => {
                    let place = app.drop_place().map(|(item, _, place)| (item, place));
                    app.show_drop(place);
                    SetCursor(LoadCursorW(null_mut(), if place.is_some() { IDC_HAND } else { IDC_NO }));
                }
            }
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            let extra = if matches!(app.drag.get(), Drag::Extra(_)) { app.drop_place() } else { None };
            let d = app.drag.replace(Drag::None);
            if let Drag::Extra(n) = d {
                app.show_drop(None);
                if let Some((_, target, place)) = extra.filter(|_| m == WM_LBUTTONUP) {
                    app.drop_extra(n, target, place);
                }
            }
            if let Drag::Node(n) = d {
                app.show_drop(None);
                if m == WM_LBUTTONUP {
                    app.drop_node(n);
                }
            }
            if m == WM_LBUTTONUP && d != Drag::None {
                ReleaseCapture();
            }
            if matches!(d, Drag::Column | Drag::Row) {
                {
                    let mut s = app.settings.borrow_mut();
                    (s.bar_width, s.config_height) = (app.column.get(), app.config.get());
                }
                app.save_settings();
            }
        }
        WM_ACTIVATE => {
            // Tornando al programma il focus riprende da dov'era, anche dentro una sessione.
            if w as u16 == 0 {
                app.last_focus.set(GetFocus());
            } else {
                let last = app.last_focus.get();
                // Una finestra ospitata può essere uscita a schermo intero: il focus non va riportato lì.
                if !last.is_null() && IsChild(app.main, last) != 0 && IsWindowVisible(last) != 0 {
                    SetFocus(last);
                } else if let Some(a) = app.active.get() {
                    app.focus_session(a);
                } else {
                    SetFocus(app.tree);
                }
            }
            return 0;
        }
        WM_CLOSE => {
            let live = app.sessions.borrow().iter().filter(|s| s.is_live() && s.extra.is_none()).count();
            let question = if live == 1 { "C'è una sessione aperta. Chiudere tutto?".into() } else { format!("Ci sono {live} sessioni aperte. Chiudere tutto?") };
            if live > 0 && message(h, &question, MB_ICONQUESTION | MB_YESNO) != IDYES {
                return 0;
            }
            if !app.may_discard() {
                return 0;
            }
            app.close_all();
            ShowWindow(h, SW_HIDE);
            app.plugins.borrow_mut().iter_mut().for_each(Plugin::stop);
            // Lascia al controllo RDP il tempo di disconnettersi.
            let end = Instant::now() + Duration::from_secs(3);
            while (!app.closing.borrow().is_empty() || app.shared_sending()) && Instant::now() < end {
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&m);
                }
                app.tick();
                std::thread::sleep(Duration::from_millis(10));
            }
            for (s, _) in app.closing.borrow_mut().iter_mut() {
                s.kill();
            }
            app.plugins.borrow_mut().iter_mut().for_each(|p| p.wait(2500));
            DestroyWindow(h);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(h, m, w, l),
    }
    0
}

/// Riquadro di una scheda: ospita la sessione, o mostra perché è finita.
unsafe extern "system" fn paneproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(app) = APP.with(|a| a.get().copied()) else { return DefWindowProcW(h, m, w, l) };
    match m {
        WM_SIZE => {
            // Durante l'avvio di una sessione l'elenco può essere in uso: ci pensa `reconnect`.
            if let Ok(mut list) = app.sessions.try_borrow_mut() {
                if let Some(s) = list.iter_mut().find(|s| s.pane == h) {
                    s.fit();
                }
            }
            app.place_pane_button(h);
        }
        // Un clic dentro RustDesk non gli porta da solo la tastiera. Va fatto subito, prima che lui veda
        // il clic, e ripetuto dopo: se il clic ha anche attivato il programma, il focus torna dov'era.
        WM_CLICKED | WM_PARENTNOTIFY => {
            let clicked = matches!(w as u32 & 0xFFFF, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
            if m == WM_PARENTNOTIFY && !clicked {
                return 0;
            }
            if let Ok(list) = app.sessions.try_borrow() {
                if let Some(s) = list.iter().find(|s| s.pane == h && matches!(s.content, Content::RustDesk(_))) {
                    s.focus();
                }
            }
            if clicked {
                PostMessageW(h, WM_CLICKED, 0, 0);
            }
        }
        WM_LBUTTONDOWN => {
            if let Ok(list) = app.sessions.try_borrow() {
                if let Some(Content::RustDesk(r)) = list.iter().find(|s| s.pane == h).map(|s| &s.content) {
                    r.show_full();
                }
            }
        }
        WM_COMMAND if w >> 16 == 0 && w as u16 >= table::REFRESH => app.table_command(h, w as u16),
        WM_NOTIFY => {
            let n = &*(l as *const NMHDR);
            let Some((_, table)) = app.table_of(|t| t.list == n.hwndFrom) else { return 0 };
            match n.code {
                NM_DBLCLK => app.open_line(table.list),
                NM_RCLICK => app.extra_menu(table.target()),
                LVN_ITEMCHANGED => app.table_buttons(&table),
                _ => {}
            }
        }
        WM_COMMAND if w as u16 == RECONNECT => {
            let n = app.sessions.borrow().iter().position(|s| s.pane == h);
            // Rimandato: il pulsante che ha inviato questo messaggio sta per essere distrutto.
            if n.is_some() {
                PostMessageW(app.main, WM_COMMAND, RECONNECT as usize, 0);
            }
        }
        WM_PAINT => {
            let mut p: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut p);
            // SAFETY: semplice interrogazione.
            if let Some((_, table)) = app.table_of(|t| unsafe { GetParent(t.list) } == h) {
                table.paint(dc);
            }
            let text = app.sessions.try_borrow().ok().and_then(|l| {
                l.iter().find(|s| s.pane == h).and_then(|s| match &s.content {
                    Content::Ended(t) => Some(format!("{}\n\n{t}", s.title)),
                    Content::RustDesk(r) => r.note().map(|t| format!("{}\n\n{t}", s.title)),
                    _ => None,
                })
            });
            if let Some(t) = text {
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(h, &mut r);
                r = RECT { left: app.px(20), top: app.px(50), right: r.right - app.px(20), bottom: app.px(145) };
                let old = SelectObject(dc, app.font.get());
                SetBkMode(dc, TRANSPARENT as i32);
                DrawTextW(dc, wide(t).as_ptr(), -1, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
                SelectObject(dc, old);
            }
            EndPaint(h, &p);
        }
        _ => return DefWindowProcW(h, m, w, l),
    }
    0
}

// ---- Richiesta password -------------------------------------------------------------------------------

struct Ask {
    title: Vec<u16>,
    label: Vec<u16>,
    answer: Option<String>,
}

fn ask_password(parent: HWND, title: &str, label: &str) -> Option<String> {
    let mut ask = Ask { title: wide(title), label: wide(label), answer: None };
    // SAFETY: la finestra 100 è nelle risorse; `ask` vive finché la finestra è aperta.
    unsafe { DialogBoxParamW(GetModuleHandleW(null()), 100 as _, parent, Some(ask_proc), &mut ask as *mut _ as isize) };
    ask.answer.filter(|a| !a.is_empty())
}

unsafe extern "system" fn ask_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> isize {
    match m {
        WM_INITDIALOG => {
            SetWindowLongPtrW(h, GWLP_USERDATA, l);
            SetWindowTextW(h, (*(l as *const Ask)).title.as_ptr());
            SetDlgItemTextW(h, 101, (*(l as *const Ask)).label.as_ptr());
            1
        }
        WM_COMMAND if w as i32 & 0xFFFF == IDOK => {
            let ask = &mut *(GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Ask);
            ask.answer = Some(text_of(GetDlgItem(h, 102)));
            EndDialog(h, 1);
            1
        }
        WM_COMMAND if w as i32 & 0xFFFF == IDCANCEL => {
            EndDialog(h, 0);
            1
        }
        _ => 0,
    }
}
