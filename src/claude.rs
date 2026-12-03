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

/// Lê o evento da entrada padrão e manda para a ilha.
pub fn hook(port: u16) {
    let mut input = String::new();
    let _ = std::io::stdin().take(1 << 20).read_to_string(&mut input);
    if let Some((title, body, icon)) = notice_for(&input) {
        let _ = crate::api::send_cli(port, &title, &body, icon);
    }
}

/// (título, detalhe, ícone) do aviso para um evento do Claude Code.
pub fn notice_for(input: &str) -> Option<(String, String, &'static str)> {
    let j: Value = serde_json::from_str(input).ok()?;
    let s = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let project = project_name(&s("cwd"));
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

fn project_name(cwd: &str) -> String {
    cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

/// Mensagens do Claude Code (em inglês) → português.
fn translate(msg: &str, kind: &str) -> (&'static str, String) {
    let low = msg.to_lowercase();
    if kind == "permission_prompt" || low.contains("permission") {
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

/// Traz a janela do Claude (app de desktop) para a frente.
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
    fn ignores_other_events_and_loops() {
        assert!(notice_for(r#"{"hook_event_name":"PreToolUse"}"#).is_none());
        assert!(notice_for(r#"{"hook_event_name":"Stop","stop_hook_active":true}"#).is_none());
        assert!(notice_for("lixo").is_none());
    }
}
