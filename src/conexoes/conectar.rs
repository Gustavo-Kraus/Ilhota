//! Monta o comando `ssh` e abre a aba do terminal (Windows Terminal ou console).
//! Nenhum segredo entra aqui: a senha só sai pelo askpass (stdout).

use super::{validar, Auth, Conexao};
use std::path::Path;

/// Argumentos do `ssh.exe` (sem o executável).
pub fn ssh_args(c: &Conexao) -> Vec<String> {
    // uma tentativa só: senha salva errada custa uma falha no servidor, não três
    let mut v = vec!["-p".to_string(), c.porta.to_string(), "-o".to_string(), "NumberOfPasswordPrompts=1".to_string()];
    if c.auth == Auth::Chave && !c.chave.is_empty() {
        v.push("-i".into());
        v.push(c.chave.clone());
    }
    v.push(format!("{}@{}", c.usuario, c.host));
    v
}

/// Argumentos do `mstsc.exe` (sem o executável). A senha não entra aqui.
pub fn rdp_args(c: &Conexao) -> Vec<String> {
    vec![format!("/v:{}:{}", c.host, c.porta)]
}

/// Argumentos do ssh com aspas nos que têm espaço (para a linha de comando).
pub fn args_citados(c: &Conexao) -> Vec<String> {
    ssh_args(c).into_iter().map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a }).collect()
}

/// Texto que vem depois de `cmd.exe /d /c`.
pub fn linha_cmd(c: &Conexao, exe: &Path, token: &str) -> String {
    let args = args_citados(c);
    format!(
        "set SSH_ASKPASS={}&& set SSH_ASKPASS_REQUIRE=force&& set DISPLAY=ilhota&& set ILHOTA_SSH_ID={}&& set ILHOTA_SSH_TOKEN={}&& ssh.exe {}",
        exe.display(),
        c.id,
        token,
        args.join(" ")
    )
}

/// Título da aba: nome sem aspas (acentos mantidos); vazio → `usuario@host`.
pub fn titulo(c: &Conexao) -> String {
    let t: String = c.nome.chars().filter(|&ch| ch != '"').collect();
    let t = t.trim();
    if t.is_empty() {
        super::desenho::detalhe(c)
    } else {
        t.to_string()
    }
}

#[derive(Debug, PartialEq)]
pub enum Abrir {
    Terminal { args: Vec<String> },
    Console { linha: String },
}

/// O Windows Terminal trata `;` como separador de comandos próprio;
/// `\;` o entrega literal ao programa.
fn esc_wt(s: &str) -> String {
    s.replace(';', r"\;")
}

/// Linha de comando completa do `wt.exe`, montada à mão (passada com `raw_arg`):
/// o escape do `Command` do Rust não é o que o `wt`/`cmd` esperam.
/// Cada argumento com espaço ou aspas vai entre aspas, com `"` -> `\"`
/// (regras de CommandLineToArgvW, que o `wt` usa para ler a linha).
pub fn linha_wt(args: &[String]) -> String {
    args.iter().map(|a| citar(a)).collect::<Vec<_>>().join(" ")
}

fn citar(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut barras = 0;
    for ch in a.chars() {
        match ch {
            '\\' => barras += 1,
            '"' => {
                out.push_str(&"\\".repeat(barras * 2 + 1));
                out.push('"');
                barras = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(barras));
                out.push(ch);
                barras = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(barras * 2));
    out.push('"');
    out
}

pub fn plano(c: &Conexao, exe: &Path, token: &str, tem_wt: bool) -> Result<Abrir, String> {
    validar(c)?;
    if c.id.is_empty() || !c.id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') {
        return Err("id da conexão inválido".into());
    }
    if exe.to_string_lossy().contains(['"', '&', '|', '<', '>', '^', '%', '(', ')']) {
        return Err("caminho do Ilhota contém caracteres que o terminal não aceita".into());
    }
    let linha = linha_cmd(c, exe, token);
    if !tem_wt {
        return Ok(Abrir::Console { linha });
    }
    let args = [
        "new-tab",
        "--title",
        &titulo(c),
        "--suppressApplicationTitle",
        "cmd.exe",
        "/d",
        "/c",
        &linha,
    ]
    .iter()
    .map(|a| esc_wt(a))
    .collect();
    Ok(Abrir::Terminal { args })
}

#[cfg(windows)]
fn tem_wt() -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join("wt.exe").is_file()))
        .unwrap_or(false)
}

fn novo_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CONTADOR: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
    let mix = nanos ^ ((std::process::id() as u64) << 32) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("{mix:016x}")
}

/// Grava a credencial que o mstsc usa para `host` (alvo `TERMSRV/host`), só
/// na sessão do Windows. A senha vai pela API, nunca na linha de comando.
#[cfg(windows)]
fn gravar_termsrv(host: &str, usuario: &str, senha: &str) -> Result<(), String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Security::Credentials::{CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_SESSION, CRED_TYPE_GENERIC};
    let mut alvo: Vec<u16> = format!("TERMSRV/{host}").encode_utf16().chain(Some(0)).collect();
    // já existe credencial do mstsc para este host (que não é desta sessão ou de outro usuário): não troca
    let mut antiga: *mut CREDENTIALW = std::ptr::null_mut();
    if unsafe { CredReadW(PCWSTR(alvo.as_ptr()), CRED_TYPE_GENERIC, 0, &mut antiga) }.is_ok() {
        // UserName nulo faria o to_string ler memória inválida (wcslen de nulo)
        let proprio = unsafe { (*antiga).Persist == CRED_PERSIST_SESSION && !(*antiga).UserName.is_null() && (*antiga).UserName.to_string().ok().as_deref() == Some(usuario) };
        unsafe { CredFree(antiga as *const _) };
        if !proprio {
            return Err("Já existe senha salva do mstsc para este host; remova em Gerenciador de Credenciais ou abra sem senha salva.".into());
        }
    }
    let mut user: Vec<u16> = usuario.encode_utf16().chain(Some(0)).collect();
    let mut blob: Vec<u16> = senha.encode_utf16().collect();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(alvo.as_mut_ptr()),
        UserName: PWSTR(user.as_mut_ptr()),
        CredentialBlobSize: (blob.len() * 2) as u32,
        CredentialBlob: blob.as_mut_ptr() as *mut u8,
        Persist: CRED_PERSIST_SESSION,
        ..Default::default()
    };
    let r = unsafe { CredWriteW(&cred, 0) };
    blob.fill(0);
    r.map_err(|e| format!("Não foi possível guardar a senha para o mstsc: {}", e.message()))
}

/// Grava a credencial temporária (se houver senha) e abre o mstsc.
#[cfg(windows)]
fn abrir_rdp(c: &Conexao, senha: Option<String>) -> Result<(), String> {
    if let Some(s) = senha.filter(|s| !s.is_empty()) {
        if c.usuario.is_empty() {
            return Err("Informe o usuário para usar a senha salva.".into());
        }
        gravar_termsrv(&c.host, &c.usuario, &s)?;
    }
    std::process::Command::new("mstsc.exe")
        .args(rdp_args(c))
        .spawn()
        .map_err(|e| format!("mstsc.exe: {e}"))?;
    Ok(())
}

/// Abre o terminal (SSH) ou a área de trabalho remota (RDP) e marca o último uso.
pub fn conectar(id: &str) -> Result<(), String> {
    let mut lista = super::carregar();
    let c = lista
        .iter()
        .find(|c| c.id == id)
        .cloned()
        .ok_or_else(|| "conexão não encontrada".to_string())?;
    abrir(&c)?;
    if let Some(x) = lista.iter_mut().find(|x| x.id == id) {
        x.ultimo_uso = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
    }
    super::salvar(&lista)?;
    crate::log(&format!("{}: conectando em {}", c.sigla(), titulo(&c)));
    Ok(())
}

/// Casca fina sobre `plano`.
#[cfg(windows)]
fn abrir(c: &Conexao) -> Result<(), String> {
    use super::cofre::{Cofre, WinCofre};
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

    if c.pc() {
        return Err("Ver outro PC pela Ilhota ainda só funciona no Linux.".into());
    }
    if c.rdp() {
        validar(c)?;
        return abrir_rdp(c, WinCofre.ler(&c.id));
    }
    let exe = std::env::current_exe().map_err(|e| format!("exe: {e}"))?;
    match plano(c, &exe, &novo_token(), tem_wt())? {
        Abrir::Terminal { args } => {
            Command::new("wt.exe")
                .raw_arg(linha_wt(&args))
                .spawn()
                .map_err(|e| format!("wt.exe: {e}"))?;
        }
        Abrir::Console { linha } => {
            // raw_arg: o cmd.exe não entende o escape de aspas do Rust.
            Command::new("cmd.exe")
                .raw_arg(format!("/d /c \"{linha}\""))
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn()
                .map_err(|e| format!("cmd.exe: {e}"))?;
        }
    }
    Ok(())
}

/// O ssh roda no terminal padrão; a senha só passa pelo askpass, nunca pela linha de comando.
#[cfg(target_os = "linux")]
fn abrir(c: &Conexao) -> Result<(), String> {
    use crate::linux::terminal;
    validar(c)?;
    if c.rdp() {
        return abrir_rdp(c);
    }
    let exe = std::env::current_exe().map_err(|e| format!("programa da Ilhota: {e}"))?;
    if c.pc() {
        // programa à parte: vídeo a 60 quadros não divide nada com a ilha, e uma queda não a leva junto
        let mut filho = std::process::Command::new(exe).args(["--remoto", &c.id]).spawn().map_err(|e| format!("Ilhota: {e}"))?;
        let _ = std::thread::spawn(move || filho.wait());
        return Ok(());
    }
    let args: Vec<String> = std::iter::once("ssh".to_string()).chain(ssh_args(c)).collect();
    let mut cmd = terminal::comando(Some(&titulo(c)), None, &args).ok_or("Não achei um terminal instalado.")?;
    cmd.env("SSH_ASKPASS", exe).env("SSH_ASKPASS_REQUIRE", "force").env("ILHOTA_SSH_ID", &c.id).env("ILHOTA_SSH_TOKEN", novo_token());
    terminal::soltar(cmd).map_err(|e| format!("terminal: {e}"))
}

/// `--remoto <id>`: pareia na primeira vez, abre o PC em tela cheia e volta quando ele fecha.
#[cfg(target_os = "linux")]
pub fn rodar_pc(id: &str) {
    if let Err(e) = tentar_pc(id) {
        crate::log(&format!("remoto: {e}"));
        crate::linux::pergunta::perguntar("PC remoto", &e, None, "Fechar");
    }
}

#[cfg(target_os = "linux")]
fn tentar_pc(id: &str) -> Result<(), String> {
    use super::cofre::{Cofre, SistemaCofre};
    use crate::linux::pergunta::perguntar;
    use crate::phone::{hex, unhex};
    use crate::remoto::{cifra::Chaves, cliente, visitante};
    let mut c = super::carregar().into_iter().find(|c| c.id == id && c.pc()).ok_or("Conexão não encontrada.")?;
    // a chave deste PC, criada uma vez: "secreta publica"
    const COFRE: &str = "pc-remoto";
    let guardada = SistemaCofre.ler(COFRE).and_then(|s| {
        let (a, b) = s.split_once(' ')?;
        Some(Chaves { secreta: unhex(a)?, publica: unhex(b)? })
    });
    let chaves = match guardada {
        Some(k) => k,
        None => {
            let k = Chaves::novas()?;
            SistemaCofre.gravar(COFRE, &format!("{} {}", hex(&k.secreta), hex(&k.publica)))?;
            // chave nova: nenhum pareamento antigo vale
            c.chave.clear();
            k
        }
    };
    loop {
        if c.chave.is_empty() {
            let texto = format!("Na Ilhota do outro PC, ligue o acesso remoto e digite aqui o código que ela mostrar.\nEndereço: {}", c.host);
            let Some(cod) = perguntar("Parear com o PC", &texto, Some(false), "Parear") else { return Ok(()) };
            let nome = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
            c.chave = hex(&cliente::parear(&chaves, &cod, &c.host, c.porta, nome.trim())?.chave);
            // relê: a lista pode ter mudado enquanto a pergunta estava aberta
            let mut l = super::carregar();
            l.iter_mut().filter(|x| x.id == id).for_each(|x| x.chave = c.chave.clone());
            super::salvar(&l)?;
        }
        let anfitriao = unhex(&c.chave).unwrap_or_default();
        match cliente::conectar(&chaves, &anfitriao, &c.host, c.porta) {
            Ok(enlace) => return visitante::rodar(visitante::Pedido { titulo: titulo(&c), enlace, log: crate::log }),
            // quem esqueceu este PC não responde nada: daqui não dá para saber se é isso ou se está desligado
            Err(e) => match perguntar("PC remoto", &format!("{e} Se este computador foi removido da lista dele, pareie de novo."), None, "Parear de novo") {
                Some(_) => c.chave.clear(),
                None => return Ok(()),
            },
        }
    }
}

/// Comando do FreeRDP para copiar (sem a senha).
#[cfg(target_os = "linux")]
pub fn rdp_linha(c: &Conexao) -> String {
    format!("xfreerdp3 {}", rdp_args_linux(c).join(" "))
}

#[cfg(target_os = "linux")]
fn rdp_args_linux(c: &Conexao) -> Vec<String> {
    let mut v = rdp_args(c);
    if !c.usuario.is_empty() {
        v.push(format!("/u:{}", c.usuario));
    }
    // confia no certificado da primeira vez e recusa se ele mudar depois
    v.extend(["/cert:tofu".into(), "/dynamic-resolution".into(), "+clipboard".into()]);
    v
}

/// Tudo vai pela entrada padrão do FreeRDP: a senha não aparece na lista de processos.
#[cfg(target_os = "linux")]
fn abrir_rdp(c: &Conexao) -> Result<(), String> {
    use super::cofre::{Cofre, SistemaCofre};
    use std::io::Write;
    use std::process::{Command, Stdio};
    let exe = ["xfreerdp3", "xfreerdp"].iter().find_map(|n| crate::linux::terminal::no_path(n)).ok_or("Para abrir RDP, instale o pacote freerdp.")?;
    let mut args = rdp_args_linux(c);
    let senha = match SistemaCofre.ler(&c.id).filter(|s| !s.is_empty()) {
        Some(s) => s,
        None => crate::linux::pergunta::perguntar(&titulo(c), &format!("Senha de {} em {}", c.usuario, c.host), Some(true), "Conectar").ok_or("Conexão cancelada.")?,
    };
    if senha.contains(['\n', '\r']) {
        return Err("A senha salva tem quebra de linha.".into());
    }
    args.push(format!("/p:{senha}"));
    let mut filho = Command::new(exe).arg("/args-from:stdin").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("FreeRDP: {e}"))?;
    if let Some(mut i) = filho.stdin.take() {
        i.write_all(args.join("\n").as_bytes()).map_err(|e| format!("FreeRDP: {e}"))?;
    }
    let _ = std::thread::spawn(move || filho.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conexoes::{Cofre, MemCofre};
    use std::path::PathBuf;

    fn con() -> Conexao {
        Conexao {
            id: "abc123".into(),
            tipo: "ssh".into(),
            nome: "Fafa".into(),
            grupo: String::new(),
            host: "14.141.0.10".into(),
            porta: 22,
            usuario: "fafa".into(),
            auth: Auth::Senha,
            chave: String::new(),
            obs: String::new(),
            ultimo_uso: 0,
        }
    }

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Program Files\Ilhota\ilhota.exe")
    }

    #[test]
    fn args_basicos() {
        assert_eq!(ssh_args(&con()), ["-p", "22", "-o", "NumberOfPasswordPrompts=1", "fafa@14.141.0.10"]);
        let mut c = con();
        c.auth = Auth::Chave;
        c.chave = r"C:\Users\x\.ssh\id_rsa".into();
        assert_eq!(
            ssh_args(&c),
            ["-p", "22", "-o", "NumberOfPasswordPrompts=1", "-i", r"C:\Users\x\.ssh\id_rsa", "fafa@14.141.0.10"]
        );
    }

    #[test]
    fn linha_exata() {
        assert_eq!(
            linha_cmd(&con(), &exe(), "tok0123456789abc"),
            r"set SSH_ASKPASS=C:\Program Files\Ilhota\ilhota.exe&& set SSH_ASKPASS_REQUIRE=force&& set DISPLAY=ilhota&& set ILHOTA_SSH_ID=abc123&& set ILHOTA_SSH_TOKEN=tok0123456789abc&& ssh.exe -p 22 -o NumberOfPasswordPrompts=1 fafa@14.141.0.10"
        );
    }

    #[test]
    fn chave_com_espaco_entre_aspas() {
        let mut c = con();
        c.auth = Auth::Chave;
        c.chave = r"C:\Meus Docs\id".into();
        assert!(linha_cmd(&c, &exe(), "t").ends_with(r#"-i "C:\Meus Docs\id" fafa@14.141.0.10"#));
    }

    #[test]
    fn titulo_sem_aspas() {
        let mut c = con();
        c.nome = r#"Cliente "Fafa" Ltda"#.into();
        assert_eq!(titulo(&c), "Cliente Fafa Ltda");
        c.nome = "Conexão ção".into();
        assert_eq!(titulo(&c), "Conexão ção");
        c.nome = String::new();
        assert_eq!(titulo(&c), "fafa@14.141.0.10");
    }

    #[test]
    fn invalida_nao_abre() {
        let mut c = con();
        c.host = "x&calc".into();
        assert!(plano(&c, &exe(), "t", true).is_err());
        assert!(plano(&c, &exe(), "t", false).is_err());
    }

    #[test]
    fn terminal_args_exatos() {
        let c = con();
        let linha = linha_cmd(&c, &exe(), "t");
        assert_eq!(
            plano(&c, &exe(), "t", true).unwrap(),
            Abrir::Terminal {
                args: vec![
                    "new-tab".into(),
                    "--title".into(),
                    "Fafa".into(),
                    "--suppressApplicationTitle".into(),
                    "cmd.exe".into(),
                    "/d".into(),
                    "/c".into(),
                    linha
                ]
            }
        );
    }

    #[test]
    fn sem_wt_usa_console() {
        let c = con();
        assert_eq!(
            plano(&c, &exe(), "t", false).unwrap(),
            Abrir::Console { linha: linha_cmd(&c, &exe(), "t") }
        );
    }

    #[test]
    fn ponto_e_virgula_escapado_para_wt() {
        let mut c = con();
        c.nome = "a;b".into();
        let exe = PathBuf::from(r"C:\a;b\ilhota.exe");
        match plano(&c, &exe, "t", true).unwrap() {
            Abrir::Terminal { args } => {
                assert_eq!(args[2], r"a\;b");
                assert!(args[7].contains(r"C:\a\;b\ilhota.exe"));
                // todo `;` restante vem precedido de `\`
                for a in &args {
                    for (i, _) in a.match_indices(';') {
                        assert_eq!(&a[i - 1..i], "\\");
                    }
                }
            }
            _ => panic!("esperava Terminal"),
        }
        // No console (cmd) a linha segue sem escape.
        match plano(&c, &exe, "t", false).unwrap() {
            Abrir::Console { linha } => assert!(linha.contains(r"C:\a;b\ilhota.exe")),
            _ => panic!("esperava Console"),
        }
    }

    #[test]
    fn nada_secreto_na_linha() {
        let c = con();
        let cofre = MemCofre::default();
        cofre.gravar(&c.id, "segredo123").unwrap();
        assert!(!linha_cmd(&c, &exe(), "t").contains("segredo123"));
        match plano(&c, &exe(), "t", true).unwrap() {
            Abrir::Terminal { args } => assert!(args.iter().all(|a| !a.contains("segredo123"))),
            _ => panic!("esperava Terminal"),
        }
    }

    #[test]
    fn linha_wt_exata_com_espacos() {
        let dir = std::env::temp_dir().join(format!("ilhota conectar {}", crate::conexoes::novo_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let chave = dir.join("id");
        std::fs::write(&chave, "x").unwrap();
        let mut c = con();
        c.nome = "Meu Servidor".into();
        c.auth = Auth::Chave;
        c.chave = chave.to_string_lossy().into_owned();
        let Abrir::Terminal { args } = plano(&c, &exe(), "t", true).unwrap() else {
            panic!("esperava Terminal")
        };
        let k = c.chave.clone();
        let esperado = format!(
            r#"new-tab --title "Meu Servidor" --suppressApplicationTitle cmd.exe /d /c "set SSH_ASKPASS=C:\Program Files\Ilhota\ilhota.exe&& set SSH_ASKPASS_REQUIRE=force&& set DISPLAY=ilhota&& set ILHOTA_SSH_ID=abc123&& set ILHOTA_SSH_TOKEN=t&& ssh.exe -p 22 -o NumberOfPasswordPrompts=1 -i \"{k}\" fafa@14.141.0.10""#
        );
        assert_eq!(linha_wt(&args), esperado);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn citar_barras_antes_de_aspas() {
        assert_eq!(citar(r"a b\"), r#""a b\\""#);
        assert_eq!(citar(r#"x\"y"#), r#""x\\\"y""#);
        assert_eq!(citar(r#"x"y"#), r#""x\"y""#);
        assert_eq!(citar("simples"), "simples");
    }

    #[test]
    fn exe_com_metacaractere_rejeitado() {
        for ruim in [r"C:\a&b\i.exe", r"C:\a%b\i.exe", r"C:\a(b)\i.exe", r"C:\a^b\i.exe", r#"C:\a"b\i.exe"#] {
            let e = PathBuf::from(ruim);
            assert!(plano(&con(), &e, "t", true).is_err(), "{ruim}");
            assert!(plano(&con(), &e, "t", false).is_err(), "{ruim}");
        }
    }

    #[test]
    fn mstsc_args_exatos() {
        let mut c = con();
        c.tipo = "rdp".into();
        c.host = "10.0.0.1".into();
        c.porta = 3389;
        c.usuario = "ana".into();
        assert_eq!(rdp_args(&c), ["/v:10.0.0.1:3389"]);
        c.porta = 2233;
        assert_eq!(rdp_args(&c), ["/v:10.0.0.1:2233"]);
        assert!(rdp_args(&c).iter().all(|a| !a.contains("ana")), "usuário não vai na linha");
    }

    #[test]
    fn id_invalido_rejeitado() {
        for ruim in ["", "a b", "a&b", "a%b", "ç"] {
            let mut c = con();
            c.id = ruim.into();
            assert!(plano(&c, &exe(), "t", true).is_err(), "{ruim:?}");
        }
        let mut c = con();
        c.id = "ab_C-9".into();
        assert!(plano(&c, &exe(), "t", true).is_ok());
    }
}
