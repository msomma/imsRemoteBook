//! Il riepilogo di un nodo di un plugin: una scheda con l'elenco di ciò che contiene.
//!
//! Si usa tramite `Rc`: parlando con l'elenco si rientra in `paneproc`, che lo cerca di nuovo.

use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
};

use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::*, Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

use ims_remote_book::tree::Bar;

use crate::{
    app::{child, dot_images, send},
    session::{client_size, set_text},
    win::wide,
};

/// Il primo pulsante; corrispondono ai primi comandi del menu di una riga.
pub const BUTTON: u16 = 400;
pub const REFRESH: u16 = 399;
pub const MAX_BUTTONS: usize = 4;

/// L'altezza di una barra con la sua riga di testo.
const ROW: i32 = 42;

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    r | g << 8 | b << 16
}

/// Il colore di una barra: normale, quasi piena, piena.
fn fill(percent: u32) -> COLORREF {
    match percent {
        0..80 => rgb(0x34, 0x98, 0xDB),
        80..90 => rgb(0xE6, 0x7E, 0x22),
        _ => rgb(0xC0, 0x39, 0x2B),
    }
}

#[derive(Clone, PartialEq)]
pub struct Line {
    pub slot: usize,
    pub dot: u32,
    pub cells: Vec<String>,
}

pub struct Table {
    pane: HWND,
    pub list: HWND,
    label: HWND,
    refresh: HWND,
    buttons: RefCell<Vec<(String, HWND)>>,
    columns: RefCell<Vec<String>>,
    lines: RefCell<Vec<Line>>,
    bars: RefCell<Vec<Bar>>,
    /// Dove si disegnano le barre.
    area: Cell<RECT>,
    /// Mostra una voce sola: le righe sono i suoi dettagli.
    card: Cell<bool>,
    font: Cell<HFONT>,
    dpi: Cell<u32>,
}

impl Table {
    pub fn new(pane: HWND) -> Self {
        let list = child(pane, "SysListView32", "", WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS, WS_EX_CLIENTEDGE, 0);
        let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
        send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
        Self {
            pane,
            list,
            label: child(pane, "STATIC", "", WS_VISIBLE | 0x80, 0, 0),
            refresh: child(pane, "BUTTON", "Aggiorna", WS_VISIBLE | WS_TABSTOP, 0, REFRESH),
            buttons: RefCell::default(),
            columns: RefCell::default(),
            lines: RefCell::default(),
            bars: RefCell::default(),
            area: Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }),
            card: Cell::new(false),
            font: Cell::new(null_mut()),
            dpi: Cell::new(96),
        }
    }

    pub fn set_font(&self, font: HFONT, dpi: u32) {
        self.font.set(font);
        self.dpi.set(dpi);
        let buttons: Vec<HWND> = self.buttons.borrow().iter().map(|b| b.1).collect();
        for h in [self.list, self.label, self.refresh].into_iter().chain(buttons) {
            send(h, WM_SETFONT, font as usize, 1);
        }
        // SAFETY: elenco nostro; quello vecchio si elimina dopo averlo sostituito.
        unsafe {
            let old = send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, dot_images(18 * dpi as i32 / 96));
            if old != 0 {
                ImageList_Destroy(old);
            }
        }
        self.fit_columns();
        self.fit();
    }

    pub fn fit(&self) {
        let px = |n: i32| n * self.dpi.get() as i32 / 96;
        let (w, h) = client_size(self.pane);
        let (gap, bar, line) = (px(6), px(27), px(20));
        let place = |c: HWND, x: i32, y: i32, w: i32, h: i32| {
            // SAFETY: finestre nostre.
            unsafe { SetWindowPos(c, null_mut(), x, y, w.max(0), h.max(0), SWP_NOZORDER | SWP_NOACTIVATE) };
        };
        let buttons: Vec<HWND> = self.buttons.borrow().iter().map(|b| b.1).chain([self.refresh]).collect();
        for (n, b) in buttons.into_iter().enumerate() {
            place(b, gap + n as i32 * px(100), gap, px(96), bar);
        }
        let top = gap * 2 + bar;
        place(self.label, gap, top, w - gap * 2, line);
        // Le barre lasciano sempre qualche riga all'elenco.
        let (first, least) = (top + line, px(110));
        let count = self.bars.borrow().len() as i32;
        let tall = if count == 0 { 0 } else { (count * px(ROW) + gap).min((h - first - least).max(0)) };
        self.area.set(RECT { left: gap, top: first, right: (w - gap).max(gap), bottom: first + tall });
        place(self.list, gap, first + tall, w - gap * 2, h - first - tall - gap);
        self.redraw();
    }

    fn redraw(&self) {
        // SAFETY: finestra nostra; `paint` copre tutta l'area, quindi non serve cancellarla.
        unsafe { InvalidateRect(self.pane, &self.area.get(), 0) };
    }

    pub fn set_card(&self, card: bool, bars: Vec<Bar>) {
        self.card.set(card);
        let old = std::mem::replace(&mut *self.bars.borrow_mut(), bars.clone());
        if old.len() != bars.len() {
            self.fit();
        } else if old != bars {
            self.redraw();
        }
    }

    /// Le barre: nome a sinistra, testo a destra, sotto la barra. Si disegnano prima in memoria, così
    /// aggiornandole non sfarfallano.
    pub fn paint(&self, dc: HDC) {
        let area = self.area.get();
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let px = |n: i32| n * self.dpi.get() as i32 / 96;
        let bars = self.bars.borrow().clone();
        // SAFETY: tutto ciò che si crea qui si elimina qui, dopo averlo tolto dal contesto.
        unsafe {
            let memory = CreateCompatibleDC(dc);
            let bitmap = CreateCompatibleBitmap(dc, w, h);
            let old_bitmap = SelectObject(memory, bitmap);
            let old_font = SelectObject(memory, self.font.get());
            let paint = |r: RECT, color: COLORREF| {
                let brush = CreateSolidBrush(color);
                FillRect(memory, &r, brush);
                DeleteObject(brush);
            };
            FillRect(memory, &RECT { left: 0, top: 0, right: w, bottom: h }, GetSysColorBrush(COLOR_WINDOW));
            SetBkMode(memory, TRANSPARENT as i32);
            SetTextColor(memory, GetSysColor(COLOR_WINDOWTEXT));
            let wide_enough = w.min(px(720));
            for (n, b) in bars.iter().enumerate() {
                let top = px(4) + n as i32 * px(ROW);
                let (name, text) = (wide(&b.name), wide(&b.text));
                let flags = DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER | DT_END_ELLIPSIS;
                let mut size = RECT { left: 0, top, right: 0, bottom: top + px(18) };
                DrawTextW(memory, name.as_ptr(), -1, &mut size, DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
                let middle = (size.right + px(12)).min(wide_enough / 2);
                let mut left = RECT { left: 0, top, right: middle, bottom: top + px(18) };
                DrawTextW(memory, name.as_ptr(), -1, &mut left, flags);
                let mut right = RECT { left: middle, right: wide_enough, ..left };
                DrawTextW(memory, text.as_ptr(), -1, &mut right, flags | DT_RIGHT);
                let edge = RECT { left: 0, top: top + px(20), right: wide_enough, bottom: top + px(32) };
                let inner = RECT { left: edge.left + 1, top: edge.top + 1, right: edge.right - 1, bottom: edge.bottom - 1 };
                paint(edge, rgb(0xC4, 0xCF, 0xD9));
                paint(inner, rgb(0xEE, 0xF2, 0xF6));
                let full = (inner.right - inner.left) * b.percent.min(100) as i32 / 100;
                // Anche poco utilizzo si deve vedere.
                let full = if b.percent > 0 { full.max(px(2)) } else { 0 };
                paint(RECT { right: inner.left + full, ..inner }, fill(b.percent));
            }
            BitBlt(dc, area.left, area.top, w, h, memory, 0, 0, SRCCOPY);
            SelectObject(memory, old_font);
            SelectObject(memory, old_bitmap);
            DeleteObject(bitmap);
            DeleteDC(memory);
        }
    }

    fn fit_columns(&self) {
        let count = self.columns.borrow().len();
        for n in 0..count {
            // L'ultima colonna con questo valore riempirebbe tutto lo spazio: le basta il suo testo.
            send(self.list, LVM_SETCOLUMNWIDTH, n, if n + 1 < count { LVSCW_AUTOSIZE_USEHEADER } else { LVSCW_AUTOSIZE } as isize);
            let least = if n == 0 { 160 } else { 60 } * self.dpi.get() as isize / 96;
            let extra = 12 * self.dpi.get() as isize / 96;
            let width = send(self.list, LVM_GETCOLUMNWIDTH, n, 0);
            send(self.list, LVM_SETCOLUMNWIDTH, n, (width + extra).max(least));
        }
    }

    fn put(&self, row: usize, column: usize, text: &str, dot: Option<u32>, new: bool) {
        let text = wide(text);
        // SAFETY: struttura azzerata; `text` vive oltre la chiamata, che lo copia.
        let mut it: LVITEMW = unsafe { std::mem::zeroed() };
        it.mask = LVIF_TEXT | if dot.is_some() { LVIF_IMAGE } else { 0 };
        it.iItem = row as i32;
        it.iSubItem = column as i32;
        it.pszText = text.as_ptr() as _;
        it.iImage = dot.unwrap_or(0) as i32;
        send(self.list, if new { LVM_INSERTITEMW } else { LVM_SETITEMW }, 0, &it as *const _ as isize);
    }

    /// Mostra le righe nuove cambiando solo ciò che è diverso; `true` se le colonne sono da rifare.
    pub fn update(&self, note: &str, columns: Vec<String>, lines: Vec<Line>) {
        set_text(self.label, note);
        let old_columns = std::mem::replace(&mut *self.columns.borrow_mut(), columns.clone());
        let old = self.lines.borrow().clone();
        if old_columns == columns && old == lines {
            return;
        }
        if old_columns == columns && old.len() == lines.len() && old.iter().zip(&lines).all(|(a, b)| a.slot == b.slot) {
            *self.lines.borrow_mut() = lines.clone();
            for (row, (a, b)) in old.iter().zip(&lines).enumerate() {
                for (c, text) in b.cells.iter().enumerate() {
                    let dot = (c == 0 && a.dot != b.dot).then_some(b.dot);
                    if a.cells.get(c) != Some(text) || dot.is_some() {
                        self.put(row, c, text, dot, false);
                    }
                }
            }
            return;
        }
        let chosen = self.chosen();
        send(self.list, WM_SETREDRAW, 0, 0);
        send(self.list, LVM_DELETEALLITEMS, 0, 0);
        *self.lines.borrow_mut() = lines.clone();
        if old_columns != columns {
            for _ in &old_columns {
                send(self.list, LVM_DELETECOLUMN, 0, 0);
            }
            for (n, title) in columns.iter().enumerate() {
                let title = wide(title);
                // SAFETY: struttura azzerata, campi validi impostati sotto.
                let mut c: LVCOLUMNW = unsafe { std::mem::zeroed() };
                c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
                c.pszText = title.as_ptr() as _;
                c.iSubItem = n as i32;
                c.cx = 100;
                send(self.list, LVM_INSERTCOLUMNW, n, &c as *const _ as isize);
            }
        }
        for (row, l) in lines.iter().enumerate() {
            for (c, text) in l.cells.iter().enumerate() {
                self.put(row, c, text, (c == 0).then_some(l.dot), c == 0);
            }
        }
        if old_columns != columns || old.is_empty() {
            self.fit_columns();
        }
        if let Some(row) = lines.iter().position(|l| Some(l.slot) == chosen) {
            // SAFETY: struttura azzerata.
            let mut it: LVITEMW = unsafe { std::mem::zeroed() };
            it.state = LVIS_SELECTED | LVIS_FOCUSED;
            it.stateMask = it.state;
            send(self.list, LVM_SETITEMSTATE, row, &it as *const _ as isize);
            send(self.list, LVM_ENSUREVISIBLE, row, 0);
        }
        send(self.list, WM_SETREDRAW, 1, 0);
        // SAFETY: finestra nostra.
        unsafe { InvalidateRect(self.list, null(), 1) };
    }

    /// I pulsanti, con ciò che si può fare ora sulla riga scelta.
    pub fn set_buttons(&self, wanted: &[(String, bool)]) {
        let same = self.buttons.borrow().iter().map(|b| &b.0).eq(wanted.iter().map(|w| &w.0));
        if !same {
            let old = std::mem::take(&mut *self.buttons.borrow_mut());
            for (_, h) in old {
                // SAFETY: finestra nostra.
                unsafe { DestroyWindow(h) };
            }
            let new = wanted.iter().enumerate().map(|(n, (text, _))| {
                let h = child(self.pane, "BUTTON", text, WS_VISIBLE | WS_TABSTOP, 0, BUTTON + n as u16);
                send(h, WM_SETFONT, self.font.get() as usize, 0);
                (text.clone(), h)
            });
            let new: Vec<_> = new.collect();
            *self.buttons.borrow_mut() = new;
            self.fit();
        }
        let buttons: Vec<HWND> = self.buttons.borrow().iter().map(|b| b.1).collect();
        for (h, (_, on)) in buttons.into_iter().zip(wanted) {
            // SAFETY: finestra nostra.
            unsafe { EnableWindow(h, *on as i32) };
        }
    }

    pub fn first(&self) -> Option<usize> {
        self.lines.borrow().first().map(|l| l.slot)
    }

    /// Il nodo a cui vanno i comandi: quello della riga scelta, o l'unico della scheda.
    pub fn target(&self) -> Option<usize> {
        self.chosen().or_else(|| self.first().filter(|_| self.card.get()))
    }

    /// Il posto del nodo nella riga scelta.
    pub fn chosen(&self) -> Option<usize> {
        let n = send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        self.lines.borrow().get(n as usize).map(|l| l.slot)
    }
}
