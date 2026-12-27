//! Il minimo di COM per pilotare un controllo ActiveX con IDispatch e riceverne gli eventi.

use std::{cell::Cell, ffi::c_void, io, ptr::null_mut, rc::Rc};

use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::{SysAllocStringLen, SysStringLen, HWND},
        System::Variant::VariantClear,
        UI::WindowsAndMessaging::PostMessageW,
    },
};

use crate::win::wide;

type Ptr = *mut c_void;

const IID_NULL: GUID = GUID::from_u128(0);
const IID_UNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_C000_000000000046);
const IID_DISPATCH: GUID = GUID::from_u128(0x00020400_0000_0000_C000_000000000046);
const IID_CONTAINER: GUID = GUID::from_u128(0xB196B284_BAB4_101A_B69C_00AA00341D07);
const IID_EVENTS: GUID = GUID::from_u128(0x336D5562_EFA8_482E_8CB3_C5C0FC7A7DB6);
const IID_EXTENDED: GUID = GUID::from_u128(0x302D8188_0052_4807_806A_362B628F9AC5);

const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;
const VT_DISPATCH: u16 = 9;
const VT_BOOL: u16 = 11;
const VT_UI4: u16 = 19;

fn same(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// VARIANT con lo stesso layout di Windows a 64 bit.
#[repr(C)]
pub struct Variant {
    vt: u16,
    reserved: [u16; 3],
    data: u64,
    more: u64,
}
const _: () = assert!(size_of::<Variant>() == 24);

impl Drop for Variant {
    fn drop(&mut self) {
        // SAFETY: `self` è un VARIANT valido di cui siamo proprietari.
        unsafe { VariantClear(self as *mut Self as _) };
    }
}

impl Variant {
    fn new(vt: u16, data: u64) -> Self {
        Self { vt, reserved: [0; 3], data, more: 0 }
    }
    fn empty() -> Self {
        Self::new(0, 0)
    }
    pub fn int(&self) -> i32 {
        match self.vt {
            VT_I4 | VT_UI4 => self.data as i32,
            2 | VT_BOOL => self.data as i16 as i32,
            _ => 0,
        }
    }
    pub fn text(&self) -> String {
        if self.vt != VT_BSTR || self.data == 0 {
            return String::new();
        }
        // SAFETY: vt è VT_BSTR e il puntatore non è nullo.
        unsafe {
            let p = self.data as *const u16;
            String::from_utf16_lossy(std::slice::from_raw_parts(p, SysStringLen(p) as usize))
        }
    }
}

impl From<i32> for Variant {
    fn from(v: i32) -> Self {
        Self::new(VT_I4, v as u32 as u64)
    }
}
impl From<u32> for Variant {
    fn from(v: u32) -> Self {
        Self::new(VT_UI4, v as u64)
    }
}
impl From<bool> for Variant {
    fn from(v: bool) -> Self {
        Self::new(VT_BOOL, if v { 0xFFFF } else { 0 })
    }
}
impl From<&str> for Variant {
    fn from(s: &str) -> Self {
        Self::new(VT_BSTR, bstr(s) as u64)
    }
}

fn bstr(s: &str) -> *const u16 {
    let w: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: puntatore e lunghezza vengono dallo stesso Vec.
    unsafe { SysAllocStringLen(w.as_ptr(), w.len() as u32) }
}

#[repr(C)]
struct DispParams {
    args: *mut Variant,
    named: *mut i32,
    count: u32,
    named_count: u32,
}

#[repr(C)]
struct UnknownVtbl {
    query: unsafe extern "system" fn(Ptr, *const GUID, *mut Ptr) -> i32,
    add_ref: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}

#[repr(C)]
struct DispatchVtbl {
    base: UnknownVtbl,
    type_info_count: unsafe extern "system" fn(Ptr, *mut u32) -> i32,
    type_info: unsafe extern "system" fn(Ptr, u32, u32, *mut Ptr) -> i32,
    ids: unsafe extern "system" fn(Ptr, *const GUID, *const *const u16, u32, u32, *mut i32) -> i32,
    invoke: unsafe extern "system" fn(Ptr, i32, *const GUID, u32, u16, *mut DispParams, *mut Variant, Ptr, *mut u32) -> i32,
}

#[repr(C)]
struct ContainerVtbl {
    base: UnknownVtbl,
    enumerate: usize,
    find: unsafe extern "system" fn(Ptr, *const GUID, *mut Ptr) -> i32,
}

#[repr(C)]
struct PointVtbl {
    base: UnknownVtbl,
    interface: usize,
    container: usize,
    advise: unsafe extern "system" fn(Ptr, Ptr, *mut u32) -> i32,
    unadvise: unsafe extern "system" fn(Ptr, u32) -> i32,
}

#[repr(C)]
struct ExtendedVtbl {
    base: UnknownVtbl,
    put: unsafe extern "system" fn(Ptr, *const u16, *const Variant) -> i32,
}

fn check(hr: i32, what: &str) -> io::Result<()> {
    if hr < 0 {
        Err(io::Error::other(format!("{what}: errore 0x{:08X}", hr as u32)))
    } else {
        Ok(())
    }
}

/// Puntatore COM con rilascio automatico.
pub struct Com(Ptr);

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: puntatore COM valido, di cui possediamo un riferimento.
        unsafe { (self.vtbl::<UnknownVtbl>().release)(self.0) };
    }
}

impl Com {
    /// # Safety
    /// `p` deve essere un puntatore COM valido, di cui si cede un riferimento.
    pub unsafe fn from_raw(p: Ptr) -> Option<Self> {
        (!p.is_null()).then(|| Self(p))
    }

    /// `T` deve essere la vtable dell'interfaccia a cui punta `self`.
    unsafe fn vtbl<T>(&self) -> &T {
        &**(self.0 as *const *const T)
    }

    fn query(&self, iid: &GUID) -> io::Result<Com> {
        let mut p = null_mut();
        // SAFETY: ogni oggetto COM inizia con la vtable di IUnknown.
        unsafe {
            check((self.vtbl::<UnknownVtbl>().query)(self.0, iid, &mut p), "interfaccia non disponibile")?;
            Com::from_raw(p).ok_or_else(|| io::Error::other("interfaccia nulla"))
        }
    }

    pub fn dispatch(&self) -> io::Result<Dispatch> {
        self.query(&IID_DISPATCH).map(Dispatch)
    }

    /// Proprietà di IMsRdpExtendedSettings.
    pub fn put_extended(&self, name: &str, value: Variant) -> io::Result<()> {
        let ext = self.query(&IID_EXTENDED)?;
        let name = Variant::from(name);
        // SAFETY: `ext` è IMsRdpExtendedSettings; gli argomenti vivono oltre la chiamata.
        check(unsafe { (ext.vtbl::<ExtendedVtbl>().put)(ext.0, name.data as _, &value) }, "impostazione estesa")
    }

    /// Collega gli eventi del controllo RDP: ognuno invia `message` alla finestra `notify`.
    pub fn subscribe(&self, notify: HWND, message: u32) -> io::Result<Subscription> {
        let events = Rc::new(Events::default());
        let sink = Box::into_raw(Box::new(Sink { vtbl: &SINK, refs: Cell::new(1), events: events.clone(), notify, message }));
        let sink = Com(sink as Ptr); // nasce con un riferimento, ceduto a `Com`
        let container = self.query(&IID_CONTAINER)?;
        let (mut p, mut cookie) = (null_mut(), 0);
        // SAFETY: vtable corrispondenti alle interfacce richieste.
        unsafe {
            check((container.vtbl::<ContainerVtbl>().find)(container.0, &IID_EVENTS, &mut p), "eventi")?;
            let point = Com::from_raw(p).ok_or_else(|| io::Error::other("eventi non disponibili"))?;
            check((point.vtbl::<PointVtbl>().advise)(point.0, sink.0, &mut cookie), "eventi")?;
            Ok(Subscription { events, point, cookie })
        }
    }
}

pub struct Dispatch(Com);

impl Dispatch {
    fn invoke(&self, name: &str, flags: u16, mut args: Vec<Variant>) -> io::Result<Variant> {
        let wname = wide(name);
        let (names, mut id, mut result) = ([wname.as_ptr()], 0, Variant::empty());
        args.reverse(); // IDispatch vuole gli argomenti dall'ultimo al primo
        let mut put = -3; // DISPID_PROPERTYPUT
        let is_put = flags == 4;
        let mut params = DispParams {
            args: args.as_mut_ptr(),
            named: if is_put { &mut put } else { null_mut() },
            count: args.len() as u32,
            named_count: is_put as u32,
        };
        // SAFETY: `self.0` è IDispatch e tutti i buffer superano le chiamate.
        unsafe {
            let v = self.0.vtbl::<DispatchVtbl>();
            check((v.ids)(self.0 .0, &IID_NULL, names.as_ptr(), 1, 0, &mut id), name)?;
            let out = if is_put { null_mut() } else { &mut result as *mut _ };
            check((v.invoke)(self.0 .0, id, &IID_NULL, 0, flags, &mut params, out, null_mut(), null_mut()), name)?;
        }
        Ok(result)
    }

    pub fn call(&self, name: &str, args: Vec<Variant>) -> io::Result<Variant> {
        self.invoke(name, 1, args)
    }

    pub fn get(&self, name: &str) -> io::Result<Variant> {
        self.invoke(name, 2, vec![])
    }

    pub fn put(&self, name: &str, value: impl Into<Variant>) -> io::Result<()> {
        self.invoke(name, 4, vec![value.into()]).map(|_| ())
    }

    pub fn object(&self, name: &str) -> io::Result<Dispatch> {
        let v = self.get(name)?;
        if v.vt != VT_DISPATCH || v.data == 0 {
            return Err(io::Error::other(format!("{name}: oggetto non disponibile")));
        }
        // SAFETY: il riferimento passa dal VARIANT, che non viene più rilasciato, a `Com`.
        let com = Com(v.data as Ptr);
        std::mem::forget(v);
        Ok(Dispatch(com))
    }
}

// ---- Eventi -----------------------------------------------------------------------------------

#[derive(Default)]
pub struct Events {
    pub connected: Cell<bool>,
    pub disconnected: Cell<Option<i32>>,
}

pub struct Subscription {
    pub events: Rc<Events>,
    point: Com,
    cookie: u32,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: `point` è l'IConnectionPoint che ha restituito `cookie`.
        unsafe { (self.point.vtbl::<PointVtbl>().unadvise)(self.point.0, self.cookie) };
    }
}

#[repr(C)]
struct Sink {
    vtbl: &'static DispatchVtbl,
    refs: Cell<u32>,
    events: Rc<Events>,
    notify: HWND,
    message: u32,
}

static SINK: DispatchVtbl = DispatchVtbl {
    base: UnknownVtbl { query: sink_query, add_ref: sink_add_ref, release: sink_release },
    type_info_count: sink_type_info_count,
    type_info: sink_type_info,
    ids: sink_ids,
    invoke: sink_invoke,
};

const E_NOTIMPL: i32 = 0x80004001u32 as i32;
const E_NOINTERFACE: i32 = 0x80004002u32 as i32;

// SAFETY (tutte le funzioni seguenti): COM le chiama con `this` uguale al puntatore a `Sink`,
// sullo stesso thread che lo ha creato (apartment singolo).
unsafe extern "system" fn sink_query(this: Ptr, iid: *const GUID, out: *mut Ptr) -> i32 {
    if [IID_UNKNOWN, IID_DISPATCH, IID_EVENTS].iter().any(|i| same(i, &*iid)) {
        sink_add_ref(this);
        *out = this;
        0
    } else {
        *out = null_mut();
        E_NOINTERFACE
    }
}
unsafe extern "system" fn sink_add_ref(this: Ptr) -> u32 {
    let s = &*(this as *const Sink);
    s.refs.set(s.refs.get() + 1);
    s.refs.get()
}
unsafe extern "system" fn sink_release(this: Ptr) -> u32 {
    let left = {
        let s = &*(this as *const Sink);
        s.refs.set(s.refs.get() - 1);
        s.refs.get()
    };
    if left == 0 {
        drop(Box::from_raw(this as *mut Sink));
    }
    left
}
unsafe extern "system" fn sink_type_info_count(_: Ptr, n: *mut u32) -> i32 {
    *n = 0;
    0
}
unsafe extern "system" fn sink_type_info(_: Ptr, _: u32, _: u32, _: *mut Ptr) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn sink_ids(_: Ptr, _: *const GUID, _: *const *const u16, _: u32, _: u32, _: *mut i32) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn sink_invoke(
    this: Ptr, id: i32, _: *const GUID, _: u32, _: u16, params: *mut DispParams, _: *mut Variant, _: Ptr, _: *mut u32,
) -> i32 {
    let s = &*(this as *const Sink);
    match id {
        2 | 3 => s.events.connected.set(true),
        4 => {
            let p = &*params;
            let reason = if p.count > 0 { (*p.args).int() } else { 0 };
            s.events.disconnected.set(Some(reason));
        }
        _ => return 0,
    }
    PostMessageW(s.notify, s.message, 0, 0);
    0
}
