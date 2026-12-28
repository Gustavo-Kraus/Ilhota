//! O que aparece na janela do gerenciador, igual nos dois sistemas: barra de título com
//! a busca, abas, barra de estado e a digitação. Nada daqui fala com o sistema.

use super::ajustes::INTERVALOS;
use super::base::*;
use super::gravacao::{self, Gravador};
use super::pagina::{series, Dados, Efeito, Pagina, VK_ESCAPE, VK_TAB};
use super::paginas;
use super::tipos::{Bateria, Composicao, Disco, Ficha, Gpu, Proc, Rede, Totais};
use crate::platform::por_sistema;
use crate::render::{Align, Rect, Renderer};

pub const LARGURA: f32 = 1280.0;
pub const ALTURA: f32 = 800.0;
pub const MIN_L: f32 = 1000.0;
pub const MIN_A: f32 = 640.0;
pub const TITULO_H: f32 = 48.0;
const PAGINA_Y: f32 = 87.0;
const STATUS_H: f32 = 31.0;
/// Handles no Windows; arquivos abertos no Linux.
pub const ARQUIVOS: &str = por_sistema("Identificadores", "Arquivos abertos");
/// Memória do próprio kernel.
pub const MEM_KERNEL: &str = por_sistema("Pool paginado", "Kernel");
pub const ICONE: &str = "ilhota:tarefas";

/// Tudo que aparece na janela, sem nada do Windows: o `--snapshot` usa o mesmo.
pub struct Casca {
    pub aba: usize,
    pub paginas: Vec<Box<dyn Pagina>>,
    pub dados: Dados,
    pub pausado: bool,
    pub fixada: bool,
    pub maximizada: bool,
    /// A busca está com o foco (Ctrl+F ou clique).
    pub buscando: bool,
}

impl Casca {
    pub fn nova(dados: Dados) -> Casca {
        Casca { aba: 0, paginas: paginas::todas(), dados, pausado: false, fixada: false, maximizada: false, buscando: false }
    }

    pub fn ir_para(&mut self, aba: usize) {
        self.aba = aba.min(self.paginas.len() - 1);
        self.buscando = false;
    }

    /// Amostra nova. Falso = nada muda na tela.
    pub fn receber(&mut self, procs: Vec<Proc>, tot: Totais, gravador: &mut Gravador) -> bool {
        // o histórico continua com a tela pausada ou minimizada
        if self.dados.ajustes.gravar {
            gravador.somar(&procs, &tot);
            gravador.talvez_gravar(&gravacao::pasta(), self.dados.ajustes.retencao_dias);
        }
        if self.pausado {
            return false;
        }
        self.dados.procs = procs;
        self.dados.tot = tot;
        self.dados.registrar();
        for p in &mut self.paginas {
            p.amostra(&self.dados);
        }
        true
    }

    /// Texto digitado vai para a busca da página (se ela tiver). Falso = ignorado.
    pub fn caractere(&mut self, ch: u32) -> bool {
        if !(ch >= 0x20 || ch == 0x08 || ch == 0x16) {
            return false;
        }
        let p = &mut self.paginas[self.aba];
        match p.busca() {
            Some(t) => {
                let mut caret = t.chars().count();
                crate::edit_char(t, &mut caret, ch);
                p.buscou();
            }
            None => p.caractere(ch),
        }
        true
    }

    /// Tecla (código do Windows). `None` = não tratou.
    pub fn tecla(&mut self, vk: u16, ctrl: bool, shift: bool) -> Option<Efeito> {
        let n = self.paginas.len();
        let aba = self.aba;
        let p = &mut self.paginas[aba];
        match vk {
            v if ctrl && v == VK_TAB.0 => self.ir_para((aba + if shift { n - 1 } else { 1 }) % n),
            v if ctrl && v == b'F' as u16 => self.buscando = p.dica_busca().is_some(),
            v if v == VK_ESCAPE.0 => {
                let tinha = p.busca().is_some_and(|t| {
                    let tinha = !t.is_empty();
                    t.clear();
                    tinha
                });
                if tinha {
                    p.buscou();
                } else if !std::mem::take(&mut self.buscando) {
                    return p.tecla(vk, ctrl, &self.dados);
                }
            }
            _ => return p.tecla(vk, ctrl, &self.dados),
        }
        Some(Efeito::Nada)
    }
}

/// Botões do canto: fixar (só no Windows: o Wayland não deixa), minimizar, maximizar, fechar.
pub fn botoes_janela(w: f32, s: f32) -> Vec<(Rect, Id)> {
    let (cw, h) = ((46.0 * s).round(), (32.0 * s).round());
    let at = |k: usize| Rect::new(w - cw * (4 - k) as f32, 0.0, cw, h);
    let mut v = vec![(at(1), Id::Minimizar), (at(2), Id::Maximizar), (at(3), Id::Fechar)];
    if cfg!(windows) {
        v.insert(0, (at(0), Id::Fixar));
    }
    v
}

pub fn area_busca(w: f32, s: f32) -> Rect {
    let largura = (384.0 * s).min(w - 440.0 * s).max(160.0 * s).round();
    Rect::new(((w - largura) / 2.0).round(), (8.0 * s).round(), largura, (32.0 * s).round())
}

pub fn desenhar(ui: &mut Ui, c: &mut Casca) {
    let (w, h) = (ui.r.width as f32, ui.r.height as f32);
    ui.hits.clear();
    ui.r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, cor::FUNDO);
    titulo(ui, c, w);
    abas(ui, c, w);
    let (x, y) = (ui.px(13.0), ui.px(PAGINA_Y));
    let area = Rect::new(x, y, w - 2.0 * x, (h - y - ui.px(STATUS_H)).max(0.0));
    ui.r.push_clip(area);
    c.paginas[c.aba].desenhar(ui, area, &c.dados);
    ui.r.pop_clip();
    estado(ui, c, w, h);
}

fn titulo(ui: &mut Ui, c: &mut Casca, w: f32) {
    let s = ui.r.scale;
    let ic = Rect::new(ui.px(18.0), ui.px(13.0), ui.px(22.0), ui.px(22.0));
    ui.r.draw_image(ICONE, ic, 1.0);
    ui.texto("Gerenciador de tarefas", Rect::new(ui.px(50.0), ui.px(8.0), ui.px(220.0), ui.px(32.0)), 13.5, cor::TEXTO, Align::Left);

    // página sem busca não mostra a caixa
    if c.paginas[c.aba].dica_busca().is_some() {
        let cx = area_busca(w, s);
        ui.moldura(cx, 5.0, cor::CARTAO, cor::BORDA);
        ui.hit(cx, Id::Busca);
        if c.buscando {
            let um = ui.px(2.0);
            ui.r.round_rect(Rect::new(cx.x + um, cx.y + cx.h - um, cx.w - 2.0 * um, um), um / 2.0, cor::DESTAQUE);
        }
        ui.icone('\u{E721}', Rect::new(cx.x + ui.px(10.0), cx.y, ui.px(18.0), cx.h), 13.0, cor::TEXTO2);
        let pag = &mut c.paginas[c.aba];
        let dica = pag.dica_busca();
        let texto = pag.busca().map(|t| t.clone()).unwrap_or_default();
        let tr = Rect::new(cx.x + ui.px(34.0), cx.y, cx.w - ui.px(96.0), cx.h);
        if texto.is_empty() {
            ui.texto(dica.unwrap_or("Pesquisar"), tr, 13.0, cor::TEXTO3, Align::Left);
        } else {
            ui.texto(&texto, tr, 13.0, cor::TEXTO, Align::Left);
        }
        if c.buscando && dica.is_some() {
            let tw = ui.largura(&texto, 13.0).min(tr.w);
            ui.r.round_rect(Rect::new(tr.x + tw, cx.y + ui.px(8.0), ui.px(1.0), cx.h - ui.px(16.0)), 0.0, cor::TEXTO);
        }
        let atalho = Rect::new(cx.x + cx.w - ui.px(52.0), cx.y + ui.px(6.0), ui.px(43.0), cx.h - ui.px(12.0));
        ui.moldura(atalho, 3.0, cor::CARTAO, cor::BORDA);
        ui.texto("Ctrl+F", atalho, 11.0, cor::TEXTO2, Align::Center);
    }

    for (rc, id) in botoes_janela(w, s) {
        if ui.sobre(id) {
            ui.r.round_rect(rc, 0.0, if id == Id::Fechar { [0.77, 0.17, 0.11, 1.0] } else { cor::HOVER_FORTE });
        }
        let glifo = match id {
            Id::Fixar if c.fixada => '\u{E840}',
            Id::Fixar => '\u{E718}',
            Id::Minimizar => '\u{E921}',
            Id::Maximizar if c.maximizada => '\u{E923}',
            Id::Maximizar => '\u{E922}',
            _ => '\u{E8BB}',
        };
        let tam = if id == Id::Fixar { 13.0 } else { 10.0 };
        ui.icone(glifo, rc, tam, if id == Id::Fixar && c.fixada { cor::DESTAQUE } else { cor::TEXTO });
        ui.hit(rc, id);
    }
}

fn abas(ui: &mut Ui, c: &Casca, w: f32) {
    let mut x = ui.px(11.0);
    for (i, nome) in paginas::ABAS.iter().enumerate() {
        let tw = ui.largura(nome, 13.0).ceil() + ui.px(28.0);
        let rc = Rect::new(x, ui.px(49.0), tw, ui.px(31.0));
        let id = Id::Aba(i);
        let marcada = c.aba == i;
        if !marcada && ui.sobre(id) {
            let raio = ui.px(5.0);
            ui.r.round_rect(rc, raio, cor::HOVER);
        }
        if marcada {
            ui.forte(nome, rc, 13.0, cor::TEXTO, Align::Center);
            let (lw, lh) = (ui.px(16.0), ui.px(3.0));
            ui.r.round_rect(Rect::new((x + (tw - lw) / 2.0).round(), ui.px(75.0), lw, lh), lh / 2.0, cor::DESTAQUE);
        } else {
            ui.texto(nome, rc, 13.0, cor::TEXTO2, Align::Center);
        }
        ui.hit(rc, id);
        x += tw;
    }
    let botoes = c.paginas[c.aba].botoes(&c.dados);
    let lado = ui.px(31.0);
    let mut bx = w - ui.px(13.0);
    for b in botoes.iter().rev() {
        let largura = if b.texto.is_empty() { lado } else { ui.largura(b.texto, 13.0).ceil() + ui.px(42.0) };
        bx -= largura;
        ui.botao_icone(Rect::new(bx, ui.px(49.0), largura, lado), b.icone, b.texto, Id::Botao(b.id), b.marcado, b.ativo);
        bx -= ui.px(5.0);
    }
}

fn estado(ui: &mut Ui, c: &Casca, w: f32, h: f32) {
    let t = &c.dados.tot;
    let cy = h - (ui.px(STATUS_H) / 2.0).round();
    let linha = |x: f32, largura: f32, ui: &Ui| Rect::new(x, cy - ui.px(11.0), largura, ui.px(22.0));
    let mut x = ui.px(17.0);
    x += ui.pilula(x, cy, &format!("v{}", c.dados.versao), cor::TEXTO2) + ui.px(20.0);
    // à direita: usuário, pausa e intervalo
    let usuario = if c.dados.admin { "Administrador" } else { "Usuário padrão" };
    let uw = ui.largura(usuario, 12.0).ceil() + ui.px(40.0);
    let ur = linha(w - ui.px(15.0) - uw, uw, ui);
    ui.moldura(ur, 11.0, cor::FUNDO, cor::BORDA);
    ui.icone('\u{EA18}', Rect::new(ur.x + ui.px(9.0), ur.y, ui.px(14.0), ur.h), 12.0, cor::TEXTO2);
    ui.texto(usuario, Rect::new(ur.x + ui.px(28.0), ur.y, ur.w - ui.px(28.0), ur.h), 12.0, cor::TEXTO2, Align::Left);

    let pr = linha(ur.x - ui.px(40.0), ui.px(24.0), ui);
    if ui.sobre(Id::Pausa) || c.pausado {
        let raio = ui.px(4.0);
        ui.r.round_rect(pr, raio, cor::HOVER_FORTE);
    }
    ui.icone(if c.pausado { '\u{E768}' } else { '\u{E769}' }, pr, 11.0, cor::TEXTO2);
    ui.hit(pr, Id::Pausa);

    let intervalo = INTERVALOS.iter().find(|(ms, _)| *ms == c.dados.intervalo_ms).map_or("1 s", |(_, n)| n);
    let rotulo = if c.pausado { "Atualização pausada".to_string() } else { format!("Atualiza a cada {intervalo}") };
    let iw = ui.largura(&rotulo, 12.0).ceil() + ui.px(40.0);
    let ir = linha(pr.x - ui.px(4.0) - iw, iw, ui);
    if ui.sobre(Id::Intervalo) {
        let raio = ui.px(11.0);
        ui.r.round_rect(ir, raio, cor::HOVER);
    }
    ui.r.circle(ir.x + ui.px(11.0), cy, 3.0 * ui.r.scale, if c.pausado { cor::TEXTO3 } else { cor::DESTAQUE });
    ui.texto(&rotulo, Rect::new(ir.x + ui.px(20.0), ir.y, iw, ir.h), 12.0, cor::TEXTO2, Align::Left);
    ui.icone('\u{E70E}', Rect::new(ir.x + ir.w - ui.px(17.0), ir.y, ui.px(12.0), ir.h), 7.0, cor::TEXTO2);
    ui.hit(ir, Id::Intervalo);

    let itens = [
        ("Threads", inteiro(t.threads as u64)),
        (ARQUIVOS, inteiro(t.identificadores as u64)),
        ("Em cache", bytes(t.em_cache as f64)),
        (MEM_KERNEL, bytes(t.pool_paginado as f64)),
        ("Tempo ligado", duracao(t.ligado_ha)),
    ];
    for (nome, valor) in itens {
        let (nw, vw) = (ui.largura(nome, 12.0).ceil(), ui.largura(&valor, 12.0).ceil());
        let total = nw + ui.px(5.0) + vw;
        // na janela estreita, o que não cabe fica de fora
        if x + total > ir.x - ui.px(12.0) {
            break;
        }
        let r = linha(x, nw + 2.0, ui);
        ui.texto(nome, r, 12.0, cor::TEXTO3, Align::Left);
        let r = linha(x + nw + ui.px(5.0), vw + 2.0, ui);
        ui.texto(&valor, r, 12.0, cor::TEXTO2, Align::Left);
        x += total + ui.px(20.0);
    }
}

/// Dados falsos das imagens de teste: nada vem dos processos de verdade.
pub fn dados_falsos() -> Dados {
    const GB: u64 = 1 << 30;
    let p = |pid: u32, exe: &str, titulo: &str, cpu: f32, mb: u64, kbs: f64, janela: bool| {
        // o Explorer é pai dos aplicativos; dois terços da E/S são leitura
        let pai = match pid {
            4120 | 7204 | 9100 => 2256,
            4388 | 4410 => 4120,
            _ => 0,
        };
        let (ler, gravar) = (kbs * 682.0, kbs * 342.0);
        let gpu = match pid {
            4120 => 0.11,
            7204 => 0.018,
            _ => 0.0,
        };
        Proc { pid, exe: exe.into(), titulo: titulo.into(), cpu, mem: mb * 1_048_576, ler, gravar, janela, pai, criado: (pai != 0) as i64, gpu, suspenso: pid == 9100, eficiencia: pid == 1044, threads: 8 + pid % 40, tempo_cpu: cpu as u64 + pid as u64 * 1_000_000, ..Default::default() }
    };
    let mut procs = vec![
        p(4120, "firefox.exe", "Firefox", 0.031, 620, 180.0, true),
        p(4388, "firefox.exe", "Firefox", 0.008, 410, 0.0, false),
        p(4410, "firefox.exe", "Firefox", 0.002, 260, 0.0, false),
        p(7204, "code.exe", "Visual Studio Code", 0.062, 1480, 2400.0, true),
        p(9100, "spotify.exe", "Spotify", 0.008, 420, 12.0, true),
        p(2256, "explorer.exe", "Windows Explorer", 0.004, 190, 0.0, true),
        p(1044, "searchhost.exe", "Search", 0.0, 150, 0.0, false),
        p(1860, "msmpeng.exe", "Antimalware Service", 0.019, 310, 900.0, false),
        p(988, "audiodg.exe", "Isolamento de áudio", 0.006, 24, 0.0, false),
        p(4, "System", "System", 0.011, 2, 6400.0, false),
    ];
    for i in 0..8 {
        procs.push(p(3000 + i, &format!("servico{i}.exe"), &format!("Serviço de exemplo {}", i + 1), 0.0, 30 - i as u64 * 3, 0.0, false));
    }
    let tot = Totais {
        cpu: 0.17,
        cpu_nome: "AMD Ryzen 7 5700X 8-Core Processor".into(),
        nucleos: 16,
        por_nucleo: Vec::new(),
        mem_usada: 11_700 * 1_048_576,
        mem_total: 32_700 * 1_048_576,
        confirmada: 15_300 * 1_048_576,
        limite: 37_500 * 1_048_576,
        em_cache: 7_900 * 1_048_576,
        pool_paginado: 640 * 1_048_576,
        disco_ativo: 0.04,
        disco_ler: 2.1 * 1_048_576.0,
        disco_gravar: 640.0 * 1024.0,
        net_baixar: 1.4 * 1_048_576.0,
        net_enviar: 90.0 * 1024.0,
        gpu: Some(0.12),
        gpu_temp: Some(46),
        vram: Some((2_100 * 1_048_576, 12_288 * 1_048_576)),
        processos: 214,
        threads: 3120,
        identificadores: 98_400,
        ligado_ha: 3 * 86400 + 4 * 3600 + 12 * 60 + 9,
        kernel: 0.06,
        cpu_ghz: 4.12,
        discos: vec![
            Disco { num: 0, letras: "C:".into(), modelo: "SSD Exemplo 1 TB".into(), tipo: "SSD (NVMe)".into(), capacidade: 1000 * GB, ativo: 0.04, ler: 2.1 * 1_048_576.0, gravar: 640.0 * 1024.0, resposta_ms: 0.4, fila: 0.0, temp: Some(48) },
            Disco { num: 1, letras: "D: E:".into(), modelo: "HD Exemplo 2 TB".into(), tipo: "HD (SATA)".into(), capacidade: 2000 * GB, ..Default::default() },
        ],
        redes: vec![
            Rede { id: 1, nome: "Ethernet".into(), adaptador: "Placa de rede de exemplo 2.5GbE".into(), tipo: "Ethernet".into(), baixar: 1.4 * 1_048_576.0, enviar: 90.0 * 1024.0, velocidade: 1_000_000_000, mac: "02-00-00-AA-BB-CC".into(), ipv4: vec!["192.168.0.10".into()], ipv6: vec!["fe80::1".into()] },
            Rede { id: 2, nome: "vEthernet (WSL)".into(), adaptador: "Adaptador virtual de exemplo".into(), tipo: "Ethernet".into(), velocidade: 10_000_000_000, mac: "02-00-00-DD-EE-FF".into(), ..Default::default() },
        ],
        gpus: vec![Gpu { id: 1, nome: "Placa de vídeo de exemplo 12 GB".into(), uso: 0.12, motores: [0.12, 0.02, 0.05, 0.0], dedicada: 2_100 * 1_048_576, dedicada_total: 12 * GB, compartilhada: 300 * 1_048_576, compartilhada_total: 16 * GB, temp: Some(46), driver: "32.0.0.1000".into() }],
        troca: None,
        bateria: Some(Bateria { carga: 0.84, na_tomada: false, restante_s: Some(2 * 3600 + 31 * 60), cheia_mwh: Some(52_000), projeto_mwh: Some(57_000), taxa_mw: Some(-18_500) }),
        composicao: Composicao { modificada: 300 * 1_048_576, reserva: 12_000 * 1_048_576, livre: 9_000 * 1_048_576, comprimida: 900 * 1_048_576 },
        ficha: std::sync::Arc::new(Ficha { cpu_base_ghz: 3.4, soquetes: 1, nucleos: 8, hibrido: None, l1: 512 << 10, l2: 4 << 20, l3: 32 << 20, virtualizacao: true, mem_mhz: Some(3200), slots: Some((2, 4)), formato: Some("DIMM"), reservada: Some(68 * 1_048_576), sistema: "Windows 11 25H2".into(), computador: "PC-EXEMPLO".into() }),
    };
    let mut d = Dados { procs, tot, intervalo_ms: 1000, versao: "1.0.0", ..Default::default() };
    let onda = |i: usize, k: f32| (i as f32 * 0.31 + k).sin() * 0.5 + (i as f32 * 0.83 + k).sin() * 0.25;
    for i in 0..PONTOS {
        for (k, h) in d.hist.iter_mut().enumerate() {
            let base = [0.22, 0.36, 0.08, 900_000.0, 0.15][k];
            let o = onda(i, k as f32);
            h.push_back(if k == 1 { base + o * 0.02 } else { (base * (1.0 + o)).max(0.0) });
        }
        d.hist_envio.push_back((250_000.0 * (1.0 + onda(i, 2.0))).max(0.0));
    }
    d.hist_kernel = d.hist[0].iter().enumerate().map(|(i, v)| v * (0.35 + 0.08 * onda(i, 3.0))).collect();
    // cada série por aparelho ondula em volta do valor atual
    for i in 0..PONTOS {
        for (k, (chave, a, b)) in series(&d.tot).into_iter().enumerate() {
            let o = 1.0 + onda(i, k as f32);
            let fixo = if chave == "b" || chave.starts_with("gm") { 1.0 } else { o.max(0.0) };
            let h = d.hist_disp.entry(chave).or_default();
            h.0.push_back(a * fixo);
            h.1.push_back(b * fixo);
        }
    }
    d.hist_nucleos = (0..16).map(|n| (0..PONTOS).map(|i| (0.2 + 0.18 * ((i as f32 * 0.29 + n as f32 * 1.7).sin() + (i as f32 * 0.77 + n as f32).sin() * 0.4)).clamp(0.0, 1.0)).collect()).collect();
    d
}

/// Fotos das páginas com dados de mentira (80 a 89).
pub fn snapshot(dir: &str, fonte: &str, icone: fn(&mut Renderer)) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let s = 1.25;
    let mut r = Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, fonte).map_err(|e| format!("{e:?}"))?;
    icone(&mut r);
    let mut ui = Ui::new(r);
    let mut c = Casca::nova(dados_falsos());
    for p in &mut c.paginas {
        p.dados_falsos();
    }
    let outras = ["83-tarefas-servicos", "84-tarefas-inicializacao", "85-tarefas-conexoes", "86-tarefas-historico", "87-tarefas-componentes", "88-tarefas-ajustes", "89-tarefas-sobre"];
    let mut casos = vec![(0, "80-tarefas-processos"), (1, "81-tarefas-desempenho"), (1, "82-tarefas-nucleos")];
    casos.extend(outras.into_iter().enumerate().map(|(i, n)| (i + 2, n)));
    for (aba, nome) in casos {
        c.aba = aba;
        if nome == "82-tarefas-nucleos" {
            let _ = c.paginas[aba].clicar(Id::Botao(1), &c.dados);
        }
        // cada quadro termina no save_png; o primeiro aquece as fontes
        for _ in 0..2 {
            ui.r.begin();
            desenhar(&mut ui, &mut c);
            ui.r.save_png(&format!("{dir}/{nome}.png")).map_err(|e| format!("{e:?}"))?;
        }
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Quanto custa cada quadro: `cargo test --release custo_do_quadro -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn custo_do_quadro() {
        let s = 1.25;
        let mut ui = Ui::new(Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, "").unwrap());
        let mut c = Casca::nova(dados_falsos());
        c.paginas.iter_mut().for_each(|p| p.dados_falsos());
        let mut tela = vec![0u8; ui.r.width as usize * ui.r.height as usize * 4];
        let mut medir = |nome: &str, f: &mut dyn FnMut()| {
            (0..3).for_each(|_| f());
            let t = std::time::Instant::now();
            (0..30).for_each(|_| f());
            println!("{nome:<16} {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / 30.0);
        };
        medir("limpar", &mut || ui.r.begin());
        medir("fundo", &mut || ui.r.round_rect(Rect::new(0.0, 0.0, 1600.0, 1000.0), 0.0, cor::FUNDO));
        medir("copiar", &mut || ui.r.copy_bgra(&mut tela));
        let pts: Vec<(f32, f32)> = (0..237).map(|i| (300.0 + i as f32 * 5.0, 400.0 + (i as f32 * 0.2).sin() * 150.0)).collect();
        let mut area = pts.clone();
        area.extend([(1480.0, 620.0), (300.0, 620.0)]);
        medir("area", &mut || ui.r.fill_poly(&area, crate::render::with_alpha(cor::CPU, 0.13)));
        medir("traco", &mut || ui.r.stroke_poly(&pts, false, 1.75, cor::CPU, 0));
        medir("tracejado", &mut || ui.r.stroke_poly(&pts, false, 1.75, cor::CPU, 1));
        ui.r.push_clip(Rect::new(310.0, 200.0, 1160.0, 420.0));
        medir("area cortada", &mut || ui.r.fill_poly(&area, crate::render::with_alpha(cor::CPU, 0.13)));
        medir("traco cortado", &mut || ui.r.stroke_poly(&pts, false, 1.75, cor::CPU, 0));
        ui.r.pop_clip();
        medir("sob a curva", &mut || ui.r.sob_curva(&pts, 620.0, crate::render::with_alpha(cor::CPU, 0.13)));
        medir("risca a curva", &mut || ui.r.risca_curva(&pts, 1.75, cor::CPU, true));
        for (i, nome) in paginas::ABAS.iter().enumerate() {
            c.aba = i;
            medir(nome, &mut || {
                ui.r.begin();
                desenhar(&mut ui, &mut c);
            });
        }
    }
}
