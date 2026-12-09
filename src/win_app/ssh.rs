//! Aba SSH da ilha: conexões salvas, mais usadas primeiro; um clique abre o terminal conectado.

use super::*;
use crate::conexoes::{self, desenho};

/// Ordem da aba: a usada mais recentemente primeiro (nunca usadas por último, por nome).
pub(super) fn ordenar_por_uso(v: &mut [conexoes::Conexao]) {
    v.sort_by(|a, b| b.ultimo_uso.cmp(&a.ultimo_uso).then_with(|| a.nome.to_lowercase().cmp(&b.nome.to_lowercase())));
}

pub(super) fn itens(lista: &[conexoes::Conexao], agora: i64) -> Vec<ui::SshItem> {
    lista
        .iter()
        .map(|c| ui::SshItem {
            nome: conexoes::conectar::titulo(c),
            detalhe: desenho::detalhe(c),
            quando: if c.ultimo_uso > 0 { desenho::ha(c.ultimo_uso, agora) } else { String::new() },
        })
        .collect()
}

impl App {
    /// Recarrega a lista do disco (a janela Conexões ou outro programa pode ter mexido).
    pub(super) fn ssh_recarregar(&mut self) {
        let mut v = conexoes::carregar();
        ordenar_por_uso(&mut v);
        self.ssh_lista = v;
        self.ssh_em = std::time::Instant::now();
    }

    pub(super) fn ssh_view(&mut self) -> Vec<ui::SshItem> {
        if self.tab != Tab::Ssh || self.open.value <= 0.0 {
            return Vec::new();
        }
        if self.ssh_em.elapsed().as_secs() >= 3 {
            self.ssh_recarregar();
        }
        itens(&self.ssh_lista, desenho::agora())
    }

    pub(super) fn ssh_abrir(&mut self, i: usize) {
        let Some(c) = self.ssh_lista.get(i) else { return };
        let (id, nome) = (c.id.clone(), conexoes::conectar::titulo(c));
        log(&format!("ssh: conectando em {nome}"));
        if let Err(e) = conexoes::conectar::conectar(&id) {
            log(&format!("ssh: {e}"));
            self.show_notice(ui::G_WARN, "Não deu para conectar".into(), e.chars().take(80).collect(), self.tab);
        }
        self.ssh_recarregar(); // o "último uso" mudou
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(nome: &str, uso: i64) -> conexoes::Conexao {
        conexoes::Conexao { id: nome.into(), tipo: "ssh".into(), nome: nome.into(), grupo: String::new(), host: "h".into(), porta: 22, usuario: "u".into(), auth: Default::default(), chave: String::new(), obs: String::new(), ultimo_uso: uso }
    }

    #[test]
    fn mais_usada_primeiro_e_nunca_usadas_por_nome() {
        let mut v = vec![c("zeta", 0), c("beta", 50), c("alfa", 0), c("gama", 90)];
        ordenar_por_uso(&mut v);
        let nomes: Vec<_> = v.iter().map(|x| x.nome.as_str()).collect();
        assert_eq!(nomes, ["gama", "beta", "alfa", "zeta"]);
    }

    #[test]
    fn itens_mostram_quando_so_se_ja_usada() {
        let v = vec![c("a", 0), c("b", 1000)];
        let it = itens(&v, 1000 + 7200);
        assert_eq!(it[0].quando, "");
        assert_eq!(it[1].quando, "há 2 h");
        assert_eq!(it[1].detalhe, "u@h");
    }
}
