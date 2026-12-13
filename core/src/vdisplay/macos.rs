//! Virtual display macOS via API **privat** `CGVirtualDisplay`.
//!
//! Binding ditulis sendiri (`objc2` `msg_send`) — kelas privat tidak punya
//! binding resmi. Struktur/alur mengikuti referensi MIT
//! `node-mac-virtual-display` (create → applySettings → displayID → release),
//! termasuk guard agar display fisik tetap menjadi main display.

use block2::RcBlock;
use core_graphics::display::{CGDisplay, CGDisplayIsInMirrorSet};
use objc2::encode::{Encode, Encoding};
use objc2::msg_send;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Method, ProtocolObject, Sel};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::{
    CGBeginDisplayConfiguration, CGCompleteDisplayConfiguration, CGConfigureDisplayOrigin,
    CGConfigureOption, CGDisplayConfigRef, CGError, CGGetOnlineDisplayList, CGMainDisplayID,
};
use objc2_foundation::{NSArray, NSNotificationCenter, NSOperationQueue, NSString};
use std::ffi::{CStr, c_void};
use std::os::raw::{c_char, c_int};
use std::thread;
use std::time::Duration;

use super::VdCapability;

/// Nama notifikasi AppKit `NSApplicationDidChangeScreenParameters` (literal,
/// agar tidak menambah dependensi `objc2-app-kit` hanya untuk satu konstanta).
const DID_CHANGE_SCREEN_PARAMS: &str = "NSApplicationDidChangeScreenParameters";

const VENDOR_ID: u32 = 0xeeee;

const RTLD_LAZY: c_int = 0x1;
const RTLD_LOCAL: c_int = 0x4;

#[link(name = "System")]
unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

/// Pastikan selector yang akan dipanggil tersedia sebelum `msg_send!`.
/// Ini hanya memeriksa keberadaan nama metode, bukan ABI atau perilaku API privat.
fn require_methods(
    class_name: &CStr,
    class_methods: &[&CStr],
    instance_methods: &[&CStr],
) -> Result<(), String> {
    let class = AnyClass::get(class_name).ok_or_else(|| {
        format!(
            "macOS ini tidak menyediakan kelas virtual display {}",
            class_name.to_string_lossy()
        )
    })?;

    for selector in class_methods {
        if class.class_method(Sel::register(selector)).is_none() {
            return Err(format!(
                "API virtual display tidak lengkap: metode kelas {} pada {} tidak tersedia",
                selector.to_string_lossy(),
                class_name.to_string_lossy()
            ));
        }
    }
    for selector in instance_methods {
        if class.instance_method(Sel::register(selector)).is_none() {
            return Err(format!(
                "API virtual display tidak lengkap: metode {} pada {} tidak tersedia",
                selector.to_string_lossy(),
                class_name.to_string_lossy()
            ));
        }
    }
    Ok(())
}

fn require_argument_encoding(
    method: &Method,
    method_label: &str,
    index: usize,
    expected: &Encoding,
) -> Result<(), String> {
    let actual = method.argument_type(index).ok_or_else(|| {
        format!("ABI API virtual display berubah: argumen {index} hilang pada {method_label}")
    })?;
    let actual = actual.to_string_lossy();
    if !expected.equivalent_to_str(&actual) {
        return Err(format!(
            "ABI API virtual display berubah: argumen {index} pada {method_label} diharapkan {expected}, ditemukan {actual}"
        ));
    }
    Ok(())
}

/// Cocokkan tipe return dan argumen, bukan hanya nama selector. Offset stack
/// dari encoding diabaikan oleh `Encoding::equivalent_to_str`.
fn require_method_signature(
    class_name: &CStr,
    selector: &CStr,
    class_method: bool,
    expected_return: &Encoding,
    expected_arguments: &[&Encoding],
) -> Result<(), String> {
    let class = AnyClass::get(class_name).ok_or_else(|| {
        format!(
            "macOS ini tidak menyediakan kelas virtual display {}",
            class_name.to_string_lossy()
        )
    })?;
    let selector_handle = Sel::register(selector);
    let label = format!(
        "{}[{} {}]",
        if class_method { "+" } else { "-" },
        class_name.to_string_lossy(),
        selector.to_string_lossy()
    );
    let method = if class_method {
        class.class_method(selector_handle)
    } else {
        class.instance_method(selector_handle)
    }
    .ok_or_else(|| format!("API virtual display tidak lengkap: {label} tidak tersedia"))?;

    let expected_count = expected_arguments.len() + 2; // self dan _cmd
    if method.arguments_count() != expected_count {
        return Err(format!(
            "ABI API virtual display berubah: {label} menerima {} argumen, diharapkan {expected_count}",
            method.arguments_count()
        ));
    }

    let actual_return = method.return_type();
    let actual_return = actual_return.to_string_lossy();
    if !expected_return.equivalent_to_str(&actual_return) {
        return Err(format!(
            "ABI API virtual display berubah: return {label} diharapkan {expected_return}, ditemukan {actual_return}"
        ));
    }
    require_argument_encoding(&method, &label, 0, &Encoding::Object)?;
    require_argument_encoding(&method, &label, 1, &Encoding::Sel)?;
    for (index, expected) in expected_arguments.iter().enumerate() {
        require_argument_encoding(&method, &label, index + 2, expected)?;
    }
    Ok(())
}

/// Pastikan jalur internal yang dipakai CoreGraphics tidak akan berakhir pada
/// assert di `applySettings:` atau destructor. Pemeriksaan ini tidak memanggil
/// entry point dan tidak membuat display.
fn require_core_display_entrypoints() -> Result<(), String> {
    let handle = unsafe {
        dlopen(
            c"/System/Library/Frameworks/CoreDisplay.framework/CoreDisplay".as_ptr(),
            RTLD_LAZY | RTLD_LOCAL,
        )
    };
    if handle.is_null() {
        return Err("framework CoreDisplay tidak dapat dimuat".into());
    }

    let has_symbol = |name: &CStr| unsafe { !dlsym(handle, name.as_ptr()).is_null() };
    let has_create =
        has_symbol(c"CDVirtualDisplayCreate") || has_symbol(c"CDVirtualDisplayCreateWithOptions");
    // applySettings: meng-assert kedua entry point ini secara terpisah.
    let has_apply = has_symbol(c"CDVirtualDisplayApplySettings")
        && has_symbol(c"CDVirtualDisplayApplySettingsDictionary");
    let has_destroy = has_symbol(c"CDVirtualDisplayDestroy");
    unsafe {
        dlclose(handle);
    }

    if !has_create {
        return Err(
            "CoreDisplay tidak menyediakan entry point untuk membuat virtual display".into(),
        );
    }
    if !has_apply {
        return Err(
            "CoreDisplay tidak menyediakan entry point applySettings yang diwajibkan".into(),
        );
    }
    if !has_destroy {
        return Err(
            "CoreDisplay tidak menyediakan entry point untuk melepas virtual display".into(),
        );
    }
    Ok(())
}

/// Periksa kelas, selector, ABI encoding, dan entry point internal yang dipakai
/// (tanpa membuat display).
fn classes_present() -> Result<(), String> {
    require_methods(
        c"CGVirtualDisplayDescriptor",
        &[c"new"],
        &[
            c"setName:",
            c"setMaxPixelsWide:",
            c"setMaxPixelsHigh:",
            c"setSizeInMillimeters:",
            c"setSerialNum:",
            c"setProductID:",
            c"setVendorID:",
        ],
    )?;
    require_methods(
        c"CGVirtualDisplay",
        &[c"alloc"],
        &[c"initWithDescriptor:", c"applySettings:", c"displayID"],
    )?;
    require_methods(
        c"CGVirtualDisplayMode",
        &[c"alloc"],
        &[c"initWithWidth:height:refreshRate:"],
    )?;
    require_methods(
        c"CGVirtualDisplaySettings",
        &[c"new"],
        &[c"setHiDPI:", c"setModes:"],
    )?;

    let object = Encoding::Object;
    let void = Encoding::Void;
    let uint = <u32 as Encode>::ENCODING;
    let double = <f64 as Encode>::ENCODING;
    let boolean = Encoding::Bool;
    let size = <CGSize as Encode>::ENCODING;
    require_method_signature(c"CGVirtualDisplayDescriptor", c"new", true, &object, &[])?;
    require_method_signature(
        c"CGVirtualDisplayDescriptor",
        c"setName:",
        false,
        &void,
        &[&object],
    )?;
    for selector in [
        c"setMaxPixelsWide:",
        c"setMaxPixelsHigh:",
        c"setSerialNum:",
        c"setProductID:",
        c"setVendorID:",
    ] {
        require_method_signature(
            c"CGVirtualDisplayDescriptor",
            selector,
            false,
            &void,
            &[&uint],
        )?;
    }
    require_method_signature(
        c"CGVirtualDisplayDescriptor",
        c"setSizeInMillimeters:",
        false,
        &void,
        &[&size],
    )?;
    require_method_signature(c"CGVirtualDisplay", c"alloc", true, &object, &[])?;
    require_method_signature(
        c"CGVirtualDisplay",
        c"initWithDescriptor:",
        false,
        &object,
        &[&object],
    )?;
    require_method_signature(
        c"CGVirtualDisplay",
        c"applySettings:",
        false,
        &boolean,
        &[&object],
    )?;
    require_method_signature(c"CGVirtualDisplay", c"displayID", false, &uint, &[])?;
    require_method_signature(c"CGVirtualDisplayMode", c"alloc", true, &object, &[])?;
    require_method_signature(
        c"CGVirtualDisplayMode",
        c"initWithWidth:height:refreshRate:",
        false,
        &object,
        &[&uint, &uint, &double],
    )?;
    require_method_signature(c"CGVirtualDisplaySettings", c"new", true, &object, &[])?;
    require_method_signature(
        c"CGVirtualDisplaySettings",
        c"setHiDPI:",
        false,
        &void,
        &[&uint],
    )?;
    require_method_signature(
        c"CGVirtualDisplaySettings",
        c"setModes:",
        false,
        &void,
        &[&object],
    )?;

    require_core_display_entrypoints()?;
    Ok(())
}

/// Probe capability without creating a display. A positive result validates
/// this runtime's observed ABI and dependencies, not behavior on later macOS.
pub fn capability() -> VdCapability {
    match classes_present() {
        Ok(()) => VdCapability {
            available: true,
            reason: None,
        },
        Err(reason) => VdCapability {
            available: false,
            reason: Some(reason),
        },
    }
}

/// Handle virtual display aktif. `Drop` melepas display (dan observer).
pub struct VirtualDisplay {
    display: Retained<AnyObject>,
    descriptor: Retained<AnyObject>,
    settings: Retained<AnyObject>,
    id: u32,
    previous_main: u32,
    observer: Option<Retained<ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>>,
}

impl VirtualDisplay {
    /// Buat display virtual `width`x`height` @ `refresh_hz`.
    pub fn create(width: u32, height: u32, refresh_hz: u32) -> Result<Self, String> {
        classes_present()?;
        if width < 2 || height < 2 || refresh_hz == 0 {
            return Err("ukuran/refresh display tidak valid".to_string());
        }
        let previous_main = CGMainDisplayID();

        // SAFETY: kontrak msg_send ke kelas privat (lihat referensi MIT).
        unsafe {
            let cls = AnyClass::get(c"CGVirtualDisplayDescriptor").expect("kelas dicek di atas");
            let descriptor: Retained<AnyObject> = msg_send![cls, new];
            let name = NSString::from_str("WDT Extended");
            let _: () = msg_send![&*descriptor, setName: &*name];
            let _: () = msg_send![&*descriptor, setMaxPixelsWide: width];
            let _: () = msg_send![&*descriptor, setMaxPixelsHigh: height];
            // sizeInMillimeters dari ~81 PPI (mm/piksel = 25.4/81).
            let ratio = 25.4 / 81.0;
            let size = CGSize {
                width: width as f64 * ratio,
                height: height as f64 * ratio,
            };
            let _: () = msg_send![&*descriptor, setSizeInMillimeters: size];
            // macOS mengingat mode berdasarkan identitas monitor. Pakai
            // identitas stabil per mode agar preset ukuran lama tidak
            // dipulihkan saat sesi berikutnya meminta resolusi berbeda.
            let identity = format!("WDT Extended {width}x{height}@{refresh_hz}");
            let (serial, product) = djb2_identity(&identity);
            let _: () = msg_send![&*descriptor, setSerialNum: serial];
            let _: () = msg_send![&*descriptor, setProductID: product];
            let _: () = msg_send![&*descriptor, setVendorID: VENDOR_ID];

            let cls_disp = AnyClass::get(c"CGVirtualDisplay").expect("kelas dicek di atas");
            let allocated: Allocated<AnyObject> = msg_send![cls_disp, alloc];
            let display: Option<Retained<AnyObject>> =
                msg_send![allocated, initWithDescriptor: &*descriptor];
            let display = display.ok_or("initWithDescriptor mengembalikan nil")?;

            let cls_mode = AnyClass::get(c"CGVirtualDisplayMode").expect("kelas dicek di atas");
            let alloc_mode: Allocated<AnyObject> = msg_send![cls_mode, alloc];
            let mode: Option<Retained<AnyObject>> = msg_send![
                alloc_mode,
                initWithWidth: width,
                height: height,
                refreshRate: refresh_hz as f64
            ];
            let mode = mode.ok_or("mode display nil")?;

            let cls_set = AnyClass::get(c"CGVirtualDisplaySettings").expect("kelas dicek di atas");
            let settings: Retained<AnyObject> = msg_send![cls_set, new];
            let _: () = msg_send![&*settings, setHiDPI: 0_u32];
            let modes: Retained<NSArray<AnyObject>> = NSArray::from_slice(&[&*mode]);
            let _: () = msg_send![&*settings, setModes: &*modes];

            let ok: bool = msg_send![&*display, applySettings: &*settings];
            if !ok {
                return Err("applySettings mengembalikan false".into());
            }
            let id: u32 = msg_send![&*display, displayID];
            if id == 0 {
                return Err("CoreDisplay mengembalikan displayID 0".into());
            }

            let mut vd = Self {
                display,
                descriptor,
                settings,
                id,
                previous_main,
                observer: None,
            };
            // Guard: jangan biarkan display virtual merebut slot main display.
            vd.restore_main_if_hijacked();
            if let Err(reason) = vd.validate_display_state() {
                return match vd.close() {
                    Ok(()) => Err(reason),
                    Err(cleanup) => Err(format!("{reason}; cleanup: {cleanup}")),
                };
            }
            vd.register_observer();
            Ok(vd)
        }
    }

    /// ID CoreGraphics display virtual.
    pub fn display_id(&self) -> u32 {
        self.id
    }

    /// ID sumber capture WDT (`capturer_for_display`).
    pub fn capture_id(&self) -> String {
        format!("cg:{}", self.id)
    }

    /// Lepas display lalu tunggu sampai CoreGraphics tidak lagi melaporkannya
    /// aktif. Penghapusan oleh macOS asynchronous; timeout tetap bisa terjadi
    /// bila WindowServer menahan display (misalnya setelah mode diubah).
    pub fn close(self) -> Result<(), String> {
        let id = self.id;
        drop(self);

        for _ in 0..40 {
            if !active_display_ids()?.contains(&id) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(50));
        }

        if active_display_ids()?.contains(&id) {
            Err(format!(
                "macOS masih melaporkan layar virtual {id} aktif setelah 2 detik. Bila layar tetap terlihat, tutup aplikasi WDT agar macOS membersihkannya."
            ))
        } else {
            Ok(())
        }
    }

    /// Pastikan ID dikenali dan aktif sebelum capture, lalu cek nilai mirror
    /// mentah (`boolean_t`) agar sentinel -1 untuk ID tidak dikenal tidak
    /// tersamarkan menjadi `true` oleh binding Rust bertipe `bool`.
    fn validate_display_state(&self) -> Result<(), String> {
        const RETRIES: usize = 20;
        const RETRY_DELAY: Duration = Duration::from_millis(100);
        let mut last_state = String::new();

        for attempt in 0..RETRIES {
            let online = match online_display_ids() {
                Ok(ids) => ids,
                Err(error) => {
                    last_state = error;
                    if attempt + 1 < RETRIES {
                        thread::sleep(RETRY_DELAY);
                    }
                    continue;
                }
            };
            if !online.contains(&self.id) {
                last_state = format!("ID tidak ada di daftar online CoreGraphics: {online:?}");
            } else {
                match active_display_ids() {
                    Ok(active) if active.contains(&self.id) => {
                        let mirror_state = unsafe { CGDisplayIsInMirrorSet(self.id) };
                        match mirror_state {
                            0 => return Ok(()),
                            1 => {
                                return Err(format!(
                                    "virtual display {} masuk mirror set",
                                    self.id
                                ));
                            }
                            other => {
                                last_state = format!(
                                    "status mirror tidak dikenal ({other}); ID online: {online:?}, aktif: {active:?}"
                                );
                            }
                        }
                    }
                    Ok(active) => {
                        last_state = format!(
                            "ID online tetapi belum aktif/drawable; online: {online:?}, aktif: {active:?}"
                        );
                    }
                    Err(error) => last_state = error,
                }
            }

            if attempt + 1 < RETRIES {
                thread::sleep(RETRY_DELAY);
            }
        }

        Err(format!(
            "virtual display {} belum mencapai state online, aktif, dan tidak mirrored setelah 2 detik: {last_state}",
            self.id
        ))
    }

    /// Bila display virtual menjadi main display, kembalikan ke fisik semula.
    fn restore_main_if_hijacked(&self) {
        if CGMainDisplayID() == self.id && self.previous_main != self.id {
            restore_main_display(self.previous_main);
        }
    }

    /// Observer best-effort: re-assert main display pada perubahan topologi
    /// (hot-plug). Kegagalan hanya dicatat, tidak fatal.
    fn register_observer(&mut self) {
        let id = self.id;
        let prev = self.previous_main;
        let block = RcBlock::new(
            move |_note: std::ptr::NonNull<objc2_foundation::NSNotification>| {
                if CGMainDisplayID() == id {
                    restore_main_display(prev);
                }
            },
        );
        let name = NSString::from_str(DID_CHANGE_SCREEN_PARAMS);
        // SAFETY: observer dipasang pada queue main; block memakai Rc hanya dari
        // thread main (dipanggil oleh AppKit di main queue).
        unsafe {
            let center = NSNotificationCenter::defaultCenter();
            let queue = NSOperationQueue::mainQueue();
            let token = center.addObserverForName_object_queue_usingBlock(
                Some(&name),
                None,
                Some(&queue),
                &block,
            );
            self.observer = Some(token);
        }
    }
}

fn active_display_ids() -> Result<Vec<u32>, String> {
    CGDisplay::active_displays()
        .map(|ids| ids.into_iter().map(|id| id as u32).collect())
        .map_err(|error| format!("gagal membaca daftar display aktif: {error}"))
}

fn online_display_ids() -> Result<Vec<u32>, String> {
    let mut count = 0u32;
    let status = unsafe { CGGetOnlineDisplayList(0, std::ptr::null_mut(), &mut count) };
    if status != CGError::Success {
        return Err(format!("gagal membaca jumlah display online: {status:?}"));
    }
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut ids = vec![0u32; count as usize];
    let status = unsafe { CGGetOnlineDisplayList(count, ids.as_mut_ptr(), &mut count) };
    if status != CGError::Success {
        return Err(format!("gagal membaca daftar display online: {status:?}"));
    }
    ids.truncate((count as usize).min(ids.len()));
    Ok(ids)
}

impl Drop for VirtualDisplay {
    fn drop(&mut self) {
        // Lepas observer dulu agar tidak menembak setelah display hilang.
        if let Some(token) = self.observer.take() {
            // SAFETY: token valid; cast ke AnyObject hanya untuk removeObserver.
            unsafe {
                let any: &AnyObject = &*(Retained::as_ptr(&token) as *const AnyObject);
                NSNotificationCenter::defaultCenter().removeObserver(any);
            }
        }
        // Urutan referensi: descriptor, settings, lalu display.
        // (Field drop akan melepas; kita lakukan eksplisit agar urut.)
        let _ = &self.descriptor;
        let _ = &self.settings;
        let _ = &self.display;
        // Jika main display masih menunjuk ke display virtual yang akan hilang,
        // kembalikan ke fisik semula sebelum dilepas.
        if CGMainDisplayID() == self.id && self.previous_main != self.id {
            restore_main_display(self.previous_main);
        }
    }
}

/// Identitas stabil (DJB2) dari nama → (serial, product).
fn djb2_identity(name: &str) -> (u32, u32) {
    let mut hash: u64 = 5381;
    for b in name.bytes() {
        hash = hash
            .wrapping_shl(5)
            .wrapping_add(hash)
            .wrapping_add(b as u64);
    }
    ((hash & 0xFFFF_FFFF) as u32, ((hash >> 16) & 0xFFFF) as u32)
}

/// Pulihkan main display ke display fisik via API publik CGDisplayConfiguration.
fn restore_main_display(target: u32) {
    // SAFETY: kontrak CGDisplayConfiguration standar (begin/configure/complete).
    unsafe {
        let mut config: CGDisplayConfigRef = std::ptr::null_mut();
        if CGBeginDisplayConfiguration(&mut config) != CGError::Success || config.is_null() {
            return;
        }
        if CGConfigureDisplayOrigin(config, target, 0, 0) != CGError::Success {
            return;
        }
        let _ = CGCompleteDisplayConfiguration(config, CGConfigureOption::ForSession);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_available_on_this_host() {
        let cap = capability();
        // Di CI/host macOS modern kelas privat tersedia; jika tidak, alasannya
        // harus jelas (bukan panic).
        if !cap.available {
            assert!(cap.reason.is_some(), "wajib ada alasan bila tidak tersedia");
        }
    }

    #[test]
    fn djb2_is_stable_and_nonempty() {
        let (s, p) = djb2_identity("WDT Extended");
        assert_ne!(s, 0);
        assert!(p <= 0xFFFF);
        assert_eq!(djb2_identity("WDT Extended"), (s, p));
    }
}
