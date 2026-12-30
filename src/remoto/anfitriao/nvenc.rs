//! Compressão HEVC na placa NVIDIA, direto da textura. Estruturas e valores de `nvEncodeAPI.h`
//! (nv-codec-headers n12.2.72.0, licença MIT); a DLL vem com o driver e é aberta em tempo de execução.
use std::ffi::{c_void, CStr};
use windows::core::{s, w, Interface, GUID};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const API: u32 = 12 | (2 << 24);
const fn ver(n: u32) -> u32 { API | (n << 16) | (7 << 28) }
const EXT: u32 = 1 << 31;
const HEVC: GUID = GUID::from_u128(0x790cdc88_4522_4d7b_9425_bda9975f7603);
const MAIN: GUID = GUID::from_u128(0xb514c39a_b55b_40fa_878f_f1253b4dfdec);
const P3: GUID = GUID::from_u128(0x36850110_3a07_441f_94d5_3670631f91f6);
const ULTRA: u32 = 3;
const NV12: u32 = 1;
type P = *mut c_void;

#[repr(C)] struct Lista { version: u32, reserved: u32, f: [P; 43], reserved2: [P; 275] }
#[repr(C)] struct Abrir { version: u32, tipo: u32, device: P, reserved: P, api: u32, r1: [u32; 253], r2: [P; 64] }
#[repr(C)] #[derive(Clone, Copy)] struct Rc { version: u32, modo: u32, qp: [u32; 3], media: u32, maxima: u32, vbv: u32, vbv0: u32, bits: u32, qps: [u32; 9], tmask: u32, tqp: [u8; 8], tq: [u8; 2], look: u16, dc: [i8; 4], mapa: u32, passes: u32, alfa: u32, off: [i8; 2], r2: u16, nivel: u32, r: [u32; 3] }
#[repr(C)] #[derive(Clone, Copy)] struct Vui { over: [u32; 2], tem_sinal: u32, formato: u32, cheia: u32, tem_cor: u32, primarias: u32, transf: u32, matriz: u32, resto: [u32; 19] }
#[repr(C)] #[derive(Clone, Copy)] struct Hevc { level: u32, tier: u32, cu: [u32; 2], bits: u32, idr: u32, ir: [u32; 2], refs: u32, ltr: u32, ids: [u32; 3], fatia: [u32; 2], temporais: u32, vui: Vui, trust: u32, b_ref: u32, ref_l0: u32, ref_l1: u32, tf: u32, deblock: u32, saida: u32, entrada: u32, r1: [u32; 210], r2: [P; 64], sobra: [u64; 29] }
#[repr(C)] #[derive(Clone, Copy)] struct Config { version: u32, perfil: GUID, gop: u32, intervalo_p: i32, mono: u32, campo: u32, mv: u32, rc: Rc, hevc: Hevc, r: [u32; 278], r2: [P; 64] }
#[repr(C)] struct Preset { version: u32, reserved: u32, cfg: Config, r: [u32; 256], r2: [P; 64] }
#[repr(C)] struct Iniciar { version: u32, codec: GUID, preset: GUID, w: u32, h: u32, dw: u32, dh: u32, num: u32, den: u32, assinc: u32, ptd: u32, bits: u32, privt: u32, r0: u32, privd: P, cfg: *mut Config, mw: u32, mh: u32, dicas: [u32; 8], tuning: u32, formato: u32, estados: u32, stats: u32, r1: [u32; 284], r2: [P; 64] }
#[repr(C)] struct Saida { version: u32, size: u32, heap: u32, r: u32, buf: P, ptr: P, r1: [u32; 58], r2: [P; 64] }
#[repr(C)] struct Registrar { version: u32, tipo: u32, w: u32, h: u32, pitch: u32, sub: u32, recurso: P, registrado: P, formato: u32, uso: u32, fence: P, chroma: [u32; 2], r1: [u32; 246], r2: [P; 61] }
#[repr(C)] struct Mapear { version: u32, sub: u32, entrada: P, registrado: P, mapeado: P, formato: u32, r1: [u32; 251], r2: [P; 63] }
/// O que vem depois de `tipo` fica zerado; a sobra cobre com folga o tamanho de verdade.
#[repr(C)] struct Pic { version: u32, w: u32, h: u32, pitch: u32, flags: u32, idx: u32, ts: u64, dur: u64, entrada: P, saida: P, evento: P, formato: u32, estrutura: u32, tipo: u32, sobra: [u64; 1024] }
#[repr(C)] struct Travar { version: u32, bits: u32, saida: P, fatias: P, idx: u32, hw: u32, n: u32, bytes: u32, ts: u64, dur: u64, ptr: *const u8, tipo: u32, sobra: [u64; 512] }
const _: () = {
    assert!(size_of::<Rc>() == 128 && size_of::<Vui>() == 112 && size_of::<Hevc>() == 1792 && size_of::<Config>() == 3584);
    assert!(size_of::<Iniciar>() == 1800 && size_of::<Lista>() == 8 + 318 * 8 && size_of::<Registrar>() == 1536 && size_of::<Mapear>() == 1544);
};
fn zero<T>() -> T { unsafe { std::mem::zeroed() } }

#[repr(C)] struct Refazer { version: u32, r: u32, novo: Iniciar, bits: u32, r2: u32 }

pub struct Nvenc { f: [P; 43], enc: P, saida: P, reg: P, w: u32, h: u32, hz: u32, cfg: Box<Config>, _tex: ID3D11Texture2D }
impl Nvenc {
    unsafe fn ok(&self, r: u32, o_que: &str) -> Result<(), String> {
        if r == 0 { return Ok(()); }
        let f: unsafe extern "system" fn(P) -> *const i8 = std::mem::transmute(self.f[37]);
        let t = f(self.enc);
        Err(format!("{o_que}: {r} {}", if t.is_null() { "".into() } else { CStr::from_ptr(t as _).to_string_lossy() }))
    }
    pub fn novo(dev: &ID3D11Device, tex: &ID3D11Texture2D, w: u32, h: u32, hz: u32, kbps: u32) -> Result<Nvenc, String> { unsafe {
        let m = LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(|_| "este PC precisa de uma placa NVIDIA")?;
        let vmax: unsafe extern "system" fn(*mut u32) -> u32 = std::mem::transmute(GetProcAddress(m, s!("NvEncodeAPIGetMaxSupportedVersion")).ok_or("sem versão")?);
        let mut v = 0; vmax(&mut v);
        if v < (12 << 4 | 2) { return Err("o driver da NVIDIA é antigo: atualize".into()); }
        let criar: unsafe extern "system" fn(*mut Lista) -> u32 = std::mem::transmute(GetProcAddress(m, s!("NvEncodeAPICreateInstance")).ok_or("sem criar")?);
        let mut l: Lista = zero(); l.version = ver(2);
        let r = criar(&mut l); if r != 0 { return Err(format!("instância: {r}")); }
        let mut n = Nvenc { f: l.f, enc: std::ptr::null_mut(), saida: std::ptr::null_mut(), reg: std::ptr::null_mut(), w, h, hz, cfg: Box::new(zero()), _tex: tex.clone() };
        let mut a: Abrir = zero(); (a.version, a.device, a.api) = (ver(1), dev.as_raw(), API);
        let f: unsafe extern "system" fn(*mut Abrir, *mut P) -> u32 = std::mem::transmute(n.f[29]);
        let r = f(&mut a, &mut n.enc); n.ok(r, "abrir")?;
        let mut p: Box<Preset> = Box::new(zero()); (p.version, p.cfg.version) = (ver(5) | EXT, ver(9) | EXT);
        let f: unsafe extern "system" fn(P, GUID, GUID, u32, *mut Preset) -> u32 = std::mem::transmute(n.f[39]);
        n.ok(f(n.enc, HEVC, P3, ULTRA, &mut *p), "preset")?;
        n.cfg = Box::new(p.cfg);
        let c = &mut n.cfg;
        (c.version, c.perfil, c.gop, c.intervalo_p, c.rc.modo) = (ver(9) | EXT, MAIN, u32::MAX, 1, 2);
        // VPS, SPS e PPS junto de cada quadro-chave; sem quadro-chave periódico
        c.hevc.bits |= 1 << 7;
        c.hevc.idr = u32::MAX;
        // BT.709, faixa limitada: é como captura.rs converte
        (c.hevc.vui.tem_sinal, c.hevc.vui.formato, c.hevc.vui.cheia, c.hevc.vui.tem_cor) = (1, 5, 0, 1);
        (c.hevc.vui.primarias, c.hevc.vui.transf, c.hevc.vui.matriz) = (1, 1, 1);
        let mut i = n.parametros(kbps);
        let f: unsafe extern "system" fn(P, *mut Iniciar) -> u32 = std::mem::transmute(n.f[11]);
        n.ok(f(n.enc, &mut i), "iniciar")?;
        let mut b: Saida = zero(); b.version = ver(1);
        let f: unsafe extern "system" fn(P, *mut Saida) -> u32 = std::mem::transmute(n.f[14]);
        n.ok(f(n.enc, &mut b), "saída")?; n.saida = b.buf;
        let mut g: Registrar = zero(); (g.version, g.w, g.h, g.recurso, g.formato) = (ver(5), w, h, tex.as_raw(), NV12);
        let f: unsafe extern "system" fn(P, *mut Registrar) -> u32 = std::mem::transmute(n.f[30]);
        n.ok(f(n.enc, &mut g), "registrar")?; n.reg = g.registrado;
        Ok(n)
    } }
    /// CBR com folga de um quadro só: nada fica esperando na fila.
    fn parametros(&mut self, kbps: u32) -> Iniciar {
        let bps = kbps * 1000;
        let rc = &mut self.cfg.rc;
        (rc.media, rc.maxima, rc.vbv, rc.vbv0) = (bps, bps, bps / self.hz, bps / self.hz);
        let mut i: Iniciar = zero();
        (i.version, i.codec, i.preset, i.tuning, i.cfg) = (ver(7) | EXT, HEVC, P3, ULTRA, &mut *self.cfg);
        (i.w, i.h, i.dw, i.dh, i.num, i.den, i.ptd) = (self.w, self.h, self.w, self.h, self.hz, 1, 1);
        i
    }

    /// Muda a taxa sem recomeçar o vídeo.
    pub fn taxa(&mut self, kbps: u32) -> Result<(), String> {
        let mut r: Refazer = zero();
        (r.version, r.novo) = (ver(2) | EXT, self.parametros(kbps));
        unsafe {
            let f: unsafe extern "system" fn(P, *mut Refazer) -> u32 = std::mem::transmute(self.f[32]);
            self.ok(f(self.enc, &mut r), "taxa")
        }
    }

    /// Comprime o que está na textura; `chave` pede um quadro que não depende de nenhum outro.
    pub fn quadro(&mut self, chave: bool, out: &mut Vec<u8>) -> Result<(), String> { unsafe {
        let mut m: Mapear = zero(); (m.version, m.registrado) = (ver(4), self.reg);
        let f: unsafe extern "system" fn(P, *mut Mapear) -> u32 = std::mem::transmute(self.f[25]);
        self.ok(f(self.enc, &mut m), "mapear")?;
        let mut p: Pic = zero();
        (p.version, p.w, p.h, p.flags, p.entrada, p.saida, p.formato, p.estrutura) = (ver(7) | EXT, self.w, self.h, if chave { 2 | 4 } else { 0 }, m.mapeado, self.saida, m.formato, 1);
        let f: unsafe extern "system" fn(P, *mut Pic) -> u32 = std::mem::transmute(self.f[16]);
        let r = self.ok(f(self.enc, &mut p), "codificar");
        let r = r.and_then(|()| {
            let mut t: Travar = zero(); (t.version, t.saida) = (ver(2) | EXT, self.saida);
            let f: unsafe extern "system" fn(P, *mut Travar) -> u32 = std::mem::transmute(self.f[17]);
            self.ok(f(self.enc, &mut t), "ler")?;
            out.clear(); out.extend_from_slice(std::slice::from_raw_parts(t.ptr, t.bytes as usize));
            let f: unsafe extern "system" fn(P, P) -> u32 = std::mem::transmute(self.f[18]);
            self.ok(f(self.enc, self.saida), "soltar")
        });
        let f: unsafe extern "system" fn(P, P) -> u32 = std::mem::transmute(self.f[26]);
        f(self.enc, m.mapeado);
        r
    } }
}
impl Drop for Nvenc { fn drop(&mut self) { unsafe {
    if self.enc.is_null() { return; }
    let dois: unsafe extern "system" fn(P, P) -> u32 = std::mem::transmute(self.f[31]);
    if !self.reg.is_null() { dois(self.enc, self.reg); }
    let dois: unsafe extern "system" fn(P, P) -> u32 = std::mem::transmute(self.f[15]);
    if !self.saida.is_null() { dois(self.enc, self.saida); }
    let um: unsafe extern "system" fn(P) -> u32 = std::mem::transmute(self.f[27]); um(self.enc);
} } }
