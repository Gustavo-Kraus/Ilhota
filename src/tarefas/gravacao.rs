//! Histórico em disco: um ponto a cada 5 s, um arquivo por dia (hora local) em
//! `<config>/tarefas/historico/AAAA-MM-DD.jsonl`, uma linha JSON por ponto.
//! Linha cortada ou estragada é pulada; a retenção só apaga arquivos com esse nome.

use super::coleta::{Proc, Totais};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const PASSO_S: u64 = 5;
/// Processos guardados por ponto.
const TOPO: usize = 20;

// índices de `Ponto::s`
pub const CPU: usize = 0;
/// Memória em uso e total, em MB.
pub const MEM: usize = 1;
pub const MEM_TOTAL: usize = 2;
/// KB/s (leitura + gravação; baixar + enviar).
pub const DISCO: usize = 3;
pub const REDE: usize = 4;
/// Por mil; -1 = a máquina não informa.
pub const GPU: usize = 5;

/// (exe, processos, CPU por mil, memória MB, disco KB/s, GPU por mil)
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Linha(pub String, pub u32, pub u32, pub u32, pub u32, pub u32);

// `t` tem de ser o primeiro campo: `ler_momento` procura pelo começo da linha
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ponto {
    /// Segundos desde 1970 (UTC).
    pub t: i64,
    pub s: [i64; 6],
    #[serde(default)]
    pub p: Vec<Linha>,
}

#[derive(Deserialize)]
struct Resumo {
    t: i64,
    s: [i64; 6],
}

pub fn pasta() -> PathBuf {
    super::ajustes::pasta().join("historico")
}

pub fn agora() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Diferença da hora local para a UTC, em segundos.
/// shortcut: usa o fuso de agora para todo o histórico; com horário de verão, os
/// pontos do outro lado da virada aparecem 1 h deslocados.
pub fn fuso() -> i64 {
    let l = crate::platform::local_time();
    let local = dias(l.wYear as i64, l.wMonth as i64, l.wDay as i64) * 86400 + l.wHour as i64 * 3600 + l.wMinute as i64 * 60 + l.wSecond as i64;
    // fusos são múltiplos de 15 min
    (local - agora() + 450).div_euclid(900) * 900
}

/// Data civil → dias desde 1970-01-01 (algoritmo de Howard Hinnant).
pub fn dias(ano: i64, mes: i64, dia: i64) -> i64 {
    let a = if mes <= 2 { ano - 1 } else { ano };
    let era = a.div_euclid(400);
    let da = a - era * 400;
    let doa = (153 * ((mes + 9) % 12) + 2) / 5 + dia - 1;
    era * 146_097 + da * 365 + da / 4 - da / 100 + doa - 719_468
}

/// Inverso de `dias`: (ano, mês, dia).
pub fn data(d: i64) -> (i64, i64, i64) {
    let z = d + 719_468;
    let era = z.div_euclid(146_097);
    let de = z - era * 146_097;
    let ae = (de - de / 1460 + de / 36524 - de / 146_096) / 365;
    let doa = de - (365 * ae + ae / 4 - ae / 100);
    let mp = (5 * doa + 2) / 153;
    let mes = if mp < 10 { mp + 3 } else { mp - 9 };
    (ae + era * 400 + i64::from(mes <= 2), mes, doa - (153 * mp + 2) / 5 + 1)
}

fn nome_do_dia(d: i64) -> String {
    let (a, m, di) = data(d);
    format!("{a:04}-{m:02}-{di:02}.jsonl")
}

/// Só o nome exato que o gravador usa (data válida).
fn dia_do_nome(nome: &str) -> Option<i64> {
    let base = nome.strip_suffix(".jsonl")?;
    if base.len() != 10 || !base.bytes().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() }) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| base[r].parse::<i64>().ok();
    let d = dias(n(0..4)?, n(5..7)?, n(8..10)?);
    (nome_do_dia(d) == nome).then_some(d)
}

/// Dias com arquivo, em ordem.
pub fn dias_gravados(pasta: &Path) -> Vec<(i64, PathBuf)> {
    let mut v: Vec<(i64, PathBuf)> = std::fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| Some((dia_do_nome(e.file_name().to_str()?)?, e.path())))
        .collect();
    v.sort();
    v
}

/// Apaga os dias mais velhos que `retencao` dias. `hoje` em dias desde 1970 (local).
pub fn limpar(pasta: &Path, hoje: i64, retencao: u16) {
    for (d, caminho) in dias_gravados(pasta) {
        if hoje - d > retencao as i64 {
            let _ = std::fs::remove_file(caminho);
        }
    }
}

pub fn acrescentar(pasta: &Path, p: &Ponto, fuso: i64) -> std::io::Result<()> {
    std::fs::create_dir_all(pasta)?;
    let mut linha = serde_json::to_vec(p).map_err(std::io::Error::from)?;
    linha.push(b'\n');
    let mut f = std::fs::OpenOptions::new().create(true).read(true).append(true).open(pasta.join(nome_do_dia((p.t + fuso).div_euclid(86400))))?;
    // uma linha cortada (queda de energia) não pode engolir a próxima
    if f.seek(SeekFrom::End(0))? > 0 {
        let mut ultimo = [0u8];
        f.seek(SeekFrom::End(-1))?;
        f.read_exact(&mut ultimo)?;
        if ultimo[0] != b'\n' {
            linha.insert(0, b'\n');
        }
    }
    f.write_all(&linha)
}

fn arquivos<'a>(pasta: &Path, ini: i64, fim: i64, fuso: i64) -> impl Iterator<Item = Vec<u8>> + 'a {
    let (a, b) = ((ini + fuso).div_euclid(86400), (fim + fuso).div_euclid(86400));
    dias_gravados(pasta).into_iter().filter(move |(d, _)| (a..=b).contains(d)).filter_map(|(_, c)| std::fs::read(c).ok())
}

/// (instante, séries) de `ini..=fim`, em ordem de tempo.
pub fn ler_series(pasta: &Path, ini: i64, fim: i64, fuso: i64) -> Vec<(i64, [i64; 6])> {
    let mut v = Vec::new();
    for bytes in arquivos(pasta, ini, fim, fuso) {
        v.extend(bytes.split(|c| *c == b'\n').filter_map(|l| serde_json::from_slice::<Resumo>(l).ok()).filter(|r| (ini..=fim).contains(&r.t)).map(|r| (r.t, r.s)));
    }
    v.sort_by_key(|p| p.0);
    v
}

/// O ponto inteiro (com os processos) do instante `t`.
pub fn ler_momento(pasta: &Path, t: i64, fuso: i64) -> Option<Ponto> {
    let inicio = format!("{{\"t\":{t},");
    arquivos(pasta, t, t, fuso).find_map(|bytes| bytes.split(|c| *c == b'\n').filter(|l| l.starts_with(inicio.as_bytes())).find_map(|l| serde_json::from_slice(l).ok()))
}

/// Instante do primeiro ponto legível.
pub fn primeiro(pasta: &Path) -> Option<i64> {
    dias_gravados(pasta).into_iter().find_map(|(_, c)| {
        let mut f = std::io::BufReader::new(std::fs::File::open(c).ok()?);
        let mut l = Vec::new();
        // só as primeiras linhas: o arquivo do dia é grande
        for _ in 0..10 {
            l.clear();
            std::io::BufRead::read_until(&mut f, b'\n', &mut l).ok()?;
            if let Ok(r) = serde_json::from_slice::<Resumo>(&l) {
                return Some(r.t);
            }
        }
        None
    })
}

/// Trechos contínuos (índices `ini..fim`): um intervalo maior que `limite` separa.
pub fn trechos(t: &[i64], limite: i64) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    let mut ini = 0;
    for i in 1..=t.len() {
        if i == t.len() || t[i] - t[i - 1] > limite {
            v.push((ini, i));
            ini = i;
        }
    }
    v
}

/// Junta as amostras da coleta e grava a média a cada `PASSO_S`.
#[derive(Default)]
pub struct Gravador {
    desde: Option<Instant>,
    n: i64,
    soma: [i64; 6],
    /// Amostras em que a GPU veio.
    n_gpu: i64,
    /// exe → (maior contagem, CPU, memória, disco, GPU) somados.
    procs: HashMap<String, (u32, f64, f64, f64, f64)>,
    /// Último dia gravado: na virada, roda a retenção.
    dia: i64,
}

impl Gravador {
    pub fn somar(&mut self, procs: &[Proc], t: &Totais) {
        self.desde.get_or_insert_with(Instant::now);
        self.n += 1;
        let kb = |v: f64| (v / 1024.0).round() as i64;
        let mb = |v: u64| (v / 1_048_576) as i64;
        let vals = [(t.cpu * 1000.0).round() as i64, mb(t.mem_usada), mb(t.mem_total), kb(t.disco_ler + t.disco_gravar), kb(t.net_baixar + t.net_enviar), 0];
        for (s, v) in self.soma.iter_mut().zip(vals) {
            *s += v;
        }
        if let Some(g) = t.gpu {
            self.soma[GPU] += (g * 1000.0).round() as i64;
            self.n_gpu += 1;
        }
        let mut agora: HashMap<&str, (u32, f64, f64, f64, f64)> = HashMap::new();
        for p in procs {
            let e = agora.entry(&p.exe).or_default();
            *e = (e.0 + 1, e.1 + p.cpu as f64, e.2 + p.mem as f64, e.3 + p.ler + p.gravar, e.4 + p.gpu as f64);
        }
        for (exe, v) in agora {
            let e = self.procs.entry(exe.into()).or_default();
            *e = (e.0.max(v.0), e.1 + v.1, e.2 + v.2, e.3 + v.3, e.4 + v.4);
        }
    }

    /// Média do que foi somado; zera.
    fn ponto(&mut self, t: i64) -> Option<Ponto> {
        let n = std::mem::take(&mut self.n);
        if n == 0 {
            return None;
        }
        let ng = std::mem::take(&mut self.n_gpu);
        let soma = std::mem::take(&mut self.soma);
        let mut s = soma.map(|v| v / n);
        s[GPU] = if ng > 0 { soma[GPU] / ng } else { -1 };
        let n = n as f64;
        let todos: Vec<Linha> = self.procs.drain().map(|(exe, v)| Linha(exe, v.0, (v.1 / n * 1000.0).round() as u32, (v.2 / n / 1_048_576.0).round() as u32, (v.3 / n / 1024.0).round() as u32, (v.4 / n * 1000.0).round() as u32)).collect();
        self.desde = None;
        Some(Ponto { t, s, p: os_que_mais_usam(todos) })
    }

    /// Chamar depois de `somar`; grava quando fecha o passo.
    pub fn talvez_gravar(&mut self, pasta: &Path, retencao: u16) {
        // 100 ms de folga: com a coleta a cada 5 s, cada amostra vira um ponto
        if self.desde.is_some_and(|d| d.elapsed().as_millis() < PASSO_S as u128 * 1000 - 100) {
            return;
        }
        let fuso = fuso();
        let Some(p) = self.ponto(agora()) else { return };
        // o próximo passo conta daqui, não da próxima amostra
        self.desde = Some(Instant::now());
        if let Err(e) = acrescentar(pasta, &p, fuso) {
            crate::log(&format!("tarefas: o histórico não foi gravado: {e}"));
        }
        let hoje = (p.t + fuso).div_euclid(86400);
        if std::mem::replace(&mut self.dia, hoje) != hoje {
            limpar(pasta, hoje, retencao);
        }
    }
}

/// Os `TOPO` mais pesados, revezando CPU, memória, disco e GPU.
fn os_que_mais_usam(mut todos: Vec<Linha>) -> Vec<Linha> {
    let chaves: [fn(&Linha) -> u32; 4] = [|l| l.2, |l| l.3, |l| l.4, |l| l.5];
    let mut escolhidos = Vec::new();
    let filas: Vec<Vec<String>> = chaves
        .iter()
        .map(|c| {
            todos.sort_by(|a, b| c(b).cmp(&c(a)).then_with(|| a.0.cmp(&b.0)));
            todos.iter().filter(|l| c(l) > 0).map(|l| l.0.clone()).collect()
        })
        .collect();
    'fora: for i in 0..todos.len() {
        for f in &filas {
            if let Some(nome) = f.get(i) {
                if !escolhidos.contains(nome) {
                    escolhidos.push(nome.clone());
                    if escolhidos.len() == TOPO {
                        break 'fora;
                    }
                }
            }
        }
    }
    todos.retain(|l| escolhidos.contains(&l.0));
    todos.sort_by(|a, b| b.2.cmp(&a.2).then(b.3.cmp(&a.3)));
    todos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pasta_de_teste(nome: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ilhota-hist-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn ponto(t: i64) -> Ponto {
        Ponto { t, s: [170, 11_700, 32_700, 2048, 1400, -1], p: vec![Linha("a.exe".into(), 2, 31, 620, 180, 0)] }
    }

    #[test]
    fn datas() {
        assert_eq!((dias(1970, 1, 1), data(0)), (0, (1970, 1, 1)));
        assert_eq!(data(dias(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(data(dias(2026, 12, 31) + 1), (2027, 1, 1));
        assert_eq!(dia_do_nome("2026-01-15.jsonl"), Some(dias(2026, 1, 15)));
        for n in ["2026-13-45.jsonl", "2026-02-30.jsonl", "2026-01-15.json", "outro.txt", "2026-1-5.jsonl"] {
            assert_eq!(dia_do_nome(n), None, "{n}");
        }
    }

    #[test]
    fn grava_e_le_mesmo_com_arquivo_estragado() {
        let p = pasta_de_teste("ler");
        let t = dias(2026, 1, 15) * 86400 + 3600;
        acrescentar(&p, &ponto(t), 0).unwrap();
        // lixo e uma linha cortada no fim, sem quebra
        let arq = p.join("2026-01-15.jsonl");
        let mut b = std::fs::read(&arq).unwrap();
        b.extend_from_slice(b"\xff\xfe\x00 lixo\n{\"t\":12,\"s\":[1,");
        std::fs::write(&arq, b).unwrap();
        acrescentar(&p, &ponto(t + 5), 0).unwrap();
        let s = ler_series(&p, t - 10, t + 10, 0);
        assert_eq!(s.iter().map(|x| x.0).collect::<Vec<_>>(), [t, t + 5]);
        assert_eq!(s[0].1, ponto(t).s);
        assert_eq!(ler_momento(&p, t + 5, 0), Some(ponto(t + 5)));
        assert_eq!(ler_momento(&p, t + 1, 0), None);
        assert_eq!(primeiro(&p), Some(t));
        // o fuso decide o arquivo do dia
        acrescentar(&p, &ponto(t), -7200).unwrap();
        assert!(p.join("2026-01-14.jsonl").is_file());
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn retencao_so_apaga_historico_velho() {
        let p = pasta_de_teste("limpar");
        let hoje = dias(2026, 3, 15);
        let novos = [nome_do_dia(hoje), nome_do_dia(hoje - 29), nome_do_dia(hoje - 30), "outro.txt".into(), "2026-13-45.jsonl".into(), "2020-01-01.jsonl.bak".into()];
        for n in novos.iter().chain([&nome_do_dia(hoje - 31)]) {
            std::fs::write(p.join(n), "x").unwrap();
        }
        std::fs::create_dir(p.join("2020-01-01.jsonl")).unwrap();
        limpar(&p, hoje, 30);
        assert!(!p.join(nome_do_dia(hoje - 31)).exists());
        assert!(novos.iter().all(|n| p.join(n).is_file()) && p.join("2020-01-01.jsonl").is_dir());
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn media_e_os_que_mais_usam() {
        let mut g = Gravador::default();
        let procs: Vec<Proc> = (0..40).map(|i| Proc { exe: format!("p{i}.exe"), cpu: i as f32 / 1000.0, mem: (40 - i) << 20, ..Default::default() }).collect();
        let t = Totais { cpu: 0.2, mem_usada: 100 << 20, ..Default::default() };
        g.somar(&procs, &t);
        g.somar(&procs, &Totais { cpu: 0.4, gpu: Some(0.5), ..t.clone() });
        let p = g.ponto(1).unwrap();
        assert_eq!((p.s[CPU], p.s[MEM], p.s[GPU], p.p.len()), (300, 100, 500, TOPO));
        // entram os de mais CPU e os de mais memória
        assert!(p.p.iter().any(|l| l.0 == "p39.exe") && p.p.iter().any(|l| l.0 == "p0.exe"));
        assert!(g.ponto(2).is_none());
        let tam = serde_json::to_vec(&p).unwrap().len();
        println!("bytes por ponto: {tam}");
        assert!(tam < 900, "{tam}");
    }

    #[test]
    fn lacunas_separam_trechos() {
        assert_eq!(trechos(&[0, 5, 10, 60, 65], 12), [(0, 3), (3, 5)]);
        assert_eq!(trechos(&[], 12), []);
        assert_eq!(trechos(&[7], 12), [(0, 1)]);
    }
}
