//! Atalhos globais pelo KGlobalAccel (o mesmo dos Atalhos do sistema do KDE). Se outro
//! programa já usa a combinação, a Ilhota não toma: quem chama fica sabendo.

use crate::platform::post;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

const KGA: &str = "org.kde.kglobalaccel";
const PRESENTE: u32 = 2;
const SEM_SALVOS: u32 = 4;

static ACOES: Mutex<Option<HashMap<String, i32>>> = Mutex::new(None);

fn conn() -> Option<&'static Connection> {
    static C: OnceLock<Option<Connection>> = OnceLock::new();
    C.get_or_init(|| Connection::session().map_err(|e| crate::log(&format!("atalhos: {e}"))).ok()).as_ref()
}

fn kga() -> Option<Proxy<'static>> {
    Proxy::new(conn()?, KGA, "/kglobalaccel", "org.kde.KGlobalAccel").ok()
}

fn id(nome: &str) -> Vec<String> {
    vec!["ilhota".into(), nome.into(), "Ilhota".into(), nome.into()]
}

/// Tecla do Windows + modificadores (Alt 1, Ctrl 2, Shift 4, Win 8) → código do Qt.
fn qt(mods: u32, vk: u16) -> i32 {
    let m = [(1, 0x0800_0000), (2, 0x0400_0000), (4, 0x0200_0000), (8, 0x1000_0000)].iter().filter(|(b, _)| mods & b != 0).map(|(_, q)| q).sum::<i32>();
    m | match vk {
        0x5B => 0x0100_0022, // só a tecla Super
        0x70..=0x87 => 0x0100_0030 + (vk - 0x70) as i32,
        v => v as i32,
    }
}

/// Registra a ação `nome`; o aperto chega como WM_HOTKEY com `hid`. Falso = já é de outro programa.
pub fn registrar(hid: i32, nome: &str, mods: u32, vk: u16) -> bool {
    let Some(p) = kga() else { return false };
    let k = qt(mods, vk);
    let r = (|| -> zbus::Result<bool> {
        p.call_method("doRegister", &(id(nome),))?;
        // o KDE deixa dois programas com a mesma tecla, e só um atende: não disputa. Olha o
        // dono porque isGlobalShortcutAvailable conta como ocupada a que nós mesmos deixamos
        type Dono = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);
        let donos: Vec<Dono> = p.call("getGlobalShortcutsByKey", &(k,))?;
        let ok = donos.iter().all(|d| d.2 == "ilhota") && {
            let ficou: Vec<i32> = p.call("setShortcut", &(id(nome), vec![k], PRESENTE | SEM_SALVOS))?;
            ficou.first() == Some(&k)
        };
        if !ok {
            p.call_method("setInactive", &(id(nome),))?;
        }
        Ok(ok)
    })();
    match r {
        Ok(true) => {
            ACOES.lock().unwrap().get_or_insert_default().insert(nome.into(), hid);
            ouvir();
            true
        }
        Ok(false) => false,
        Err(e) => {
            crate::log(&format!("atalho {nome}: {e}"));
            false
        }
    }
}

/// Solta os atalhos da ação `hid`.
pub fn soltar(hid: i32) {
    let mut g = ACOES.lock().unwrap();
    let Some(m) = g.as_mut() else { return };
    let nomes: Vec<String> = m.iter().filter(|(_, h)| **h == hid).map(|(n, _)| n.clone()).collect();
    for n in nomes {
        if let Some(p) = kga() {
            let _ = p.call_method("setInactive", &(id(&n),));
        }
        m.remove(&n);
    }
}

pub fn soltar_todos() {
    let ids: Vec<i32> = ACOES.lock().unwrap().iter().flat_map(|m| m.values().copied()).collect();
    ids.into_iter().for_each(soltar);
}

fn ouvir() {
    static UMA: OnceLock<()> = OnceLock::new();
    UMA.get_or_init(|| {
        let _ = std::thread::Builder::new().name("atalhos".into()).spawn(|| {
            let r = (|| -> zbus::Result<()> {
                let Some(p) = kga() else { return Ok(()) };
                let comp: OwnedObjectPath = p.call("getComponent", &("ilhota",))?;
                let c = Proxy::new(conn().unwrap(), KGA, comp, "org.kde.kglobalaccel.Component")?;
                for m in c.receive_signal("globalShortcutPressed")? {
                    let Ok((_, nome, _)) = m.body().deserialize::<(String, String, i64)>() else { continue };
                    if let Some(h) = ACOES.lock().unwrap().as_ref().and_then(|a| a.get(&nome).copied()) {
                        post(0, super::w32::WM_HOTKEY, h as usize, 0);
                    }
                }
                Ok(())
            })();
            if let Err(e) = r {
                crate::log(&format!("atalhos: {e}"));
            }
        });
    });
}

#[cfg(test)]
#[test]
fn codigos_do_qt() {
    assert_eq!(qt(1, b'X' as u16), 0x0800_0058); // Alt+X
    assert_eq!(qt(1 | 8, 0x20), 0x1800_0020); // Win+Alt+Espaço
    assert_eq!(qt(2, 0x70), 0x0500_0030); // Ctrl+F1
    assert_eq!(qt(0, 0x5B), 16777250); // Super, como o Plasma registra
}
