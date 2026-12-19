//! mDNS advertising sender via mdns-sd (T3.4 penuh menyusul).
//!
//! Mengiklankan `_wdt._tcp.local.` dengan TXT `proto` + `ver` sesuai
//! `docs/SIGNALING_PROTOCOL.md`.

use mdns_sd::{Error as MdnsError, ServiceDaemon, ServiceInfo};

use super::protocol::{MDNS_SERVICE_TYPE, PROTO_VERSION};

const MAX_INSTANCE_BYTES: usize = 63;
const MAX_DEVICE_ID_BYTES: usize = 64;
const MAX_DISPLAY_NAME_BYTES: usize = 64;

fn validate_component(field: &str, value: &str, max_bytes: usize) -> Result<(), MdnsError> {
    if value.is_empty() {
        return Err(MdnsError::Msg(format!("{field} tidak boleh kosong")));
    }
    if value.len() > max_bytes {
        return Err(MdnsError::Msg(format!(
            "{field} terlalu panjang ({} byte, maks {max_bytes})",
            value.len()
        )));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(MdnsError::Msg(format!(
            "{field} mengandung karakter kontrol"
        )));
    }
    Ok(())
}

/// Handle iklan mDNS yang aktif; drop = unregister otomatis.
pub struct MdnsAdvert {
    daemon: ServiceDaemon,
    fullname: String,
}

impl MdnsAdvert {
    /// Daftarkan service instance `instance` (mis. "WDT MacBook-Pro")
    /// pada `host` + `ip` + `port`.
    pub fn advertise(
        instance: &str,
        host: &str,
        ip: &str,
        port: u16,
    ) -> Result<Self, mdns_sd::Error> {
        validate_component("instance", instance, MAX_INSTANCE_BYTES)?;
        validate_component("host", host, 255)?;
        let daemon = ServiceDaemon::new()?;
        let props = [
            ("proto", PROTO_VERSION.to_string()),
            ("ver", env!("CARGO_PKG_VERSION").to_string()),
        ];
        // ServiceInfo::new memvalidasi nama & membuat TXT record.
        let info = ServiceInfo::new(MDNS_SERVICE_TYPE, instance, host, ip, port, &props[..])?;
        let fullname = info.get_fullname().to_string();
        daemon.register(info)?;
        Ok(Self { daemon, fullname })
    }

    /// Daftarkan sender dengan identity stabil dan nama yang dapat diubah.
    /// Receiver baru memakai TXT `id` untuk deduplikasi, sedangkan receiver
    /// lama tetap dapat memakai nama instance seperti sebelumnya.
    pub fn advertise_device(
        instance: &str,
        host: &str,
        ip: &str,
        port: u16,
        device_id: &str,
        display_name: &str,
    ) -> Result<Self, mdns_sd::Error> {
        validate_component("instance", instance, MAX_INSTANCE_BYTES)?;
        validate_component("host", host, 255)?;
        validate_component("device_id", device_id, MAX_DEVICE_ID_BYTES)?;
        validate_component("display_name", display_name, MAX_DISPLAY_NAME_BYTES)?;
        let daemon = ServiceDaemon::new()?;
        let props = [
            ("proto", PROTO_VERSION.to_string()),
            ("ver", env!("CARGO_PKG_VERSION").to_string()),
            ("id", device_id.to_string()),
            ("name", display_name.to_string()),
        ];
        let info = ServiceInfo::new(MDNS_SERVICE_TYPE, instance, host, ip, port, &props[..])?;
        let fullname = info.get_fullname().to_string();
        daemon.register(info)?;
        Ok(Self { daemon, fullname })
    }

    /// Fullname terdaftar, mis. "WDT MacBook-Pro._wdt._tcp.local."
    pub fn fullname(&self) -> &str {
        &self.fullname
    }

    /// Hentikan iklan secara eksplisit (drop juga shutdown daemon).
    pub fn stop(self) {
        let _ = self.daemon.shutdown();
    }
}
