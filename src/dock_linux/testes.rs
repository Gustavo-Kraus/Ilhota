use super::*;

fn jan(id: u32, mae: u32, estado: u32, x: i32) -> Aberta {
    let mut j = Aberta::default().com_estado(estado);
    (j.id, j.mae, j.geo) = (id, mae, (x, 0, 100, 100));
    j
}

#[test]
fn dialogo_conta_como_a_mae() {
    let l = [jan(1, 0, 0, 0), jan(2, 1, 1, 0), jan(3, 99, 0, 0), jan(4, 5, 0, 0), jan(5, 4, 0, 0)];
    assert_eq!(lista::raiz(&l, 2), 1);
    assert_eq!(lista::raiz(&l, 3), 3, "a mãe já fechou");
    lista::raiz(&l, 4); // círculo: só não pode travar
}

#[test]
fn tela_cheia_so_no_monitor_certo() {
    let (t1, t2) = (Rect::new(0.0, 0.0, 1000.0, 800.0), Rect::new(1000.0, 0.0, 1000.0, 800.0));
    let ativa_cheia = [jan(1, 0, 1 | 8, 0)];
    assert!(lista::cheia_em(&ativa_cheia, t1) && !lista::cheia_em(&ativa_cheia, t2));
    // outra janela em foco por cima do vídeo: a dock volta
    assert!(!lista::cheia_em(&[jan(1, 0, 8, 0), jan(2, 0, 1, 50)], t1));
    // foco no outro monitor: o vídeo continua mandando aqui
    assert!(lista::cheia_em(&[jan(1, 0, 8, 0), jan(2, 0, 1, 1200)], t1));
}

#[test]
fn fixados_e_pastas() {
    assert_eq!(toggle_pin("nao.existe.a.desktop|-", "nao.existe.b.desktop"), "nao.existe.a.desktop|-|nao.existe.b.desktop");
    assert_eq!(toggle_pin("nao.existe.a.desktop|-", "nao.existe.a.desktop"), "-");
    let v = |s: &str| pins(s);
    assert_eq!(lista::tirar_da_pasta(v("x|@P>a>b>c|y"), "@P>a>b>c", "b"), v("x|@P>a>c|b|y"));
    assert_eq!(lista::tirar_da_pasta(v("x|@P>a>b|y"), "@P>a>b", "a"), v("x|b|a|y"), "com um só a pasta some");
    let d = std::env::temp_dir();
    let a = lista::resolver(&d.to_string_lossy());
    assert!(a.folder && a.prog.is_none());
}

#[test]
fn casa_avisos_com_o_app() {
    let mut a = App::new("org.telegram.desktop".into(), "org.telegram.desktop.desktop".into(), "Telegram".into(), true);
    assert!(a.matches("telegram") && a.matches("Telegram Desktop") && !a.matches("e") && !a.matches("signal"));
    a.key = "org.mozilla.firefox".into();
    assert!(a.navegador());
}
