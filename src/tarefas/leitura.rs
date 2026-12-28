//! O desenho do monitor na área de trabalho e o que ele mostra, igual nos dois sistemas.

use super::base::*;
use crate::render::{Align, Color, Rect};
use std::collections::VecDeque;

/// Tamanho lógico.
pub const LARGURA: f32 = 264.0;
pub const ALTURA: f32 = 232.0;

/// Uma leitura da thread de amostra.
#[derive(Clone, Copy, Default)]
pub struct Amostra {
    pub cpu: f32,
    pub mem_usada: f32,
    pub mem_total: f32,
    pub gpu: Option<f32>,
    pub baixar: f64,
    pub enviar: f64,
}

/// O que o desenho mostra: valores atuais e o histórico curto (CPU, memória e GPU em 0..1, rede em bytes/s).
#[derive(Default)]
pub struct Leitura {
    pub cpu: f32,
    pub mem: f32,
    pub gpu: Option<f32>,
    pub baixar: f64,
    pub enviar: f64,
    pub hist: [VecDeque<f32>; 4],
}

impl Leitura {
    pub fn guardar(&mut self, a: Amostra) {
        self.cpu = a.cpu;
        self.mem = if a.mem_total > 0.0 { a.mem_usada / a.mem_total } else { 0.0 };
        self.gpu = a.gpu;
        (self.baixar, self.enviar) = (a.baixar, a.enviar);
        for (h, v) in self.hist.iter_mut().zip([self.cpu, self.mem, self.gpu.unwrap_or(0.0), (a.baixar + a.enviar) as f32]) {
            h.push_back(v);
            while h.len() > PONTOS {
                h.pop_front();
            }
        }
    }
}

/// Desenha o monitor em `area` (`LARGURA` x `ALTURA` lógicos).
pub fn desenhar(ui: &mut Ui, area: Rect, l: &Leitura) {
    ui.moldura(area, 10.0, cor::FUNDO, cor::BORDA);
    let (m, vao) = (ui.px(8.0), ui.px(6.0));
    let lh = (area.h - 2.0 * m - 3.0 * vao) / 4.0;
    let pico = l.hist[3].iter().copied().fold(102_400.0f32, f32::max);
    let linhas: [(&str, Color, f32); 4] = [("CPU", cor::CPU, 1.0), ("Memória", cor::MEM, 1.0), ("GPU", cor::GPU, 1.0), ("Rede", cor::REDE, pico)];
    for (i, (nome, c, max)) in linhas.into_iter().enumerate() {
        let rc = Rect::new(area.x + m, (area.y + m + i as f32 * (lh + vao)).round(), area.w - 2.0 * m, lh.floor());
        ui.cartao(rc);
        ui.texto(nome, Rect::new(rc.x + ui.px(10.0), rc.y, ui.px(60.0), rc.h), 12.0, cor::TEXTO2, Align::Left);
        let gr = Rect::new(rc.x + ui.px(68.0), rc.y + ui.px(9.0), ui.px(84.0), rc.h - ui.px(18.0));
        ui.grafico(gr, &Grafico { dados: &l.hist[i], tracejado: None, max, cor: c, grade: false });
        let vr = Rect::new(gr.x + gr.w + ui.px(6.0), rc.y, rc.x + rc.w - gr.x - gr.w - ui.px(16.0), rc.h);
        if i == 3 {
            let meia = (rc.h / 2.0).floor();
            ui.texto(&format!("↓ {}", taxa(l.baixar)), Rect::new(vr.x, vr.y + ui.px(3.0), vr.w, meia - ui.px(3.0)), 11.5, cor::TEXTO, Align::Right);
            ui.texto(&format!("↑ {}", taxa(l.enviar)), Rect::new(vr.x, vr.y + meia, vr.w, meia - ui.px(3.0)), 11.5, cor::TEXTO, Align::Right);
        } else {
            let v = [Some(l.cpu), Some(l.mem), l.gpu][i];
            let t = v.map_or("—".to_string(), |v| format!("{:.0}%", v * 100.0));
            ui.forte(&t, vr, 16.0, cor::TEXTO, Align::Right);
        }
    }
}
