//! Avisos do Claude Code na ilha.
//!
//! O Claude Code chama `ilhota.exe --claude-hook` nos eventos "Stop" (terminou de
//! responder) e "Notification" (pede permissão / espera resposta), mandando um
//! JSON pela entrada padrão. Aqui ele vira um aviso para a API local da Ilhota.
//! Nunca falha para o Claude: qualquer erro sai com código 0 e em silêncio.

use std::io::{Read, Seek, SeekFrom};

use serde_json::Value;

/// Ícones (nomes da API) que a ilha trata como avisos do Claude.
pub const ICON_DONE: &str = "claude";
pub const ICON_WAIT: &str = "claude-wait";

pub fn is_claude(icon: &str) -> bool {
    icon == ICON_DONE || icon == ICON_WAIT
}

/// Lê o evento da entrada padrão e manda para a ilha: o que o Claude está fazendo
/// (para a ilha fechada) e, quando é o caso, um aviso.
pub fn hook(port: u16) {
    let mut input = String::new();
    let _ = std::io::stdin().take(1 << 20).read_to_string(&mut input);
    if let Some(a) = activity_for(&input) {
        let json = serde_json::json!({ "session": a.session, "state": a.state, "project": a.project, "text": a.text }).to_string();
        let _ = crate::api::post(port, "/claude", &json);
    }
    if let Some((title, body, icon)) = notice_for(&input) {
        let _ = crate::api::send_cli(port, &title, &body, icon);
    }
}

/// Estado de uma conversa do Claude, para mostrar na ilha fechada.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub session: String,
    /// "working", "waiting" (pede permissão) ou "done" (terminou / fechou).
    pub state: String,
    pub project: String,
    pub text: String,
}

pub fn activity_for(input: &str) -> Option<Activity> {
    let j: Value = serde_json::from_str(input).ok()?;
    let s = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mk = |state: &str, text: String| Activity { session: s("session_id"), state: state.into(), project: ultimo_componente(&s("cwd")), text };
    match s("hook_event_name").as_str() {
        "UserPromptSubmit" => Some(mk("working", "Pensando…".into())),
        "PreToolUse" => Some(mk("working", tool_text(&s("tool_name"), j.get("tool_input").unwrap_or(&Value::Null)))),
        "Notification" => {
            let kind = s("notification_type");
            if e_permissao(&s("message"), &kind) {
                let (_, detail) = translate(&s("message"), &kind);
                Some(mk("waiting", detail))
            } else {
                None // "esperando sua resposta" depois de terminar: só o aviso
            }
        }
        "Stop" if j.get("stop_hook_active").and_then(|v| v.as_bool()) != Some(true) => Some(mk("done", String::new())),
        "SessionEnd" => Some(mk("done", String::new())),
        _ => None,
    }
}

fn cut(t: &str, n: usize) -> String {
    let t = t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    if t.chars().count() > n {
        format!("{}…", t.chars().take(n - 1).collect::<String>().trim_end())
    } else {
        t
    }
}

/// O que a ferramenta está fazendo, em português curto.
pub fn tool_text(tool: &str, input: &Value) -> String {
    let f = |k: &str| input.get(k).and_then(|v| v.as_str()).unwrap_or("");
    match tool {
        "Bash" | "PowerShell" => {
            let d = f("description");
            if !d.is_empty() { cut(d, 60) } else { format!("Rodando {}", cut(f("command"), 50)) }
        }
        "Edit" | "MultiEdit" | "Write" => format!("Editando {}", ultimo_componente(f("file_path"))),
        "NotebookEdit" => format!("Editando {}", ultimo_componente(f("notebook_path"))),
        "Read" => format!("Lendo {}", ultimo_componente(f("file_path"))),
        "Grep" => format!("Procurando “{}”", cut(f("pattern"), 30)),
        "Glob" => "Procurando arquivos".into(),
        "WebFetch" => "Lendo uma página".into(),
        "WebSearch" => format!("Pesquisando: {}", cut(f("query"), 40)),
        "Task" | "Agent" => {
            let d = f("description");
            if d.is_empty() { "Subagente trabalhando".into() } else { format!("Subagente: {}", cut(d, 40)) }
        }
        "TodoWrite" => "Organizando tarefas".into(),
        "Skill" => format!("Usando {}", f("skill")),
        t if t.ends_with("update_plan") || t.ends_with("wrap_up") => "Organizando tarefas".into(),
        t if t.starts_with("mcp__") => {
            let name = t.rsplit("__").next().unwrap_or(t);
            format!("Usando {}", name.replace('_', " "))
        }
        "" => "Trabalhando".into(),
        t => format!("Usando {t}"),
    }
}

/// (título, detalhe, ícone) do aviso para um evento do Claude Code.
pub fn notice_for(input: &str) -> Option<(String, String, &'static str)> {
    let j: Value = serde_json::from_str(input).ok()?;
    let s = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let project = ultimo_componente(&s("cwd"));
    let event = s("hook_event_name");
    match event.as_str() {
        "Stop" => {
            if j.get("stop_hook_active").and_then(|v| v.as_bool()) == Some(true) {
                return None; // o próprio hook fez o Claude continuar
            }
            let last = Some(s("last_assistant_message")).filter(|m| !m.trim().is_empty()).or_else(|| last_reply(&s("transcript_path")));
            let summary = last.map(|m| summarize(&m)).unwrap_or_default();
            Some((title("Claude terminou", &project), summary, ICON_DONE))
        }
        "Notification" => {
            let (head, detail) = translate(&s("message"), &s("notification_type"));
            Some((title(head, &project), detail, ICON_WAIT))
        }
        _ => None,
    }
}

fn title(head: &str, project: &str) -> String {
    if project.is_empty() {
        head.to_string()
    } else {
        format!("{head} · {project}")
    }
}

/// Último componente de um caminho (pasta do projeto ou nome do arquivo).
fn ultimo_componente(caminho: &str) -> String {
    caminho.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

/// Pedido de permissão do Claude Code (o aviso vem em inglês).
fn e_permissao(msg: &str, kind: &str) -> bool {
    kind == "permission_prompt" || msg.to_lowercase().contains("permission")
}

/// Mensagens do Claude Code (em inglês) → português.
fn translate(msg: &str, kind: &str) -> (&'static str, String) {
    let low = msg.to_lowercase();
    if e_permissao(msg, kind) {
        // "Claude needs your permission to use Bash"
        let tool = msg.split(" to use ").nth(1).map(|t| t.trim().trim_end_matches('.').to_string());
        return ("Claude pede permissão", tool.map(|t| format!("Para usar {t}")).unwrap_or_else(|| "Aprove ou recuse no Claude".into()));
    }
    if kind == "idle_prompt" || low.contains("waiting for your input") {
        return ("Claude espera você", "Esperando sua resposta".into());
    }
    if kind == "elicitation_dialog" || low.contains("question") {
        return ("Claude tem uma pergunta", summarize(msg));
    }
    ("Claude precisa de atenção", summarize(msg))
}

/// Primeira linha útil do texto, sem marcação, cortada.
fn summarize(text: &str) -> String {
    let line = text
        .lines()
        .map(|l| l.trim().trim_start_matches(['#', '>', '-', '*', ' ']).replace("**", "").replace('`', ""))
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default();
    let line = line.trim();
    if line.chars().count() > 140 {
        let cut: String = line.chars().take(137).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_string()
    }
}

/// Última resposta em texto do Claude no histórico da conversa (JSONL).
fn last_reply(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(512 * 1024); // só o fim do arquivo
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    for line in text.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v.get("type").and_then(|t| t.as_str()) != Some("assistant") {
            continue;
        }
        let Some(content) = v.pointer("/message/content").and_then(|c| c.as_array()) else { continue };
        let joined: Vec<&str> = content.iter().filter(|c| c.get("type").and_then(|t| t.as_str()) == Some("text")).filter_map(|c| c.get("text").and_then(|t| t.as_str())).collect();
        let t = joined.join("\n");
        if !t.trim().is_empty() {
            return Some(t);
        }
    }
    None
}

/// Linux: ainda não traz a janela para a frente.
#[cfg(not(windows))]
pub fn focus_window() -> bool {
    crate::linux::ilha::ativar(|j| j.app_id.to_lowercase().contains("claude"))
}

/// Traz a janela do Claude (app de desktop) para a frente.
#[cfg(windows)]
pub fn focus_window() -> bool {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_MENU};
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp.0 as *mut Option<HWND>);
        if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).map(|o| !o.0.is_null()).unwrap_or(false) || GetWindowTextLengthW(h) == 0 {
            return true.into();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if crate::foreground_exe(pid).as_deref() == Some("claude") {
            *out = Some(h);
            return false.into();
        }
        true.into()
    }
    let mut found: Option<HWND> = None;
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize));
        let Some(h) = found else { return false };
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        // o Windows só deixa trocar o foco logo depois de uma tecla: um Alt solto
        keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        SetForegroundWindow(h).as_bool()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission() {
        let (t, b, i) = notice_for(r#"{"hook_event_name":"Notification","cwd":"C:\\proj\\ilhota","message":"Claude needs your permission to use Bash","notification_type":"permission_prompt"}"#).unwrap();
        assert_eq!(t, "Claude pede permissão · ilhota");
        assert_eq!(b, "Para usar Bash");
        assert_eq!(i, ICON_WAIT);
    }

    #[test]
    fn idle() {
        let (t, b, _) = notice_for(r#"{"hook_event_name":"Notification","cwd":"/x/app/","message":"Claude is waiting for your input"}"#).unwrap();
        assert_eq!(t, "Claude espera você · app");
        assert_eq!(b, "Esperando sua resposta");
    }

    #[test]
    fn stop_reads_transcript() {
        let p = std::env::temp_dir().join(format!("ilhota-claude-{}.jsonl", std::process::id()));
        std::fs::write(&p, "{\"type\":\"user\",\"message\":{\"content\":\"oi\"}}\n{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"## Pronto\\n\\n**Build** ok e testes passando\"}]}}\n{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"x\"}]}}\n").unwrap();
        let input = serde_json::json!({"hook_event_name":"Stop","cwd":"C:\\a\\b","transcript_path":p.to_string_lossy()}).to_string();
        let (t, b, i) = notice_for(&input).unwrap();
        let _ = std::fs::remove_file(&p);
        assert_eq!(t, "Claude terminou · b");
        assert_eq!(b, "Pronto");
        assert_eq!(i, ICON_DONE);
    }

    #[test]
    fn activities() {
        let a = activity_for(r#"{"hook_event_name":"PreToolUse","session_id":"s1","cwd":"C:\\p\\ilhota","tool_name":"Edit","tool_input":{"file_path":"C:\\p\\ilhota\\src\\main.rs"}}"#).unwrap();
        assert_eq!((a.session.as_str(), a.state.as_str(), a.project.as_str(), a.text.as_str()), ("s1", "working", "ilhota", "Editando main.rs"));
        let a = activity_for(r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"cargo build --release\necho x"}}"#).unwrap();
        assert_eq!(a.text, "Rodando cargo build --release");
        let a = activity_for(r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"x","description":"Build release"}}"#).unwrap();
        assert_eq!(a.text, "Build release");
        assert_eq!(activity_for(r#"{"hook_event_name":"UserPromptSubmit"}"#).unwrap().text, "Pensando…");
        assert_eq!(activity_for(r#"{"hook_event_name":"Stop"}"#).unwrap().state, "done");
        assert_eq!(activity_for(r#"{"hook_event_name":"Notification","message":"Claude needs your permission to use Bash"}"#).unwrap().state, "waiting");
        assert!(activity_for(r#"{"hook_event_name":"Notification","message":"Claude is waiting for your input"}"#).is_none());
        assert_eq!(tool_text("mcp__ccd_turn__update_plan", &Value::Null), "Organizando tarefas");
        assert_eq!(tool_text("mcp__x__read_page", &Value::Null), "Usando read page");
    }

    #[test]
    fn ignores_other_events_and_loops() {
        assert!(notice_for(r#"{"hook_event_name":"PreToolUse"}"#).is_none());
        assert!(notice_for(r#"{"hook_event_name":"Stop","stop_hook_active":true}"#).is_none());
        assert!(notice_for("lixo").is_none());
    }
}
