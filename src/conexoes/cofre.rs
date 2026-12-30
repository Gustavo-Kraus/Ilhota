//! Cofre de senhas das conexões (Windows Credential Manager; Secret Service no Linux).
//! O segredo nunca é logado nem impresso.

use super::Conexao;
use std::cell::RefCell;
use std::collections::HashMap;

pub trait Cofre {
    fn ler(&self, id: &str) -> Option<String>;
    fn gravar(&self, id: &str, segredo: &str) -> Result<(), String>;
    fn apagar(&self, id: &str);
}

pub fn alvo(id: &str) -> String {
    format!("Ilhota/ssh/{id}")
}

/// Cofre em memória (testes e snapshots).
#[derive(Default)]
pub struct MemCofre(RefCell<HashMap<String, String>>);

impl Cofre for MemCofre {
    fn ler(&self, id: &str) -> Option<String> {
        self.0.borrow().get(id).cloned()
    }
    fn gravar(&self, id: &str, segredo: &str) -> Result<(), String> {
        self.0.borrow_mut().insert(id.to_string(), segredo.to_string());
        Ok(())
    }
    fn apagar(&self, id: &str) {
        self.0.borrow_mut().remove(id);
    }
}

#[cfg(windows)]
pub struct WinCofre;

#[cfg(windows)]
impl Cofre for WinCofre {
    fn ler(&self, id: &str) -> Option<String> {
        use windows::core::PCWSTR;
        use windows::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
        let alvo: Vec<u16> = alvo(id).encode_utf16().chain(Some(0)).collect();
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            CredReadW(PCWSTR(alvo.as_ptr()), CRED_TYPE_GENERIC, 0, &mut cred).ok()?;
            let c = &*cred;
            let n = c.CredentialBlobSize as usize;
            let texto = if c.CredentialBlob.is_null() || n == 0 {
                Some(String::new())
            } else {
                // Copia os bytes (o blob pode não estar alinhado a 2 bytes).
                let bytes = std::slice::from_raw_parts(c.CredentialBlob as *const u8, n);
                let v: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|p| u16::from_le_bytes([p[0], p[1]]))
                    .collect();
                // UTF-16 inválido conta como "sem segredo".
                String::from_utf16(&v).ok()
            };
            CredFree(cred as *const _);
            texto
        }
    }

    fn gravar(&self, id: &str, segredo: &str) -> Result<(), String> {
        use windows::core::PWSTR;
        use windows::Win32::Security::Credentials::{
            CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
        };
        let mut alvo: Vec<u16> = alvo(id).encode_utf16().chain(Some(0)).collect();
        let mut usuario: Vec<u16> = "ilhota".encode_utf16().chain(Some(0)).collect();
        let mut blob: Vec<u16> = segredo.encode_utf16().collect();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(alvo.as_mut_ptr()),
            UserName: PWSTR(usuario.as_mut_ptr()),
            CredentialBlobSize: (blob.len() * 2) as u32,
            CredentialBlob: blob.as_mut_ptr() as *mut u8,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        let r = unsafe { CredWriteW(&cred, 0) };
        blob.fill(0);
        r.map_err(|e| format!("Não foi possível gravar no cofre do Windows: {}", e.message()))
    }

    fn apagar(&self, id: &str) {
        use windows::core::PCWSTR;
        use windows::Win32::Security::Credentials::{CredDeleteW, CRED_TYPE_GENERIC};
        let alvo: Vec<u16> = alvo(id).encode_utf16().chain(Some(0)).collect();
        unsafe {
            let _ = CredDeleteW(PCWSTR(alvo.as_ptr()), CRED_TYPE_GENERIC, 0);
        }
    }
}

/// Cofre do sistema no Linux (Secret Service: KWallet, GNOME Keyring).
#[cfg(target_os = "linux")]
pub struct SistemaCofre;

#[cfg(target_os = "linux")]
impl Cofre for SistemaCofre {
    fn ler(&self, id: &str) -> Option<String> {
        crate::linux::segredos::ler(&alvo(id))
    }
    fn gravar(&self, id: &str, segredo: &str) -> Result<(), String> {
        crate::linux::segredos::gravar(&alvo(id), segredo)
    }
    fn apagar(&self, id: &str) {
        crate::linux::segredos::apagar(&alvo(id));
    }
}

/// Remove a conexão da lista e a credencial do cofre. Grava o arquivo primeiro:
/// se a gravação falhar, a lista e a credencial ficam como estavam.
pub fn apagar_conexao(lista: &mut Vec<Conexao>, id: &str, cofre: &dyn Cofre, path: &std::path::Path) -> Result<(), String> {
    let mut nova = lista.clone();
    nova.retain(|c| c.id != id);
    super::modelo::salvar_em(path, &nova)?;
    *lista = nova;
    cofre.apagar(id);
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::conexoes::Auth;

    fn conn(id: &str) -> Conexao {
        Conexao {
            id: id.into(),
            tipo: "ssh".into(),
            nome: format!("srv {id}"),
            grupo: String::new(),
            host: "10.0.0.1".into(),
            porta: 22,
            usuario: "root".into(),
            auth: Auth::Senha,
            chave: String::new(),
            obs: String::new(),
            ultimo_uso: 0,
        }
    }

    #[test]
    fn mem_cofre_basico() {
        let c = MemCofre::default();
        assert_eq!(c.ler("x"), None);
        c.gravar("x", "segredo").unwrap();
        assert_eq!(c.ler("x").as_deref(), Some("segredo"));
        c.apagar("x");
        assert_eq!(c.ler("x"), None);
    }

    #[test]
    fn apagar_remove_credencial() {
        let c = MemCofre::default();
        c.gravar("a", "sa").unwrap();
        c.gravar("b", "sb").unwrap();
        let dir = std::env::temp_dir().join(format!("ilhota-cofre-apagar-{}", std::process::id()));
        let path = dir.join("conexoes.toml");
        let mut lista = vec![conn("a"), conn("b")];
        apagar_conexao(&mut lista, "a", &c, &path).unwrap();
        assert_eq!(lista.len(), 1);
        assert_eq!(lista[0].id, "b");
        assert_eq!(c.ler("a"), None);
        assert_eq!(c.ler("b").as_deref(), Some("sb"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apagar_com_falha_na_gravacao_mantem_credencial() {
        let c = MemCofre::default();
        c.gravar("a", "sa").unwrap();
        // o "diretório" do toml é um arquivo: a gravação falha
        let arq = std::env::temp_dir().join(format!("ilhota-cofre-falha-{}", std::process::id()));
        std::fs::write(&arq, "x").unwrap();
        let mut lista = vec![conn("a")];
        assert!(apagar_conexao(&mut lista, "a", &c, &arq.join("conexoes.toml")).is_err());
        assert_eq!(lista.len(), 1, "a lista não muda");
        assert_eq!(c.ler("a").as_deref(), Some("sa"), "a credencial fica");
        let _ = std::fs::remove_file(&arq);
    }

    #[test]
    fn editar_mantem_senha() {
        let c = MemCofre::default();
        c.gravar("a", "sa").unwrap();
        let mut lista = vec![conn("a")];
        lista[0].nome = "Outro nome".into();
        lista[0].host = "192.168.0.9".into();
        assert_eq!(lista[0].id, "a");
        assert_eq!(c.ler(&lista[0].id).as_deref(), Some("sa"));
    }

    #[test]
    fn alvo_formato() {
        assert_eq!(alvo("abc"), "Ilhota/ssh/abc");
    }

    #[cfg(windows)]
    #[test]
    #[ignore]
    fn cofre_real_ida_e_volta() {
        let c = WinCofre;
        let id = format!("teste-{}", std::process::id());
        let segredo = "p@%!&\"ç🙂";
        let grav = c.gravar(&id, segredo);
        let lido = c.ler(&id);
        c.apagar(&id);
        let depois = c.ler(&id);
        grav.unwrap();
        assert_eq!(lido.as_deref(), Some(segredo));
        assert_eq!(depois, None);
    }
}
