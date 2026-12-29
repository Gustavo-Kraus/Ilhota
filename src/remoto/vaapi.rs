//! Decodificador HEVC na placa de vídeo (VA-API). O quadro sai como dmabuf, sem passar pela CPU.
//! Só o que o nosso anfitrião manda: 8 bits, 4:2:0, sem B, sem pesos, sem listas de escala.
//! O que fugir disso dá erro, e quem chama pede um quadro-chave.

use cros_codecs::codec::h264::nalu::Nalu;
use cros_codecs::codec::h265::parser::{NaluHeader, NaluType, Parser, Pps, SliceHeader, Sps};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::io::Cursor;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;

type Res<T> = Result<T, String>;
type Tela = *mut c_void;

const INVALIDO: u32 = 0xffff_ffff;
const NV12: u32 = 0x3231_564e;
const PERFIL_HEVC: c_int = 17;
const DECODIFICAR: c_int = 1;
const YUV420: u32 = 1;
/// Além das referências: uma na tela, uma esperando a vez e a que está sendo feita, com folga.
const EXTRAS: usize = 5;

macro_rules! libva {
    ($($n:ident: fn($($a:ty),*) -> $r:ty;)*) => {
        #[allow(non_snake_case)]
        struct Api { $($n: unsafe extern "C" fn($($a),*) -> $r,)* }
        impl Api {
            fn abrir() -> Res<Api> {
                unsafe {
                    // ficam abertas até o fim do programa
                    let libs = [c"libva.so.2", c"libva-drm.so.2"].map(|l| libc::dlopen(l.as_ptr(), libc::RTLD_NOW));
                    let acha = |n: &CStr| libs.iter().filter(|l| !l.is_null()).map(|l| libc::dlsym(*l, n.as_ptr())).find(|p| !p.is_null());
                    Ok(Api { $($n: std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($a),*) -> $r>(
                        acha(CStr::from_bytes_with_nul(concat!(stringify!($n), "\0").as_bytes()).unwrap()).ok_or("Falta a libva (pacote libva).")?
                    ),)* })
                }
            }
        }
    };
}

libva! {
    vaGetDisplayDRM: fn(c_int) -> Tela;
    vaSetInfoCallback: fn(Tela, *const c_void, *mut c_void) -> *const c_void;
    vaInitialize: fn(Tela, *mut c_int, *mut c_int) -> c_int;
    vaTerminate: fn(Tela) -> c_int;
    vaErrorStr: fn(c_int) -> *const c_char;
    vaCreateConfig: fn(Tela, c_int, c_int, *mut c_void, c_int, *mut u32) -> c_int;
    vaDestroyConfig: fn(Tela, u32) -> c_int;
    vaCreateSurfaces: fn(Tela, c_uint, c_uint, c_uint, *mut u32, c_uint, *mut c_void, c_uint) -> c_int;
    vaDestroySurfaces: fn(Tela, *mut u32, c_int) -> c_int;
    vaCreateContext: fn(Tela, u32, c_int, c_int, c_int, *mut u32, c_int, *mut u32) -> c_int;
    vaDestroyContext: fn(Tela, u32) -> c_int;
    vaCreateBuffer: fn(Tela, u32, c_int, c_uint, c_uint, *mut c_void, *mut u32) -> c_int;
    vaDestroyBuffer: fn(Tela, u32) -> c_int;
    vaBeginPicture: fn(Tela, u32, u32) -> c_int;
    vaRenderPicture: fn(Tela, u32, *mut u32, c_int) -> c_int;
    vaEndPicture: fn(Tela, u32) -> c_int;
    vaSyncSurface: fn(Tela, u32) -> c_int;
    vaExportSurfaceHandle: fn(Tela, u32, u32, u32, *mut c_void) -> c_int;
}

/// A placa aberta.
struct Va {
    api: Api,
    tela: Tela,
    _placa: OwnedFd,
}

// a libva trava por dentro; o ponteiro só é usado por ela
unsafe impl Send for Va {}
unsafe impl Sync for Va {}

impl Va {
    /// A primeira placa que decodifica HEVC.
    fn abrir() -> Res<Arc<Va>> {
        let mut motivo = "Nenhuma placa de vídeo encontrada.".to_string();
        for n in 128..136 {
            let Ok(f) = std::fs::File::options().read(true).write(true).open(format!("/dev/dri/renderD{n}")) else { continue };
            let api = Api::abrir()?;
            unsafe {
                let tela = (api.vaGetDisplayDRM)(f.as_raw_fd());
                if tela.is_null() {
                    continue;
                }
                (api.vaSetInfoCallback)(tela, std::ptr::null(), std::ptr::null_mut());
                let (mut a, mut b) = (0, 0);
                let ok = (api.vaInitialize)(tela, &mut a, &mut b) == 0;
                let va = Arc::new(Va { api, tela, _placa: f.into() });
                match va.config() {
                    Ok(c) if ok => {
                        (va.api.vaDestroyConfig)(tela, c);
                        return Ok(va);
                    }
                    _ => motivo = "A placa de vídeo não decodifica HEVC (falta o driver VA-API?).".into(),
                }
            }
        }
        Err(motivo)
    }

    fn ver(&self, que: &str, st: c_int) -> Res<()> {
        if st == 0 {
            return Ok(());
        }
        let t = unsafe { CStr::from_ptr((self.api.vaErrorStr)(st)) };
        Err(format!("vídeo ({que}): {}", t.to_string_lossy()))
    }

    fn config(&self) -> Res<u32> {
        let mut c = 0;
        self.ver("perfil", unsafe { (self.api.vaCreateConfig)(self.tela, PERFIL_HEVC, DECODIFICAR, std::ptr::null_mut(), 0, &mut c) })?;
        Ok(c)
    }
}

impl Drop for Va {
    fn drop(&mut self) {
        unsafe { (self.api.vaTerminate)(self.tela) };
    }
}

/// Um plano do quadro dentro do dmabuf.
#[derive(Clone, Copy, Debug)]
pub struct Plano {
    pub fd: usize,
    pub inicio: u32,
    pub linha: u32,
}

/// Imagem na memória da placa, reaproveitada quando ninguém mais a segura.
pub struct Superficie {
    va: Arc<Va>,
    pub id: u32,
    pub fds: Vec<OwnedFd>,
    pub modificador: u64,
    /// Y e CbCr (NV12).
    pub planos: [Plano; 2],
    /// Tamanho inteiro, com a sobra dos blocos.
    pub largura: u32,
    pub altura: u32,
}

#[repr(C)]
#[derive(Default)]
struct Prime {
    fourcc: u32,
    largura: u32,
    altura: u32,
    num_objetos: u32,
    objetos: [Objeto; 4],
    num_camadas: u32,
    camadas: [Camada; 4],
}

#[repr(C)]
#[derive(Default)]
struct Objeto {
    fd: c_int,
    tamanho: u32,
    modificador: u64,
}

#[repr(C)]
#[derive(Default)]
struct Camada {
    formato: u32,
    num_planos: u32,
    objeto: [u32; 4],
    inicio: [u32; 4],
    linha: [u32; 4],
}

impl Superficie {
    fn nova(va: &Arc<Va>, largura: u32, altura: u32) -> Res<Superficie> {
        /// VASurfaceAttrib com um VAGenericValue inteiro.
        #[repr(C)]
        struct Atributo {
            tipo: c_int,
            marcas: u32,
            tipo_valor: c_int,
            valor: i64,
        }
        // formato do pixel, "pode definir", inteiro
        let mut at = Atributo { tipo: 1, marcas: 2, tipo_valor: 1, valor: NV12 as i64 };
        let mut id = 0;
        va.ver("memória", unsafe { (va.api.vaCreateSurfaces)(va.tela, YUV420, largura, altura, &mut id, 1, &mut at as *mut _ as _, 1) })?;
        let mut s = Superficie { va: va.clone(), id, fds: Vec::new(), modificador: 0, planos: [Plano { fd: 0, inicio: 0, linha: 0 }; 2], largura, altura };
        let mut p = Prime::default();
        // DRM_PRIME_2; só leitura, camadas juntas
        va.ver("dmabuf", unsafe { (va.api.vaExportSurfaceHandle)(va.tela, id, 0x4000_0000, 0x1 | 0x8, &mut p as *mut _ as _) })?;
        s.fds = p.objetos.iter().take(p.num_objetos as usize).map(|o| unsafe { OwnedFd::from_raw_fd(o.fd) }).collect();
        let c = &p.camadas[0];
        if p.fourcc != NV12 || p.num_camadas != 1 || c.num_planos != 2 {
            return Err("vídeo: a placa devolveu um formato inesperado".into());
        }
        s.modificador = p.objetos[0].modificador;
        s.planos = [0, 1].map(|i| Plano { fd: c.objeto[i] as usize, inicio: c.inicio[i], linha: c.linha[i] });
        Ok(s)
    }
}

impl Drop for Superficie {
    fn drop(&mut self) {
        unsafe { (self.va.api.vaDestroySurfaces)(self.va.tela, &mut self.id, 1) };
    }
}

/// Quadro pronto. A imagem não é reescrita enquanto este valor existir.
#[derive(Clone)]
pub struct Imagem {
    pub sup: Arc<Superficie>,
    /// Parte visível, a partir do canto.
    pub largura: u32,
    pub altura: u32,
}

/// Configuração e contexto para um tamanho de vídeo.
struct Contexto {
    va: Arc<Va>,
    config: u32,
    id: u32,
    sups: Vec<Arc<Superficie>>,
    tamanho: (u16, u16, usize),
}

impl Contexto {
    fn novo(va: &Arc<Va>, tamanho: (u16, u16, usize)) -> Res<Contexto> {
        let (l, a, refs) = tamanho;
        let sups = (0..refs + EXTRAS).map(|_| Superficie::nova(va, l as u32, a as u32).map(Arc::new)).collect::<Res<Vec<_>>>()?;
        let mut ids: Vec<u32> = sups.iter().map(|s| s.id).collect();
        let mut c = Contexto { va: va.clone(), config: va.config()?, id: INVALIDO, sups, tamanho };
        // 1 = progressivo
        let st = unsafe { (va.api.vaCreateContext)(va.tela, c.config, l as c_int, a as c_int, 1, ids.as_mut_ptr(), ids.len() as c_int, &mut c.id) };
        va.ver("contexto", st)?;
        Ok(c)
    }

    fn livre(&self) -> Res<Arc<Superficie>> {
        self.sups.iter().find(|s| Arc::strong_count(s) == 1).cloned().ok_or_else(|| "vídeo: todas as imagens em uso".into())
    }
}

impl Drop for Contexto {
    fn drop(&mut self) {
        unsafe {
            if self.id != INVALIDO {
                (self.va.api.vaDestroyContext)(self.va.tela, self.id);
            }
            (self.va.api.vaDestroyConfig)(self.va.tela, self.config);
        }
    }
}

// ---------- estruturas da va_dec_hevc.h ----------

#[repr(C)]
#[derive(Clone, Copy)]
struct Foto {
    id: u32,
    poc: i32,
    marcas: u32,
    reserva: [u32; 4],
}

const SEM_FOTO: Foto = Foto { id: INVALIDO, poc: 0, marcas: 1, reserva: [0; 4] };

#[repr(C)]
struct ParamQuadro {
    atual: Foto,
    refs: [Foto; 15],
    largura: u16,
    altura: u16,
    campos: u32,
    /// De sps_max_dec_pic_buffering_minus1 a num_tile_rows_minus1, na ordem do cabeçalho.
    bytes: [u8; 20],
    colunas: [u16; 19],
    linhas: [u16; 21],
    campos_fatia: u32,
    /// De log2_max_pic_order_cnt_lsb_minus4 a num_extra_slice_header_bits.
    bytes_fatia: [u8; 8],
    st_rps_bits: u32,
    reserva: [u32; 8],
}

#[repr(C)]
struct ParamFatia {
    tamanho: u32,
    inicio: u32,
    marca: u32,
    inicio_dados: u32,
    endereco: u32,
    listas: [[u8; 15]; 2],
    campos: u32,
    /// collocated_ref_idx, l0, l1, qp, cb, cr, beta, tc.
    bytes: [u8; 8],
    pesos: [u8; 182],
    merge: u8,
    entradas: u16,
    entradas_inicio: u16,
    emulacao: u16,
    reserva: [u32; 2],
}

const _: () = {
    assert!(size_of::<ParamQuadro>() == 604 && std::mem::offset_of!(ParamQuadro, campos_fatia) == 556 && std::mem::offset_of!(ParamQuadro, st_rps_bits) == 568);
    assert!(size_of::<ParamFatia>() == 264 && std::mem::offset_of!(ParamFatia, entradas) == 248);
    assert!(size_of::<Prime>() == 312);
};

/// Campos de bits em sequência: (valor, largura).
fn bits(v: &[(u32, u32)]) -> u32 {
    v.iter().fold((0, 0), |(o, p), (x, n)| (o | x << p, p + n)).0
}

fn param_quadro(sps: &Sps, pps: &Pps, tipo: NaluType, h: &SliceHeader, atual: Foto, refs: [Foto; 15]) -> ParamQuadro {
    let b = |x: bool| (x as u32, 1);
    ParamQuadro {
        atual,
        refs,
        largura: sps.pic_width_in_luma_samples,
        altura: sps.pic_height_in_luma_samples,
        campos: bits(&[
            (sps.chroma_format_idc as u32, 2),
            b(sps.separate_colour_plane_flag),
            b(sps.pcm_enabled_flag),
            b(sps.scaling_list_enabled_flag),
            b(pps.transform_skip_enabled_flag),
            b(sps.amp_enabled_flag),
            b(sps.strong_intra_smoothing_enabled_flag),
            b(pps.sign_data_hiding_enabled_flag),
            b(pps.constrained_intra_pred_flag),
            b(pps.cu_qp_delta_enabled_flag),
            b(pps.weighted_pred_flag),
            b(pps.weighted_bipred_flag),
            b(pps.transquant_bypass_enabled_flag),
            b(pps.tiles_enabled_flag),
            b(pps.entropy_coding_sync_enabled_flag),
            b(pps.loop_filter_across_slices_enabled_flag),
            b(pps.loop_filter_across_tiles_enabled_flag),
            b(sps.pcm_loop_filter_disabled_flag),
        ]),
        bytes: [
            sps.max_dec_pic_buffering_minus1[sps.max_sub_layers_minus1 as usize],
            sps.bit_depth_luma_minus8,
            sps.bit_depth_chroma_minus8,
            sps.pcm_sample_bit_depth_luma_minus1,
            sps.pcm_sample_bit_depth_chroma_minus1,
            sps.log2_min_luma_coding_block_size_minus3,
            sps.log2_diff_max_min_luma_coding_block_size,
            sps.log2_min_luma_transform_block_size_minus2,
            sps.log2_diff_max_min_luma_transform_block_size,
            sps.log2_min_pcm_luma_coding_block_size_minus3,
            sps.log2_diff_max_min_pcm_luma_coding_block_size,
            sps.max_transform_hierarchy_depth_intra,
            sps.max_transform_hierarchy_depth_inter,
            pps.init_qp_minus26 as u8,
            pps.diff_cu_qp_delta_depth,
            pps.cb_qp_offset as u8,
            pps.cr_qp_offset as u8,
            pps.log2_parallel_merge_level_minus2,
            pps.num_tile_columns_minus1,
            pps.num_tile_rows_minus1,
        ],
        colunas: pps.column_width_minus1.map(|x| x as u16),
        linhas: pps.row_height_minus1.map(|x| x as u16),
        campos_fatia: bits(&[
            b(pps.lists_modification_present_flag),
            b(sps.long_term_ref_pics_present_flag),
            b(sps.temporal_mvp_enabled_flag),
            b(pps.cabac_init_present_flag),
            b(pps.output_flag_present_flag),
            b(pps.dependent_slice_segments_enabled_flag),
            b(pps.slice_chroma_qp_offsets_present_flag),
            b(sps.sample_adaptive_offset_enabled_flag),
            b(pps.deblocking_filter_override_enabled_flag),
            b(pps.deblocking_filter_disabled_flag),
            b(pps.slice_segment_header_extension_present_flag),
            b(tipo.is_irap()),
            b(tipo.is_idr()),
            b(tipo.is_irap()),
        ]),
        bytes_fatia: [
            sps.log2_max_pic_order_cnt_lsb_minus4,
            sps.num_short_term_ref_pic_sets,
            sps.num_long_term_ref_pics_sps,
            pps.num_ref_idx_l0_default_active_minus1,
            pps.num_ref_idx_l1_default_active_minus1,
            pps.beta_offset_div2 as u8,
            pps.tc_offset_div2 as u8,
            pps.num_extra_slice_header_bits,
        ],
        st_rps_bits: h.st_rps_bits,
        reserva: [0; 8],
    }
}

fn param_fatia(h: &SliceHeader, tamanho: usize, l0: [u8; 15], ultima: bool) -> ParamFatia {
    let b = |x: bool| (x as u32, 1);
    ParamFatia {
        tamanho: tamanho as u32,
        inicio: 0,
        marca: 0,
        inicio_dados: h.header_bit_size.div_ceil(8),
        endereco: h.segment_address,
        listas: [l0, [0xff; 15]],
        campos: bits(&[
            b(ultima),
            b(h.dependent_slice_segment_flag),
            (h.type_ as u32, 2),
            (h.colour_plane_id as u32, 2),
            b(h.sao_luma_flag),
            b(h.sao_chroma_flag),
            b(h.mvd_l1_zero_flag),
            b(h.cabac_init_flag),
            b(h.temporal_mvp_enabled_flag),
            b(h.deblocking_filter_disabled_flag),
            b(h.collocated_from_l0_flag),
            b(h.loop_filter_across_slices_enabled_flag),
        ]),
        bytes: [
            if h.temporal_mvp_enabled_flag { h.collocated_ref_idx } else { 0xff },
            h.num_ref_idx_l0_active_minus1,
            h.num_ref_idx_l1_active_minus1,
            h.qp_delta as u8,
            h.cb_qp_offset as u8,
            h.cr_qp_offset as u8,
            h.beta_offset_div2 as u8,
            h.tc_offset_div2 as u8,
        ],
        pesos: [0; 182],
        merge: h.five_minus_max_num_merge_cand,
        entradas: h.num_entry_point_offsets as u16,
        entradas_inicio: 0,
        emulacao: h.n_emulation_prevention_bytes as u16,
        reserva: [0; 2],
    }
}

/// Buffers de um quadro, soltos no fim aconteça o que acontecer.
struct Buffers<'a>(&'a Contexto, Vec<u32>);

impl Buffers<'_> {
    fn por<T: ?Sized>(&mut self, tipo: c_int, dados: &T) -> Res<()> {
        let (c, mut id) = (self.0, 0);
        // a libva copia os dados na criação
        let st = unsafe { (c.va.api.vaCreateBuffer)(c.va.tela, c.id, tipo, size_of_val(dados) as c_uint, 1, dados as *const T as *mut c_void, &mut id) };
        c.va.ver("dados", st)?;
        self.1.push(id);
        Ok(())
    }
}

impl Drop for Buffers<'_> {
    fn drop(&mut self) {
        for b in &self.1 {
            unsafe { (self.0.va.api.vaDestroyBuffer)(self.0.va.tela, *b) };
        }
    }
}

/// Usado numa thread só (o leitor não é `Send`).
pub struct Decodificador {
    leitor: Parser,
    ctx: Option<Contexto>,
    /// Referências: (ordem, imagem).
    refs: Vec<(i32, Arc<Superficie>)>,
    /// Ordem do último quadro; `None` = esperando um quadro-chave.
    anterior: Option<i32>,
    va: Arc<Va>,
}

impl Decodificador {
    pub fn novo() -> Res<Decodificador> {
        Ok(Decodificador { leitor: Parser::default(), ctx: None, refs: Vec::new(), anterior: None, va: Va::abrir()? })
    }

    /// Um quadro inteiro (Annex B) → a imagem pronta. Depois de um erro só um quadro-chave serve.
    pub fn decodificar(&mut self, quadro: &[u8]) -> Res<Imagem> {
        let r = self.tentar(quadro);
        if r.is_err() {
            self.anterior = None;
            self.refs.clear();
        }
        r
    }

    fn tentar(&mut self, quadro: &[u8]) -> Res<Imagem> {
        let mut fatias = Vec::new();
        let mut c = Cursor::new(quadro);
        while let Ok(n) = Nalu::<NaluHeader>::next(&mut c) {
            match n.header.type_ {
                NaluType::VpsNut => drop(self.leitor.parse_vps(&n)?),
                NaluType::SpsNut => drop(self.leitor.parse_sps(&n)?),
                NaluType::PpsNut => {
                    let p = self.leitor.parse_pps(&n)?;
                    // o leitor estoura com mais de 32 faixas; a NVENC não divide o quadro assim
                    if p.tiles_enabled_flag || p.entropy_coding_sync_enabled_flag {
                        return Err("vídeo: tipo de HEVC que a Ilhota não usa".into());
                    }
                }
                t if (t as u32) < 32 => fatias.push(self.leitor.parse_slice_header(n)?),
                _ => {}
            }
        }
        let f = fatias.first().ok_or("vídeo: quadro vazio")?;
        let (h, tipo) = (&f.header, f.nalu.header.type_);
        let pps = self.leitor.get_pps(h.pic_parameter_set_id).ok_or("vídeo: falta o PPS")?.clone();
        let sps = pps.sps.clone();
        if sps.bit_depth_luma_minus8 + sps.bit_depth_chroma_minus8 > 0
            || sps.chroma_format_idc != 1
            || sps.scaling_list_enabled_flag
            || pps.weighted_pred_flag
            || sps.long_term_ref_pics_present_flag
            || fatias.iter().any(|f| f.header.type_.is_b() || f.header.dependent_slice_segment_flag)
        {
            return Err("vídeo: tipo de HEVC que a Ilhota não usa".into());
        }

        // ordem do quadro (8.3.1): os bits de baixo vêm no cabeçalho, os de cima se deduzem
        let volta = 1i32 << (sps.log2_max_pic_order_cnt_lsb_minus4 + 4);
        let poc = if tipo.is_irap() {
            h.pic_order_cnt_lsb as i32
        } else {
            let a = self.anterior.ok_or("vídeo: esperando um quadro-chave")?;
            let p = (a & !(volta - 1)) + h.pic_order_cnt_lsb as i32;
            if p - a > volta / 2 { p - volta } else if a - p >= volta / 2 { p + volta } else { p }
        };

        let tam = (sps.pic_width_in_luma_samples, sps.pic_height_in_luma_samples, sps.max_dpb_size().min(16));
        if self.ctx.as_ref().is_none_or(|c| c.tamanho != tam) {
            if !tipo.is_irap() {
                return Err("vídeo: o tamanho mudou sem quadro-chave".into());
            }
            self.refs.clear();
            self.ctx = None;
            self.ctx = Some(Contexto::novo(&self.va, tam)?);
        }
        let ctx = self.ctx.as_ref().unwrap();

        // referências deste quadro (8.3.2): (ordem, usada agora)
        let mut usa: Vec<(i32, bool)> = Vec::new();
        if !tipo.is_irap() {
            let r = if h.short_term_ref_pic_set_sps_flag { sps.short_term_ref_pic_set.get(h.curr_rps_idx as usize).ok_or("vídeo: referência inválida")? } else { &h.short_term_ref_pic_set };
            usa.extend((0..r.num_negative_pics as usize).map(|i| (poc + r.delta_poc_s0[i], r.used_by_curr_pic_s0[i])));
        }
        self.refs.retain(|(p, _)| usa.iter().any(|u| u.0 == *p));
        let mut fotos = [SEM_FOTO; 15];
        for (f, (p, s)) in fotos.iter_mut().zip(&self.refs) {
            // 0x10 = usada agora, anterior
            let marcas = if usa.contains(&(*p, true)) { 0x10 } else { 0 };
            *f = Foto { id: s.id, poc: *p, marcas, reserva: [0; 4] };
        }
        let agora: Vec<u8> = usa.iter().filter(|u| u.1).map(|u| self.refs.iter().position(|r| r.0 == u.0).map(|i| i as u8)).collect::<Option<_>>().ok_or("vídeo: falta um quadro anterior")?;

        let alvo = ctx.livre()?;
        let mut b = Buffers(ctx, Vec::with_capacity(1 + fatias.len() * 2));
        b.por(0, &param_quadro(&sps, &pps, tipo, h, Foto { id: alvo.id, poc, marcas: 0, reserva: [0; 4] }, fotos))?;
        for (i, f) in fatias.iter().enumerate() {
            let h = &f.header;
            let mut l0 = [0xff; 15];
            if h.type_.is_p() {
                if agora.is_empty() {
                    return Err("vídeo: falta um quadro anterior".into());
                }
                let m = &h.ref_pic_list_modification;
                for (k, o) in l0.iter_mut().enumerate().take(h.num_ref_idx_l0_active_minus1 as usize + 1) {
                    let j = if m.ref_pic_list_modification_flag_l0 { m.list_entry_l0[k] as usize } else { k };
                    *o = agora[j % agora.len()];
                }
            }
            let dados = f.nalu.as_ref();
            b.por(4, &param_fatia(h, dados.len(), l0, i + 1 == fatias.len()))?;
            b.por(5, dados)?;
        }
        let (va, api) = (&ctx.va, &ctx.va.api);
        unsafe {
            va.ver("começar", (api.vaBeginPicture)(va.tela, ctx.id, alvo.id))?;
            let st = (api.vaRenderPicture)(va.tela, ctx.id, b.1.as_mut_ptr(), b.1.len() as c_int);
            // o fim é obrigatório mesmo se o meio falhou
            let fim = (api.vaEndPicture)(va.tela, ctx.id);
            va.ver("decodificar", st)?;
            va.ver("terminar", fim)?;
            va.ver("esperar", (api.vaSyncSurface)(va.tela, alvo.id))?;
        }
        drop(b);
        self.anterior = Some(poc);
        self.refs.push((poc, alvo.clone()));
        let v = sps.visible_rectangle();
        Ok(Imagem { sup: alvo, largura: v.max.x, altura: v.max.y })
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::process::Command;

    /// Corta um fluxo de uma fatia por quadro: cada quadro acaba depois da fatia.
    fn quadros(d: &[u8]) -> Vec<&[u8]> {
        let ini: Vec<usize> = (0..d.len() - 3).filter(|i| d[*i..*i + 3] == [0, 0, 1]).collect();
        let (mut o, mut de) = (Vec::new(), 0);
        for (k, i) in ini.iter().enumerate() {
            if (d[i + 3] >> 1 & 63) < 32 {
                let ate = ini.get(k + 1).copied().unwrap_or(d.len());
                o.push(&d[de..ate]);
                de = ate;
            }
        }
        o
    }

    /// Lê a imagem de volta (NV12) só para comparar.
    fn ler(i: &Imagem) -> Vec<u8> {
        let api = &i.sup.va.api;
        let lib = unsafe { libc::dlopen(c"libva.so.2".as_ptr(), libc::RTLD_NOW) };
        let f = |n: &CStr| unsafe { libc::dlsym(lib, n.as_ptr()) };
        #[repr(C)]
        #[derive(Default)]
        struct Fmt([u32; 12]);
        #[repr(C)]
        #[derive(Default)]
        struct Img { id: u32, fmt: Fmt, buf: u32, l: u16, a: u16, tam: u32, n: u32, linha: [u32; 3], ini: [u32; 3], resto: [u32; 16] }
        let (mut img, mut p) = (Img::default(), std::ptr::null_mut::<u8>());
        let mut fmt = Fmt::default();
        (fmt.0[0], fmt.0[1], fmt.0[2]) = (NV12, 1, 12);
        let t = i.sup.va.tela;
        let (l, a) = (i.largura as usize, i.altura as usize);
        let mut o = Vec::with_capacity(l * a * 3 / 2);
        unsafe {
            let criar: unsafe extern "C" fn(Tela, *mut Fmt, c_int, c_int, *mut Img) -> c_int = std::mem::transmute(f(c"vaCreateImage"));
            let pegar: unsafe extern "C" fn(Tela, u32, c_int, c_int, c_uint, c_uint, u32) -> c_int = std::mem::transmute(f(c"vaGetImage"));
            let mapear: unsafe extern "C" fn(Tela, u32, *mut *mut u8) -> c_int = std::mem::transmute(f(c"vaMapBuffer"));
            let soltar: unsafe extern "C" fn(Tela, u32) -> c_int = std::mem::transmute(f(c"vaUnmapBuffer"));
            let apagar: unsafe extern "C" fn(Tela, u32) -> c_int = std::mem::transmute(f(c"vaDestroyImage"));
            assert_eq!(criar(t, &mut fmt, i.sup.largura as _, i.sup.altura as _, &mut img), 0);
            assert_eq!(pegar(t, i.sup.id, 0, 0, i.sup.largura, i.sup.altura, img.id), 0);
            assert_eq!(mapear(t, img.buf, &mut p), 0);
            for (plano, linhas) in [(0, a), (1, a / 2)] {
                for y in 0..linhas {
                    o.extend(std::slice::from_raw_parts(p.add(img.ini[plano] as usize + y * img.linha[plano] as usize), l));
                }
            }
            soltar(t, img.buf);
            apagar(t, img.id);
        }
        let _ = api;
        o
    }

    /// Precisa da placa e do ffmpeg: `cargo test vaapi -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn igual_ao_ffmpeg() {
        let dir = std::env::temp_dir().join(format!("ilhota-hevc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ff = |a: &str, sai: &str| {
            let ok = Command::new("ffmpeg").current_dir(&dir).args(["-v", "error", "-y"]).args(a.split(' ')).arg(sai).status().unwrap();
            assert!(ok.success(), "{a}");
        };
        let cena = "-f lavfi -i testsrc2=s=1920x1080:r=60 -frames:v 60 -pix_fmt yuv420p";
        ff(&format!("{cena} -c:v libx265 -preset ultrafast -x265-params log-level=error:bframes=0:ref=3:weightp=0:slices=1:wpp=0:keyint=40:repeat-headers=1"), "x265.h265");
        ff("-vaapi_device /dev/dri/renderD128 -f lavfi -i testsrc2=s=1920x1080:r=60 -frames:v 60 -vf format=nv12,hwupload -c:v hevc_vaapi -bf 0 -b:v 30M -g 600", "placa.h265");
        for nome in ["x265", "placa"] {
            let d = std::fs::read(dir.join(format!("{nome}.h265"))).unwrap();
            ff(&format!("-i {nome}.h265 -pix_fmt nv12 -f rawvideo"), &format!("{nome}.yuv"));
            let certo = std::fs::read(dir.join(format!("{nome}.yuv"))).unwrap();
            let mut dec = Decodificador::novo().unwrap();
            let q = quadros(&d);
            assert_eq!(q.len(), 60);
            assert!(dec.decodificar(q[1]).is_err(), "sem quadro-chave");
            let (mut soma, mut pior) = (0, 0);
            for (i, (q, c)) in q.iter().zip(certo.chunks(1920 * 1080 * 3 / 2)).enumerate() {
                let t = std::time::Instant::now();
                let im = dec.decodificar(q).unwrap();
                let us = t.elapsed().as_micros();
                if i > 0 {
                    (soma, pior) = (soma + us, pior.max(us));
                }
                assert_eq!((im.largura, im.altura), (1920, 1080));
                assert!(ler(&im) == c, "{nome}: quadro {i} diferente");
                if i == 0 {
                    println!("{nome}: modificador {:#x}, planos {:?}", im.sup.modificador, im.sup.planos);
                }
            }
            println!("{nome}: {} µs em média, pior {pior}", soma / 59);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
