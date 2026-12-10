//! O rostinho da ilha: dois olhinhos e uma boca que reagem ao que acontece
//! (passar o mouse, aviso chegando, foco, madrugada, algo que falhou...).
//!
//! Pensado para não roubar a atenção: pisca de vez em quando, olha para o lado
//! raramente e muda de humor com uma transição curta. Fora dessas horas não
//! pede quadro nenhum (0% de CPU parado). Puro: sem nada do Windows.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Neutral,
    /// Mouse em cima, algo deu certo.
    Happy,
    /// Aviso chegando (celular, notificação).
    Surprised,
    /// Madrugada.
    Sleepy,
    /// Modo foco / timer correndo.
    Focused,
    /// Algo falhou (build, download...).
    Stressed,
    /// Bateria acabando.
    Worried,
    /// PC parado há um tempo: olhos fechados e um "z".
    Asleep,
    /// Comemorando (download pronto, gol, Claude terminou).
    Party,
}

/// Formato do rosto num instante (tudo em px lógicos, relativo ao centro).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub eye_w: f32,
    pub eye_h: f32,
    /// 0 = olho em pílula, 1 = olho em arco (feliz, "^ ^").
    pub eye_arc: f32,
    /// 0 = normal, 1 = "> <" (apertado).
    pub squint: f32,
    pub mouth_w: f32,
    /// + sorriso, - triste (px de curva).
    pub mouth_curve: f32,
    /// 0..1: boca em "o".
    pub mouth_open: f32,
    /// 0..1: bochechas rosadas.
    pub blush: f32,
    pub eye_col: [f32; 3],
    pub mouth_col: [f32; 3],
    /// 0..1: dormindo (olhos fechados em arco para baixo, "z").
    pub asleep: f32,
}

impl Params {
    pub fn of(m: Mood) -> Params {
        let base = Params { eye_w: 3.2, eye_h: 8.0, eye_arc: 0.0, squint: 0.0, mouth_w: 6.5, mouth_curve: 1.6, mouth_open: 0.0, blush: 0.0, eye_col: [0.45, 0.86, 1.0], mouth_col: [1.0, 0.56, 0.72], asleep: 0.0 };
        match m {
            Mood::Neutral => base,
            Mood::Happy => Params { eye_arc: 1.0, mouth_w: 8.0, mouth_curve: 3.0, blush: 1.0, eye_col: [1.0, 0.8, 0.36], ..base },
            Mood::Surprised => Params { eye_w: 4.0, eye_h: 9.5, mouth_w: 4.0, mouth_curve: 0.0, mouth_open: 1.0, eye_col: [0.62, 0.92, 1.0], mouth_col: [1.0, 0.66, 0.3], ..base },
            Mood::Sleepy => Params { eye_h: 2.0, eye_w: 4.6, mouth_w: 4.0, mouth_curve: 0.6, eye_col: [0.72, 0.66, 1.0], mouth_col: [0.86, 0.62, 0.95], ..base },
            Mood::Focused => Params { eye_h: 6.0, mouth_w: 5.5, mouth_curve: 0.0, eye_col: [0.42, 0.95, 0.62], mouth_col: [0.42, 0.95, 0.62], ..base },
            Mood::Stressed => Params { squint: 1.0, eye_h: 6.0, mouth_w: 6.0, mouth_curve: -1.2, eye_col: [1.0, 0.5, 0.4], mouth_col: [1.0, 0.5, 0.4], ..base },
            Mood::Worried => Params { eye_h: 7.0, mouth_w: 5.5, mouth_curve: -1.8, eye_col: [0.55, 0.78, 1.0], mouth_col: [0.75, 0.7, 1.0], ..base },
            Mood::Asleep => Params { eye_h: 2.0, eye_w: 4.6, mouth_w: 3.5, mouth_curve: 0.4, asleep: 1.0, eye_col: [0.66, 0.62, 0.98], mouth_col: [0.8, 0.6, 0.92], ..base },
            Mood::Party => Params { eye_arc: 1.0, mouth_w: 6.0, mouth_curve: 2.0, mouth_open: 0.9, blush: 1.0, eye_col: [1.0, 0.82, 0.3], mouth_col: [1.0, 0.5, 0.62], ..base },
        }
    }

    pub fn lerp(a: &Params, b: &Params, t: f32) -> Params {
        let l = |x: f32, y: f32| x + (y - x) * t;
        let c = |x: [f32; 3], y: [f32; 3]| [l(x[0], y[0]), l(x[1], y[1]), l(x[2], y[2])];
        Params {
            eye_w: l(a.eye_w, b.eye_w),
            eye_h: l(a.eye_h, b.eye_h),
            eye_arc: l(a.eye_arc, b.eye_arc),
            squint: l(a.squint, b.squint),
            mouth_w: l(a.mouth_w, b.mouth_w),
            mouth_curve: l(a.mouth_curve, b.mouth_curve),
            mouth_open: l(a.mouth_open, b.mouth_open),
            blush: l(a.blush, b.blush),
            eye_col: c(a.eye_col, b.eye_col),
            mouth_col: c(a.mouth_col, b.mouth_col),
            asleep: l(a.asleep, b.asleep),
        }
    }
}

/// O que o desenho precisa: formato, quanto o olho está fechado e para onde olha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub p: Params,
    /// 0 = aberto, 1 = fechado (piscada).
    pub blink: f32,
    /// -1 = esquerda, 1 = direita.
    pub look: f32,
    /// 0..1: balançando no ritmo da música (sobe na batida e volta).
    pub bob: f32,
    /// Clima lá fora: guarda-chuva, suor ou cachecol.
    pub sky: Sky,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sky {
    #[default]
    Clear,
    Rain,
    Hot,
    Cold,
}

/// Clima do rostinho a partir do código WMO, da temperatura e se chove agora.
pub fn sky_for(code: i32, temp: f32, raining: bool) -> Sky {
    let wet = raining || matches!(code, 51..=67 | 80..=82 | 95..=99);
    if wet {
        Sky::Rain
    } else if temp >= 30.0 {
        Sky::Hot
    } else if temp <= 13.0 {
        Sky::Cold
    } else {
        Sky::Clear
    }
}

const TWEEN: f32 = 0.22;
const BLINK: f32 = 0.18;
const LOOK_TWEEN: f32 = 0.16;

pub struct Face {
    mood: Mood,
    from: Params,
    since: Instant,
    blink_at: Instant,
    blink_start: Option<Instant>,
    /// Piscada dupla: a segunda já marcada.
    double: bool,
    glance_at: Instant,
    /// Olhando para o lado até quando.
    glance_until: Option<Instant>,
    /// Olhar: transição de `look_from` até `look_to` desde `look_since`.
    look_from: f32,
    look_to: f32,
    look_since: Instant,
    /// Olhar seguindo o mouse (quando está em cima).
    follow: Option<f32>,
    /// Reação passageira: (humor, até).
    react: Option<(Mood, Instant)>,
    seed: u64,
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Face {
    pub fn new(now: Instant) -> Face {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
        let mut f = Face {
            mood: Mood::Neutral,
            from: Params::of(Mood::Neutral),
            since: now - Duration::from_secs(1),
            blink_at: now,
            blink_start: None,
            double: false,
            glance_at: now,
            glance_until: None,
            look_from: 0.0,
            look_to: 0.0,
            look_since: now - Duration::from_secs(1),
            follow: None,
            react: None,
            seed,
        };
        f.blink_at = now + f.rand_dur(2.5, 5.0);
        f.glance_at = now + f.rand_dur(10.0, 20.0);
        f
    }

    fn rand(&mut self) -> f32 {
        // xorshift: suficiente para piscar
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    fn rand_dur(&mut self, lo: f32, hi: f32) -> Duration {
        Duration::from_secs_f32(lo + (hi - lo) * self.rand())
    }

    /// Humor pedido pelo estado da ilha; a reação passageira ganha.
    pub fn set_mood(&mut self, wanted: Mood, now: Instant) {
        let m = match self.react {
            Some((r, until)) if now < until => r,
            _ => wanted,
        };
        if m != self.mood {
            self.from = self.params(now);
            self.mood = m;
            self.since = now;
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// Reação curta (ex.: aviso chegou) por `secs`.
    pub fn react(&mut self, m: Mood, secs: f32, now: Instant) {
        self.react = Some((m, now + Duration::from_secs_f32(secs)));
        self.set_mood(m, now);
    }

    /// Mouse em cima: -1..1 em relação ao rosto; `None` = saiu.
    pub fn follow(&mut self, x: Option<f32>, now: Instant) -> bool {
        let x = x.map(|v| v.clamp(-1.0, 1.0));
        let changed = match (self.follow, x) {
            (Some(a), Some(b)) => (a - b).abs() > 0.08,
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.follow = x;
            self.glance_until = None;
            self.look_at(x.unwrap_or(0.0), now);
        }
        changed
    }

    fn params(&self, now: Instant) -> Params {
        let t = ease(now.duration_since(self.since).as_secs_f32() / TWEEN);
        Params::lerp(&self.from, &Params::of(self.mood), t)
    }

    fn look_at(&mut self, to: f32, now: Instant) {
        self.look_from = self.look(now);
        self.look_to = to;
        self.look_since = now;
    }

    fn look(&self, now: Instant) -> f32 {
        let t = ease(now.saturating_duration_since(self.look_since).as_secs_f32() / LOOK_TWEEN);
        self.look_from + (self.look_to - self.look_from) * t
    }

    fn blink(&self, now: Instant) -> f32 {
        let Some(st) = self.blink_start else { return 0.0 };
        let t = now.saturating_duration_since(st).as_secs_f32() / BLINK;
        if t >= 1.0 {
            0.0
        } else if t < 0.4 {
            ease(t / 0.4)
        } else if t < 0.55 {
            1.0
        } else {
            1.0 - ease((t - 0.55) / 0.45)
        }
    }

    /// Avança piscadas e olhadas. Devolve se precisa de quadros agora.
    pub fn tick(&mut self, now: Instant) -> bool {
        if let Some((_, until)) = self.react {
            if now >= until {
                self.react = None;
            }
        }
        if let Some(st) = self.blink_start {
            if now.duration_since(st).as_secs_f32() >= BLINK {
                self.blink_start = None;
            }
        }
        if self.mood == Mood::Asleep {
            self.blink_at = self.blink_at.max(now + Duration::from_secs(30));
        }
        // dormindo ou sonolento não olha em volta: sem isso, next_wake cairia no piso de 16 ms
        if matches!(self.mood, Mood::Asleep | Mood::Sleepy) {
            self.glance_at = self.glance_at.max(now + Duration::from_secs(30));
        }
        if self.blink_start.is_none() && now >= self.blink_at {
            self.blink_start = Some(now);
            // dormindo pisca devagar; às vezes uma piscada dupla
            if !self.double && self.rand() < 0.18 {
                self.double = true;
                self.blink_at = now + Duration::from_secs_f32(BLINK + 0.12);
            } else {
                self.double = false;
                self.blink_at = now + if self.mood == Mood::Sleepy { self.rand_dur(6.0, 10.0) } else { self.rand_dur(3.0, 6.5) };
            }
        }
        if self.follow.is_none() {
            match self.glance_until {
                Some(until) if now >= until => {
                    self.glance_until = None;
                    self.look_at(0.0, now);
                }
                None if now >= self.glance_at && self.mood != Mood::Sleepy => {
                    let side = if self.rand() < 0.5 { -1.0 } else { 1.0 };
                    let to = side * (0.6 + 0.4 * self.rand());
                    let hold = self.rand_dur(1.0, 2.2);
                    self.look_at(to, now);
                    self.glance_until = Some(now + hold);
                    self.glance_at = now + hold + self.rand_dur(12.0, 25.0);
                }
                _ => {}
            }
        }
        self.animating(now)
    }

    /// Algo se mexendo agora (transição, piscada, olhar indo ou voltando)?
    pub fn animating(&self, now: Instant) -> bool {
        let tw = now.duration_since(self.since).as_secs_f32() < TWEEN;
        let bl = self.blink_start.is_some_and(|s| now.duration_since(s).as_secs_f32() < BLINK);
        let lk = now.saturating_duration_since(self.look_since).as_secs_f32() < LOOK_TWEEN;
        tw || bl || lk
    }

    /// Quando acordar de novo (próxima piscada, olhada ou fim de reação).
    pub fn next_wake(&self, now: Instant) -> Duration {
        let mut t = self.blink_at;
        if self.follow.is_none() {
            t = t.min(self.glance_until.unwrap_or(self.glance_at));
        }
        if let Some((_, until)) = self.react {
            t = t.min(until);
        }
        t.saturating_duration_since(now).max(Duration::from_millis(16))
    }

    pub fn view(&self, now: Instant) -> View {
        View { p: self.params(now), blink: self.blink(now), look: self.look(now), bob: 0.0, sky: Sky::Clear }
    }
}

/// Rostinho dançando: acha as batidas no nível do som e mede o ritmo.
/// Rápida e forte = festa, média = feliz, lenta ou baixinha = tristinho.
pub struct Groove {
    /// Média lenta do nível (para achar o "pico" de cada batida).
    slow: f32,
    /// Energia média dos últimos segundos.
    energy: f32,
    last_beat: f32,
    beats: std::collections::VecDeque<f32>,
    /// Desde quando está ouvindo.
    start: Option<f32>,
    /// Lado da cabeça (alterna a cada batida).
    side: f32,
}

/// Janela para contar as batidas (s).
const GROOVE_WIN: f32 = 8.0;

impl Default for Groove {
    fn default() -> Self {
        Groove { slow: 0.0, energy: 0.0, last_beat: f32::NEG_INFINITY, beats: Default::default(), start: None, side: 1.0 }
    }
}

impl Groove {
    /// Esquece tudo (música parou).
    pub fn reset(&mut self) {
        *self = Groove::default();
    }

    /// Um quadro: `t` em segundos, `level` 0..1 (pico do som), `dt` desde o último.
    /// Devolve true numa batida.
    pub fn feed(&mut self, t: f32, level: f32, dt: f32) -> bool {
        // NaN na entrada contaminaria energia e média para sempre: ignora o quadro
        if !(t.is_finite() && level.is_finite() && dt.is_finite()) {
            return false;
        }
        let dt = dt.clamp(0.001, 0.2);
        self.start.get_or_insert(t);
        let level = level.clamp(0.0, 1.0);
        self.energy += (level - self.energy) * (dt / 3.0).min(1.0);
        let beat = level > self.slow * 1.3 + 0.04 && t - self.last_beat > 0.28;
        self.slow += (level - self.slow) * (dt / 0.6).min(1.0);
        if beat {
            self.last_beat = t;
            self.side = -self.side;
            self.beats.push_back(t);
        }
        while self.beats.front().is_some_and(|b| t - b > GROOVE_WIN) {
            self.beats.pop_front();
        }
        beat
    }

    /// Batidas por minuto (aproximado), depois de ouvir um pouco.
    pub fn bpm(&self, t: f32) -> Option<f32> {
        let heard = t - self.start?;
        if heard < 3.0 {
            return None;
        }
        Some(self.beats.len() as f32 * 60.0 / heard.min(GROOVE_WIN))
    }

    /// Humor da música (None = quase silêncio ou ainda ouvindo).
    pub fn mood(&self, t: f32) -> Option<Mood> {
        let bpm = self.bpm(t)?;
        if self.energy < 0.03 {
            return None;
        }
        Some(if bpm >= 105.0 && self.energy > 0.2 {
            Mood::Party
        } else if bpm < 60.0 || self.energy < 0.09 {
            Mood::Neutral // calma: a batida erra fácil em volume baixo, então nunca triste
        } else {
            Mood::Happy
        })
    }

    /// 0..1: pulinho logo depois da batida.
    pub fn bob(&self, t: f32) -> f32 {
        let since = t - self.last_beat;
        if since < 0.0 || !since.is_finite() { 0.0 } else { (-since * 7.0).exp() }
    }

    /// Para onde a cabeça pende (-1..1), alternando nas batidas.
    pub fn sway(&self, t: f32) -> f32 {
        self.side * 0.35 * (1.0 - self.bob(t) * 0.5)
    }
}

/// Humor a partir do estado da ilha (ordem = prioridade).
pub struct Inputs {
    pub hovering: bool,
    pub focus: bool,
    pub low_battery: bool,
    pub hour: u16,
    /// Rotina (dorme com o PC parado, sono depois das 23h).
    pub routine: bool,
    /// Segundos sem mexer no mouse/teclado.
    pub idle_secs: u32,
    /// Dorme depois de N segundos parado (0 = nunca).
    pub sleep_after: u32,
}

pub fn mood_for(i: &Inputs) -> Mood {
    if i.hovering {
        Mood::Happy
    } else if i.focus {
        Mood::Focused
    } else if i.low_battery {
        Mood::Worried
    } else if i.routine && i.sleep_after > 0 && i.idle_secs >= i.sleep_after {
        Mood::Asleep
    } else if i.hour < 6 || (i.routine && i.hour >= 23) {
        Mood::Sleepy
    } else {
        Mood::Neutral
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonolento_nao_acorda_a_cada_16_ms() {
        let t0 = Instant::now();
        let mut f = Face::new(t0);
        f.set_mood(Mood::Sleepy, t0);
        f.tick(t0);
        assert!(f.next_wake(t0) >= Duration::from_millis(500));
    }

    #[test]
    fn blinks_then_rests() {
        let t0 = Instant::now();
        let mut f = Face::new(t0);
        assert!(!f.animating(t0 + Duration::from_millis(300)) || f.blink_start.is_some());
        let wake = f.next_wake(t0);
        assert!(wake >= Duration::from_secs(2) && wake <= Duration::from_secs(6));
        let tb = t0 + wake;
        assert!(f.tick(tb)); // começou a piscar
        let mid = f.view(tb + Duration::from_millis(80));
        assert!(mid.blink > 0.9);
        let after = tb + Duration::from_millis(400);
        f.tick(after);
        assert_eq!(f.view(after).blink, 0.0);
    }

    #[test]
    fn mood_tween_and_reaction() {
        let t0 = Instant::now();
        let mut f = Face::new(t0);
        f.set_mood(Mood::Happy, t0);
        assert!(f.animating(t0 + Duration::from_millis(100)));
        let done = f.view(t0 + Duration::from_millis(400));
        assert_eq!(done.p, Params::of(Mood::Happy));
        // a reação ganha do humor pedido até acabar
        f.react(Mood::Surprised, 2.0, t0);
        f.set_mood(Mood::Neutral, t0 + Duration::from_secs(1));
        assert_eq!(f.mood(), Mood::Surprised);
        f.tick(t0 + Duration::from_secs(3));
        f.set_mood(Mood::Neutral, t0 + Duration::from_secs(3));
        assert_eq!(f.mood(), Mood::Neutral);
    }

    #[test]
    fn follows_mouse() {
        let t0 = Instant::now();
        let mut f = Face::new(t0);
        assert!(f.follow(Some(0.8), t0));
        assert!(!f.follow(Some(0.82), t0)); // mexida pequena não redesenha
        let v = f.view(t0 + Duration::from_millis(300));
        assert!((v.look - 0.8).abs() < 0.01);
        f.follow(None, t0 + Duration::from_millis(300));
        let v = f.view(t0 + Duration::from_millis(700));
        assert!(v.look.abs() < 0.01);
    }

    #[test]
    fn moods() {
        let base = Inputs { hovering: false, focus: false, low_battery: false, hour: 14, routine: true, idle_secs: 0, sleep_after: 600 };
        assert_eq!(mood_for(&base), Mood::Neutral);
        assert_eq!(mood_for(&Inputs { hour: 3, ..base }), Mood::Sleepy);
        assert_eq!(mood_for(&Inputs { hovering: true, hour: 3, ..base }), Mood::Happy);
        assert_eq!(mood_for(&Inputs { low_battery: true, ..base }), Mood::Worried);
        assert_eq!(mood_for(&Inputs { idle_secs: 700, ..base }), Mood::Asleep);
        assert_eq!(mood_for(&Inputs { idle_secs: 700, routine: false, ..base }), Mood::Neutral);
        assert_eq!(mood_for(&Inputs { hour: 23, ..base }), Mood::Sleepy);
        assert_eq!(mood_for(&Inputs { hour: 23, routine: false, ..base }), Mood::Neutral);
        // dormindo não pisca
        let t0 = Instant::now();
        let mut f = Face::new(t0);
        f.set_mood(Mood::Asleep, t0);
        f.tick(t0);
        assert!(f.next_wake(t0) >= Duration::from_secs(29));
    }

    /// Música sintética: pancada de `amp` a cada `period` s, `base` no resto.
    fn play(g: &mut Groove, period: f32, amp: f32, base: f32, secs: f32) -> f32 {
        let dt = 1.0 / 60.0;
        let mut t = 0.0;
        while t < secs {
            let ph = t % period;
            g.feed(t, if ph < 0.06 { amp } else { base }, dt);
            t += dt;
        }
        t
    }

    #[test]
    fn grooves() {
        // rápida e forte (128 bpm): festa
        let mut g = Groove::default();
        let t = play(&mut g, 60.0 / 128.0, 0.9, 0.35, 10.0);
        let bpm = g.bpm(t).unwrap();
        assert!((110.0..145.0).contains(&bpm), "{bpm}");
        assert_eq!(g.mood(t), Some(Mood::Party));
        // média (90 bpm): feliz
        let mut g = Groove::default();
        let t = play(&mut g, 60.0 / 90.0, 0.6, 0.25, 10.0);
        assert_eq!(g.mood(t), Some(Mood::Happy));
        // lenta e baixinha (50 bpm): calma, nunca triste
        let mut g = Groove::default();
        let t = play(&mut g, 60.0 / 50.0, 0.3, 0.06, 10.0);
        assert_eq!(g.mood(t), Some(Mood::Neutral));
        // silêncio: nada
        let mut g = Groove::default();
        let t = play(&mut g, 1.0, 0.0, 0.0, 6.0);
        assert_eq!(g.mood(t), None);
        assert_eq!(sky_for(61, 22.0, false), Sky::Rain);
        assert_eq!(sky_for(2, 22.0, true), Sky::Rain);
        assert_eq!(sky_for(0, 33.0, false), Sky::Hot);
        assert_eq!(sky_for(3, 9.0, false), Sky::Cold);
        assert_eq!(sky_for(1, 22.0, false), Sky::Clear);
        // NaN não pode travar a detecção das batidas seguintes
        let mut g = Groove::default();
        g.feed(0.0, 0.0, 0.016);
        assert!(!g.feed(0.2, f32::NAN, 0.016));
        assert!(g.feed(0.5, 0.8, 0.016));
        // pulinho some depois da batida
        let mut g = Groove::default();
        g.feed(0.0, 0.0, 0.016);
        assert!(g.feed(0.5, 0.8, 0.016));
        assert!(g.bob(0.5) > 0.99 && g.bob(1.5) < 0.01);
    }
}
