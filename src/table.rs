//! Il riepilogo di un nodo di un plugin: una scheda con l'elenco di ciò che contiene.
//!
//! Si usa tramite `Rc`: parlando con l'elenco si rientra in `paneproc`, che lo cerca di nuovo.

use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
};

use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{InvalidateRect, HFONT},
    UI::{Controls::*, Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

use crate::{
    app::{child, dot_images, send},
    session::{client_size, set_text},
    win::wide,
};

/// Il primo pulsante; corrispondono ai primi comandi del menu di una riga.
pub const BUTTON: u16 = 400;
pub const REFRESH: u16 = 399;
pub const MAX_BUTTONS: usize = 4;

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
        place(self.list, gap, top + line, w - gap * 2, h - top - line - gap);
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

    /// Il posto del nodo nella riga scelta.
    pub fn chosen(&self) -> Option<usize> {
        let n = send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        self.lines.borrow().get(n as usize).map(|l| l.slot)
    }
}
