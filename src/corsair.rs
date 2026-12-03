//! Bateria de headsets Corsair sem fio (HS80, Virtuoso...) pelo receptor USB.

use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;

pub struct Iface {
    pub path: String,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub in_len: u16,
    pub out_len: u16,
    #[allow(dead_code)]
    pub feat_len: u16,
}

/// Interfaces HID da Corsair (só as de fornecedor, usage page 0xFF00+).
pub fn interfaces() -> Vec<Iface> {
    let mut out = Vec::new();
    unsafe {
        let guid = HidD_GetHidGuid();
        let Ok(set) = SetupDiGetClassDevsW(Some(&guid), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) else { return out };
        let mut i = 0;
        loop {
            let mut ifd = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &guid, i, &mut ifd).is_err() {
                break;
            }
            i += 1;
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &ifd, None, 0, Some(&mut need), None);
            let mut buf = vec![0u8; need as usize + 8];
            let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*det).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &ifd, Some(det), need, None, None).is_err() {
                continue;
            }
            let p = PCWSTR((*det).DevicePath.as_ptr());
            let path = p.to_string().unwrap_or_default();
            if !path.to_lowercase().contains("vid_1b1c") {
                continue;
            }
            let Ok(h) = CreateFileW(p, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else { continue };
            let mut attr = HIDD_ATTRIBUTES { Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32, ..Default::default() };
            let _ = HidD_GetAttributes(h, &mut attr);
            let mut pre = PHIDP_PREPARSED_DATA::default();
            if HidD_GetPreparsedData(h, &mut pre).as_bool() {
                let mut caps = HIDP_CAPS::default();
                let _ = HidP_GetCaps(pre, &mut caps);
                let _ = HidD_FreePreparsedData(pre);
                out.push(Iface { path, pid: attr.ProductID, usage_page: caps.UsagePage, usage: caps.Usage, in_len: caps.InputReportByteLength, out_len: caps.OutputReportByteLength, feat_len: caps.FeatureReportByteLength });
            }
            let _ = CloseHandle(h);
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// Headsets Corsair ligados pelo receptor (protocolo "Bragi", o mesmo do iCUE):
/// pede a propriedade 0x0F (bateria, em décimos de %) ao fone (0x09).
pub fn headsets() -> Vec<crate::battery::Dev> {
    let mut out = Vec::new();
    for i in interfaces() {
        if i.usage_page != 0xFF42 || i.usage != 0x0001 || i.out_len < 64 {
            continue;
        }
        let Ok(r) = transact(&i.path, &[0x02, 0x09, 0x02, 0x0F], i.out_len as usize, i.in_len as usize, 400) else { continue };
        // [report, ?, cmd 0x02, status 0x00 = ok, valor LE]; desligado o fone responde erro
        if r.len() < 6 || r[2] != 0x02 || r[3] != 0x00 {
            continue;
        }
        let v = u16::from_le_bytes([r[4], r[5]]);
        if v == 0 || v > 1000 {
            continue;
        }
        let name = match i.pid {
            0x0A6B | 0x0A69 | 0x0A73 | 0x0A71 => "HS80",
            0x0A3E | 0x0A40 | 0x0A42 | 0x0A44 | 0x0A5C | 0x0A64 => "Virtuoso",
            0x0A51 | 0x0A55 | 0x0A6A | 0x0A97 => "HS70",
            _ => "Headset Corsair",
        };
        if out.iter().any(|d: &crate::battery::Dev| d.name == name) {
            continue;
        }
        out.push(crate::battery::Dev { name: name.into(), pct: ((v + 5) / 10).min(100) as u8, kind: crate::battery::Kind::Headset });
    }
    out
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn list() {
        for i in super::interfaces() {
            println!("pid {:04x} page {:04x} usage {:04x} in {} out {} feat {} {}", i.pid, i.usage_page, i.usage, i.in_len, i.out_len, i.feat_len, i.path);
        }
    }
}

/// Manda um pedido e espera a resposta (até `ms`), na interface de comandos.
pub fn transact(path: &str, packet: &[u8], out_len: usize, in_len: usize, ms: u32) -> Result<Vec<u8>, String> {
    use windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    unsafe {
        let wpath: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let h = CreateFileW(PCWSTR(wpath.as_ptr()), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None).map_err(|e| format!("abrir: {e}"))?;
        let ev = CreateEventW(None, true, false, None).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; out_len];
        buf[..packet.len().min(out_len)].copy_from_slice(&packet[..packet.len().min(out_len)]);
        let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
        let mut n = 0u32;
        let w = WriteFile(h, Some(&buf), None, Some(&mut ov));
        if w.is_err() && GetLastError() != ERROR_IO_PENDING {
            let e = format!("escrever: {:?}", GetLastError());
            let _ = CloseHandle(ev);
            let _ = CloseHandle(h);
            return Err(e);
        }
        WaitForSingleObject(ev, ms);
        let _ = GetOverlappedResult(h, &ov, &mut n, false);
        let mut res = Err("sem resposta".to_string());
        for _ in 0..6 {
            let mut inb = vec![0u8; in_len];
            let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
            let _ = windows::Win32::System::Threading::ResetEvent(ev);
            let r = ReadFile(h, Some(&mut inb), None, Some(&mut ov));
            if r.is_err() && GetLastError() != ERROR_IO_PENDING {
                break;
            }
            if WaitForSingleObject(ev, ms) != WAIT_OBJECT_0 {
                let _ = CancelIo(h);
                break;
            }
            let mut got = 0u32;
            let _ = GetOverlappedResult(h, &ov, &mut got, false);
            inb.truncate(got as usize);
            // a resposta repete o comando (get = 0x02); outras são eventos
            if inb.len() > 3 && inb[2] == packet[2] {
                res = Ok(inb);
                break;
            }
            res = Ok(inb);
        }
        let _ = CloseHandle(ev);
        let _ = CloseHandle(h);
        res
    }
}

#[cfg(test)]
mod probe {
    #[test]
    #[ignore]
    fn battery() {
        let ifs = super::interfaces();
        let Some(cmd) = ifs.iter().find(|i| i.usage_page == 0xFF42 && i.out_len >= 64) else { println!("sem interface"); return };
        for pkt in [vec![0x02u8, 0x09, 0x02, 0x0F], vec![0x02u8, 0x09, 0x02, 0x10]] {
            let r = super::transact(&cmd.path, &pkt, cmd.out_len as usize, cmd.in_len as usize, 400);
            match r {
                Ok(v) => println!("{:02x?} -> {:02x?}", pkt, &v[..v.len().min(12)]),
                Err(e) => println!("{:02x?} -> erro {e}", pkt),
            }
        }
        println!("{:?}", super::headsets());
    }
}
