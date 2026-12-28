//! Senhas no cofre do sistema (Secret Service: KWallet no Plasma, GNOME Keyring no GNOME).
//! O segredo nunca é logado nem impresso.

use std::collections::HashMap;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const NOME: &str = "org.freedesktop.secrets";
const RAIZ: &str = "/org/freedesktop/secrets";
type Segredo = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

struct Cofre {
    conn: Connection,
    sessao: OwnedObjectPath,
}

impl Cofre {
    fn abrir() -> zbus::Result<Cofre> {
        let conn = Connection::session()?;
        // "plain": os bytes só passam pelo barramento da própria sessão do usuário
        let (_, sessao): (OwnedValue, OwnedObjectPath) = Proxy::new(&conn, NOME, RAIZ, "org.freedesktop.Secret.Service")?.call("OpenSession", &("plain", Value::from("")))?;
        Ok(Cofre { conn, sessao })
    }

    fn servico(&self) -> zbus::Result<Proxy<'_>> {
        Proxy::new(&self.conn, NOME, RAIZ, "org.freedesktop.Secret.Service")
    }

    /// Espera o usuário responder à janela do cofre ("/" = não precisou perguntar).
    fn prompt(&self, p: &OwnedObjectPath) -> zbus::Result<bool> {
        if p.as_str() == "/" {
            return Ok(true);
        }
        let px = Proxy::new(&self.conn, NOME, p.as_str(), "org.freedesktop.Secret.Prompt")?;
        let mut fim = px.receive_signal("Completed")?;
        px.call::<_, _, ()>("Prompt", &(""))?;
        let Some(m) = fim.next() else { return Ok(false) };
        let (dispensado, _): (bool, OwnedValue) = m.body().deserialize()?;
        Ok(!dispensado)
    }

    fn destrancar(&self, o: &[OwnedObjectPath]) -> zbus::Result<bool> {
        if o.is_empty() {
            return Ok(true);
        }
        let (_, p): (Vec<OwnedObjectPath>, OwnedObjectPath) = self.servico()?.call("Unlock", &(o))?;
        self.prompt(&p)
    }

    fn achar(&self, chave: &str) -> zbus::Result<Option<OwnedObjectPath>> {
        let (livres, trancados): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = self.servico()?.call("SearchItems", &(HashMap::from([("ilhota", chave)])))?;
        if let Some(i) = livres.into_iter().next() {
            return Ok(Some(i));
        }
        if trancados.is_empty() || !self.destrancar(&trancados)? {
            return Ok(None);
        }
        Ok(trancados.into_iter().next())
    }

    fn ler(&self, chave: &str) -> zbus::Result<Option<String>> {
        let Some(i) = self.achar(chave)? else { return Ok(None) };
        let (s,): (Segredo,) = Proxy::new(&self.conn, NOME, i.as_str(), "org.freedesktop.Secret.Item")?.call_method("GetSecret", &(&self.sessao))?.body().deserialize()?;
        Ok(String::from_utf8(s.2).ok())
    }

    fn gravar(&self, chave: &str, segredo: &str) -> zbus::Result<bool> {
        let alvo: OwnedObjectPath = self.servico()?.call("ReadAlias", &("default"))?;
        if alvo.as_str() == "/" {
            return Ok(false); // cofre desligado nas configurações do sistema
        }
        if !self.destrancar(std::slice::from_ref(&alvo))? {
            return Ok(false);
        }
        let col = Proxy::new(&self.conn, NOME, alvo.as_str(), "org.freedesktop.Secret.Collection")?;
        let props: HashMap<&str, Value> = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Value::from(format!("Ilhota: {chave}"))),
            ("org.freedesktop.Secret.Item.Attributes", Value::from(HashMap::from([("ilhota", chave)]))),
        ]);
        let valor = (ObjectPath::from(&self.sessao), Vec::<u8>::new(), segredo.as_bytes().to_vec(), "text/plain; charset=utf8");
        let (_, p): (OwnedObjectPath, OwnedObjectPath) = col.call("CreateItem", &(props, valor, true))?;
        self.prompt(&p)
    }

    fn apagar(&self, chave: &str) -> zbus::Result<()> {
        if let Some(i) = self.achar(chave)? {
            let p: OwnedObjectPath = Proxy::new(&self.conn, NOME, i.as_str(), "org.freedesktop.Secret.Item")?.call("Delete", &())?;
            self.prompt(&p)?;
        }
        Ok(())
    }
}

pub fn ler(chave: &str) -> Option<String> {
    match Cofre::abrir().and_then(|c| c.ler(chave)) {
        Ok(s) => s,
        Err(e) => {
            crate::log(&format!("cofre: não deu para ler: {e}"));
            None
        }
    }
}

pub fn gravar(chave: &str, segredo: &str) -> Result<(), String> {
    match Cofre::abrir().and_then(|c| c.gravar(chave, segredo)) {
        Ok(true) => Ok(()),
        Ok(false) => Err("O cofre de senhas do sistema está trancado ou desligado.".into()),
        Err(e) => Err(format!("Não foi possível gravar no cofre de senhas do sistema: {e}")),
    }
}

pub fn apagar(chave: &str) {
    if let Err(e) = Cofre::abrir().and_then(|c| c.apagar(chave)) {
        crate::log(&format!("cofre: não deu para apagar: {e}"));
    }
}

#[cfg(test)]
mod testes {
    /// Mexe no cofre de verdade (item próprio, apagado no fim).
    #[test]
    #[ignore]
    fn cofre_real_ida_e_volta() {
        let chave = format!("teste-{}", std::process::id());
        let segredo = "p@%!&\"ç🙂";
        let g = super::gravar(&chave, segredo);
        let lido = super::ler(&chave);
        super::apagar(&chave);
        let depois = super::ler(&chave);
        g.unwrap();
        assert_eq!(lido.as_deref(), Some(segredo));
        assert_eq!(depois, None);
    }
}
