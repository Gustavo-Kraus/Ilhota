//! Ícone perto do relógio (StatusNotifierItem) com o menu desenhado pelo próprio Plasma.

use super::w32::{HWND, WM_RBUTTONUP};
use crate::platform::{post, WM_APP};
use std::collections::HashMap;
use std::sync::{Condvar, Mutex};
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, StructureBuilder, Value};

pub const WM_TRAY: u32 = WM_APP + 2;
pub const CMD_EDIT: usize = 10;
pub const CMD_FOLDER: usize = 11;
pub const CMD_RELOAD: usize = 12;
pub const CMD_QUIT: usize = 13;
pub const CMD_CAL_CONNECT: usize = 14;
pub const CMD_CAL_DISCONNECT: usize = 15;
pub const CMD_SETTINGS: usize = 16;
pub const CMD_EXPLORER: usize = 17;
pub const CMD_UPDATE: usize = 18;
pub const CMD_CHECK_UPDATE: usize = 19;
pub const CMD_PROFILE_NORMAL: usize = 20;
pub const CMD_PROFILE_WORK: usize = 21;
pub const CMD_PROFILE_GAME: usize = 22;
pub const CMD_CAPTURE: usize = 23;
pub const CMD_CONNECTIONS: usize = 24;

/// O que o menu mostra agora. A ilha responde quando o Plasma vai abrir o menu.
#[derive(Clone, Default)]
struct Estado {
    agenda: bool,
    update: Option<Option<String>>,
    perfil: String,
    respondeu: bool,
}
static ESTADO: Mutex<Estado> = Mutex::new(Estado { agenda: false, update: None, perfil: String::new(), respondeu: false });
static CHEGOU: Condvar = Condvar::new();
static ESCOLHA: Mutex<usize> = Mutex::new(0);
static LIGACAO: Mutex<Option<Connection>> = Mutex::new(None);

/// Chamado pela ilha: `ESCOLHA` = 0 quando o Plasma só quer saber o estado.
pub fn menu(_: HWND, agenda: bool, update: Option<Option<&str>>, perfil: &str) -> usize {
    *ESTADO.lock().unwrap() = Estado { agenda, update: update.map(|u| u.map(String::from)), perfil: perfil.into(), respondeu: true };
    CHEGOU.notify_all();
    std::mem::take(&mut *ESCOLHA.lock().unwrap())
}

fn estado() -> Estado {
    let mut g = ESTADO.lock().unwrap();
    g.respondeu = false;
    post(0, WM_TRAY, 0, WM_RBUTTONUP as isize);
    CHEGOU.wait_timeout_while(g, Duration::from_millis(300), |e| !e.respondeu).unwrap().0.clone()
}

/// (número, texto, marca: None = comum, Some = opção marcada ou não). Número 0 a 9 = separador.
fn itens(e: &Estado) -> Vec<(usize, String, Option<bool>)> {
    let i = |n: usize, t: &str| (n, t.to_string(), None);
    let p = |n: usize, k: &str, t: &str| (n, t.to_string(), Some(e.perfil == k));
    let mut v = vec![
        i(CMD_EXPLORER, "Explorador de arquivos"),
        i(CMD_CONNECTIONS, "Conexões…"),
        i(CMD_SETTINGS, "Configurações…"),
        i(CMD_EDIT, "Editar arquivo de configuração"),
        i(CMD_FOLDER, "Abrir pasta da configuração"),
        i(CMD_RELOAD, "Recarregar"),
        i(1, ""),
        p(CMD_PROFILE_NORMAL, "normal", "Perfil Normal"),
        p(CMD_PROFILE_WORK, "trabalho", "Perfil Trabalho"),
        p(CMD_PROFILE_GAME, "jogo", "Perfil Jogo"),
        i(CMD_CAPTURE, "Capturar a tela"),
        i(2, ""),
        if e.agenda { i(CMD_CAL_DISCONNECT, "Desconectar Google Agenda") } else { i(CMD_CAL_CONNECT, "Conectar Google Agenda") },
        i(3, ""),
    ];
    match &e.update {
        Some(Some(n)) => v.push((CMD_UPDATE, format!("Atualizar para a versão {n}"), None)),
        Some(None) => v.push(i(CMD_CHECK_UPDATE, "Procurar atualização")),
        None => {}
    }
    v.push(i(CMD_QUIT, "Sair"));
    v
}

type Props = HashMap<String, OwnedValue>;

fn ov(v: impl Into<Value<'static>>) -> OwnedValue {
    OwnedValue::try_from(v.into()).expect("valor simples")
}

fn props(texto: &str, marca: Option<bool>) -> Props {
    if texto.is_empty() {
        return HashMap::from([("type".into(), ov("separator"))]);
    }
    let mut m = HashMap::from([("label".to_string(), ov(texto.to_string()))]);
    if let Some(on) = marca {
        m.insert("toggle-type".into(), ov("radio"));
        m.insert("toggle-state".into(), ov(on as i32));
    }
    m
}

struct Icone;

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Icone {
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "ilhota"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        "Ilhota"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        ""
    }
    /// ARGB com os bytes em ordem de rede.
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        [22, 44].iter().filter_map(|&n| Some((n, n, crate::icon::argb(n)?))).collect()
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/MenuBar").unwrap()
    }
    fn activate(&self, _x: i32, _y: i32) {
        escolher(CMD_SETTINGS);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {}
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: &str) {}
}

fn escolher(n: usize) {
    *ESCOLHA.lock().unwrap() = n;
    post(0, WM_TRAY, 0, WM_RBUTTONUP as isize);
}

struct Menu(u32);

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    fn get_layout(&self, pai: i32, _fundo: i32, _campos: Vec<String>) -> (u32, (i32, Props, Vec<OwnedValue>)) {
        if pai != 0 {
            return (self.0, (pai, Props::new(), Vec::new()));
        }
        let filhos = itens(&estado())
            .into_iter()
            .filter_map(|(n, t, m)| {
                let s = StructureBuilder::new().add_field(n as i32).add_field(props(&t, m)).add_field(Vec::<Value>::new()).build().ok()?;
                OwnedValue::try_from(Value::from(s)).ok()
            })
            .collect();
        (self.0, (0, HashMap::from([("children-display".into(), ov("submenu"))]), filhos))
    }

    fn get_group_properties(&self, ids: Vec<i32>, _campos: Vec<String>) -> Vec<(i32, Props)> {
        let e = ESTADO.lock().unwrap().clone();
        itens(&e).into_iter().filter(|(n, ..)| ids.is_empty() || ids.contains(&(*n as i32))).map(|(n, t, m)| (n as i32, props(&t, m))).collect()
    }

    fn get_property(&self, id: i32, nome: &str) -> OwnedValue {
        let e = ESTADO.lock().unwrap().clone();
        itens(&e).into_iter().find(|(n, ..)| *n as i32 == id).and_then(|(_, t, m)| props(&t, m).remove(nome)).unwrap_or_else(|| ov(""))
    }

    fn event(&self, id: i32, tipo: &str, _dados: OwnedValue, _hora: u32) {
        if tipo == "clicked" && id >= 10 {
            escolher(id as usize);
        }
    }
    fn event_group(&self, eventos: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, tipo, d, h) in eventos {
            self.event(id, &tipo, d, h);
        }
        Vec::new()
    }

    /// O Plasma pergunta antes de abrir: sempre relê (perfil e versão podem ter mudado).
    fn about_to_show(&mut self, _id: i32) -> bool {
        self.0 = self.0.wrapping_add(1);
        true
    }
    fn about_to_show_group(&mut self, ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        self.0 = self.0.wrapping_add(1);
        (ids, Vec::new())
    }
}

pub fn add(_: HWND) {
    let _ = std::thread::Builder::new().name("bandeja".into()).spawn(|| {
        let r = (|| -> zbus::Result<()> {
            let nome = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
            let c = zbus::blocking::connection::Builder::session()?.name(nome.as_str())?.serve_at("/StatusNotifierItem", Icone)?.serve_at("/MenuBar", Menu(1))?.build()?;
            let registrar = |c: &Connection| c.call_method(Some("org.kde.StatusNotifierWatcher"), "/StatusNotifierWatcher", Some("org.kde.StatusNotifierWatcher"), "RegisterStatusNotifierItem", &(nome.as_str(),)).map(|_| ());
            // no início da sessão a bandeja ainda pode não existir: o sinal abaixo cobre
            let _ = registrar(&c);
            *LIGACAO.lock().unwrap() = Some(c.clone());
            let d = zbus::blocking::fdo::DBusProxy::new(&c)?;
            for m in d.receive_name_owner_changed()? {
                let a = m.args()?;
                if a.name().as_str() == "org.kde.StatusNotifierWatcher" && a.new_owner().is_some() {
                    let _ = registrar(&c); // o Plasma reiniciou
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            crate::log(&format!("bandeja: {e}"));
        }
    });
}

pub fn remove(_: HWND) {
    // sair do barramento já tira o ícone
    if let Some(c) = LIGACAO.lock().unwrap().take() {
        let _ = c.close();
    }
}
