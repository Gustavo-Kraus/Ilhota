//! O que a ilha manda para a dock: notificações e progresso, música, timer, agenda,
//! pedidos de atenção, trazer um app para frente e Win+1…9.

use super::*;

// ---------- o que a ilha manda ----------

/// Notificações e barras de progresso.
pub fn set_status(st: Status) {
    with(|d| {
        if d.status != st {
            d.status = st;
            d.update_spin();
            d.paint();
        }
    });
}

/// Música tocando: app de origem, capa e se está tocando (`app` vazio = nada).
pub fn set_media(app: &str, title: &str, art: Option<Arc<Vec<u8>>>, art_id: u64, playing: bool) {
    with(|d| {
        let new = (!app.is_empty()).then(|| Media { app: app.to_string(), title: title.to_string(), art, art_id, playing });
        let same = match (&d.media, &new) {
            (Some(a), Some(b)) => a.app == b.app && a.title == b.title && a.art_id == b.art_id && a.playing == b.playing && a.art.is_some() == b.art.is_some(),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if d.media.is_none() || new.is_none() {
            d.player_slot = None;
        }
        d.media = new;
        let art = d.media.as_ref().and_then(|m| m.art.as_ref().map(|a| (m.art_id, a.clone())));
        d.music_col = match art {
            Some((id, a)) => d.r.art_color(id, &a),
            None => {
                d.r.clear_image();
                None
            }
        };
        d.blur_rect = (-1, 0, 0, 0);
        d.update_spin();
        d.paint();
    });
}

/// Timer/foco/cronômetro da ilha no relógio: (tempo, o quê, fração feita).
pub fn set_timer(t: Option<(String, String, Option<f32>)>) {
    with(|d| {
        if d.timer != t {
            let was = d.focusing();
            d.timer = t;
            if d.focusing() != was {
                // entrou ou saiu do foco: a dock desce ou volta
                d.reveal = false;
                d.kick();
            }
            if !d.anim {
                d.paint();
            }
        }
    });
}

/// Próximos eventos da agenda (para o calendário do relógio).
pub fn set_agenda(list: Vec<Agenda>) {
    with(|d| d.agenda = list);
}

/// "Olha aqui": o app que casa com `hint` (ou tem essa chave) pula na dock.
pub fn nudge(hint: &str) {
    with(|d| {
        let mut any = false;
        for a in d.apps.iter_mut().filter(|a| !a.leaving && !a.focused) {
            if a.key == hint || a.matches(hint) {
                a.attention = Some(Instant::now());
                any = true;
            }
        }
        if any {
            d.kick();
        }
    });
}

/// Download pronto: pula a pilha de Downloads (se fixada) ou o navegador aberto.
pub fn nudge_download(downloads: &str) {
    let key = norm(downloads);
    let target = with(|d| {
        if d.apps.iter().any(|a| a.key == key && !a.leaving) {
            return Some(key.clone());
        }
        d.apps.iter().filter(|a| !a.wins.is_empty() && !a.leaving).find(|a| BROWSERS.contains(&a.stem().as_str())).map(|a| a.key.clone())
    })
    .flatten();
    if let Some(k) = target {
        nudge(&k);
    }
}

/// Navegadores (nome do exe), para a barra dos downloads.
pub const BROWSERS: &[&str] = &["brave", "chrome", "msedge", "firefox", "opera", "vivaldi", "arc"];

/// Chave da dock para uma pasta (a pilha de Downloads).
pub fn folder_key(p: &Path) -> String {
    norm(&p.display().to_string())
}

/// Traz para frente a janela do app que casa com `hint` (nome do app de um aviso).
/// Funciona com ou sem a dock. `true` se achou.
pub fn bring(hint: &str) -> bool {
    let h = fold(hint);
    if h.trim().is_empty() {
        return false;
    }
    let own = unsafe { GetCurrentProcessId() };
    for l in crate::layouts::live_windows() {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(l.hwnd, Some(&mut pid)) };
        if pid == own {
            continue;
        }
        let uwp = l.exe.to_lowercase().ends_with("\\applicationframehost.exe");
        let hit = if uwp {
            app_matches("", &fold(&l.title), &h)
        } else {
            let stem = Path::new(&l.exe).file_stem().map(|s| fold(&s.to_string_lossy())).unwrap_or_default();
            app_matches(&stem, "", &h) || app_matches("", &fold(&app_name(&l.exe)), &h)
        };
        if hit {
            activate(l.hwnd);
            return true;
        }
    }
    false
}

/// Win+N: o app na posição N (só apps, contando do 1).
pub fn open_nth(n: usize) {
    let act = with(|d| {
        // em tela cheia a lista de janelas fica parada: relê para não ativar uma janela que já fechou
        if d.fullscreen {
            d.refresh();
        }
        let slot = d.slots().iter().enumerate().filter(|(_, (k, ai))| *k == Kind::App && ai.is_some_and(|i| !d.apps[i].leaving)).map(|(i, _)| i).nth(n.checked_sub(1)?)?;
        let r = d.click(slot);
        d.kick();
        Some((r?, d.main))
    })
    .flatten();
    if let Some((a, main)) = act {
        run(a, main);
    }
}
