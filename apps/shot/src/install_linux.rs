//! Installing for the current user: the program in `~/.local/share/Programs`, the application menu (a `.desktop` file),
//! its icon and, if asked, the Print Screen key. Nothing here needs administrator rights, and nothing stays running:
//! the desktop starts the program when the key is pressed.

use std::{fs, io, path::PathBuf, process::Command};

use talis_shared::{
    i18n::tr,
    install::{app_slug, data_home, install_dir, install_icon, installed_version, log_failure, remove_icon, replace_exe, roll_back, start_menu_link, write_version},
    setup,
    theme::Lucide,
};

const APP: &str = "Talis Shot";
const EXE: &str = "talis-shot";

/// Print Screen as Qt numbers it (`Qt::Key_Print`).
const PRINT: i32 = 0x0100_0009;

fn installed() -> bool {
    install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file())
}

/// Where it is remembered that Print Screen was taken from Spectacle, to give it back.
fn taken() -> io::Result<PathBuf> {
    Ok(data_home()?.join("Programs").join(APP).join("print-taken"))
}

/// Plasma is the one desktop that lets a program assign a global shortcut to another by itself.
fn plasma() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.to_lowercase().contains("kde"))
}

/// Gives `action` of `component` exactly these keys, through Plasma's shortcut service.
fn set_keys(component: &str, action: &str, component_name: &str, action_name: &str, keys: &[i32]) -> bool {
    let busctl = |args: Vec<String>| Command::new("busctl").args(["--user", "call", "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel"]).args(args).stderr(std::process::Stdio::null()).output();
    let names = [component, action, component_name, action_name].map(str::to_owned);
    // An action that Plasma does not know yet is refused until it is registered.
    let mut register = vec!["doRegister".to_owned(), "as".to_owned(), "4".to_owned()];
    register.extend(names.clone());
    let _ = busctl(register);
    let mut args: Vec<String> = ["setShortcut", "asaiu", "4"].map(str::to_owned).to_vec();
    args.extend(names);
    args.push(keys.len().to_string());
    args.extend(keys.iter().map(i32::to_string));
    // 2: it is there, so its keys are watched (without it the key does nothing); 4: do not load what was saved before.
    args.push("6".to_owned());
    // The answer lists the keys it kept: none when it refused.
    busctl(args).is_ok_and(|out| out.status.success() && (keys.is_empty() || !String::from_utf8_lossy(&out.stdout).trim().starts_with("ai 0")))
}

/// A shortcut as Plasma lists it.
#[derive(Debug, PartialEq)]
struct Shortcut {
    component: String,
    component_name: String,
    action: String,
    action_name: String,
    keys: Vec<i32>,
}

/// The words and numbers of what `busctl` prints: `"quoted text" 12 "more"`.
fn tokens(text: &str) -> Vec<Result<String, i64>> {
    let (mut out, bytes) = (Vec::new(), text.as_bytes());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let mut word = Vec::new();
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 1;
                        // `\303` is a byte in octal; anything else escaped is itself.
                        let octal = bytes[i..].iter().take(3).take_while(|b| (b'0'..=b'7').contains(b)).count();
                        match octal {
                            3 => {
                                word.push(u8::from_str_radix(&text[i..i + 3], 8).unwrap_or(b'?'));
                                i += 3;
                                continue;
                            }
                            _ => word.push(bytes[i]),
                        }
                    } else {
                        word.push(bytes[i]);
                    }
                    i += 1;
                }
                out.push(Ok(String::from_utf8_lossy(&word).into_owned()));
                i += 1;
            }
            b'0'..=b'9' | b'-' => {
                let end = bytes[i..].iter().position(|b| !(b.is_ascii_digit() || *b == b'-')).map_or(bytes.len(), |n| i + n);
                out.push(Err(text[i..end].parse().unwrap_or(0)));
                i = end;
            }
            _ => i += 1,
        }
    }
    out
}

/// What `allShortcutInfos` of a component answers: `a(ssssssaiai) N` and then, for each action, six texts (action,
/// its name, component, its name, context, its name), the keys and the default keys.
fn shortcuts(answer: &str) -> Vec<Shortcut> {
    let text = answer.trim().strip_prefix("a(ssssssaiai)").unwrap_or("");
    let mut tokens = tokens(text).into_iter();
    let _count = tokens.next();
    let mut found = Vec::new();
    loop {
        let mut words = Vec::new();
        for _ in 0..6 {
            match tokens.next() {
                Some(Ok(word)) => words.push(word),
                _ => return found,
            }
        }
        let numbers = |tokens: &mut std::vec::IntoIter<Result<String, i64>>| -> Vec<i32> {
            let Some(Err(n)) = tokens.next() else { return Vec::new() };
            (0..n).filter_map(|_| tokens.next().and_then(Result::err)).map(|k| k as i32).collect()
        };
        let keys = numbers(&mut tokens);
        let _defaults = numbers(&mut tokens);
        found.push(Shortcut { action: words[0].clone(), action_name: words[1].clone(), component: words[2].clone(), component_name: words[3].clone(), keys });
    }
}

fn busctl(args: &[&str]) -> Option<String> {
    let out = Command::new("busctl").arg("--user").args(args).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Who has Print Screen now, other than this program: the shortcut of another one.
fn print_holder() -> Option<Shortcut> {
    let ours = format!("{}.desktop", app_slug(APP));
    let components = busctl(&["call", "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel", "allComponents"])?;
    tokens(components.trim().strip_prefix("ao").unwrap_or("")).into_iter().filter_map(Result::ok).find_map(|path| {
        let answer = busctl(&["call", "org.kde.kglobalaccel", &path, "org.kde.kglobalaccel.Component", "allShortcutInfos"])?;
        shortcuts(&answer).into_iter().find(|s| s.component != ours && s.keys.contains(&PRINT))
    })
}

/// What was taken is written down, to be given back as it was: component, action, their names and the keys it had.
fn remember(holder: &Shortcut) -> io::Result<()> {
    let keys: Vec<String> = holder.keys.iter().map(i32::to_string).collect();
    fs::write(taken()?, format!("{}\n{}\n{}\n{}\n{}\n", holder.component, holder.action, holder.component_name, holder.action_name, keys.join(",")))
}

fn remembered() -> Option<Shortcut> {
    let text = fs::read_to_string(taken().ok()?).ok()?;
    let mut lines = text.lines();
    let (component, action, component_name, action_name) = (lines.next()?.to_owned(), lines.next()?.to_owned(), lines.next()?.to_owned(), lines.next()?.to_owned());
    let keys = lines.next().unwrap_or("").split(',').filter_map(|k| k.parse().ok()).collect();
    Some(Shortcut { component, component_name, action, action_name, keys }).filter(|s| !s.component.is_empty())
}

/// Print Screen goes from whoever has it to this program, or comes back. The application menu entry is what Plasma runs.
fn set_print_key(on: bool) -> io::Result<()> {
    if !plasma() {
        return Ok(());
    }
    let entry = format!("{}.desktop", app_slug(APP));
    let ours = |keys: &[i32]| set_keys(&entry, "_launch", APP, APP, keys);
    let give = |s: &Shortcut, keys: &[i32]| set_keys(&s.component, &s.action, &s.component_name, &s.action_name, keys);
    match on {
        true => {
            // Whoever has it keeps its other keys. If this program already has it, the one it took it from is still written down.
            if let Some(holder) = print_holder() {
                remember(&holder)?;
                let rest: Vec<i32> = holder.keys.iter().copied().filter(|k| *k != PRINT).collect();
                if !give(&holder, &rest) {
                    return Err(io::Error::other(tr("could not take Print Screen from the program that has it", "no se pudo quitar Impr Pant al programa que la tiene")));
                }
            } else if !taken()?.exists() {
                fs::write(taken()?, "")?;
            }
            if !ours(&[PRINT]) {
                return Err(io::Error::other(tr("could not assign Print Screen: this needs the KDE Plasma desktop", "no se pudo asignar Impr Pant: esto necesita el escritorio KDE Plasma")));
            }
            Ok(())
        }
        false => {
            let _ = ours(&[]);
            if let Some(before) = remembered() {
                give(&before, &before.keys);
            }
            let _ = fs::remove_file(taken()?);
            Ok(())
        }
    }
}

/// Copies this executable to its place and records the version. A running program can be replaced on Linux.
pub fn update() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    let old = dir.join("talis-shot.old");
    let swapped = source != target;
    let done = (|| {
        if swapped {
            replace_exe(&source, &target, &old)?;
        }
        write_version(&dir, env!("CARGO_PKG_VERSION"))
    })();
    if let Err(e) = &done {
        let restored = swapped && roll_back(&target, &old);
        log_failure(&dir, env!("CARGO_PKG_VERSION"), e, restored);
    }
    let _ = fs::remove_file(old);
    done
}

/// The entry of the application menu: it starts a capture, which is also what Print Screen runs.
fn entry(target: &std::path::Path) -> io::Result<()> {
    let exec = target.display().to_string().replace('\\', r"\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`");
    let file = start_menu_link(APP)?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        file,
        format!("[Desktop Entry]\nType=Application\nName={APP}\nComment=Screenshots you can draw on\nExec=\"{exec}\" --capture\nIcon={}\nTerminal=false\nCategories=Graphics;Utility;\nStartupNotify=false\nActions=Settings;\n\n[Desktop Action Settings]\nName=Settings\nName[es]=Ajustes\nExec=\"{exec}\" --settings\n", app_slug(APP)),
    )
}

/// Installs: the program, the application menu and, if chosen, the Print Screen key.
pub fn install(print_key: bool) -> io::Result<()> {
    update()?;
    let target = install_dir(APP)?.join(EXE);
    install_icon(APP, include_bytes!("../assets/talis-shot.ico"))?;
    entry(&target)?;
    set_print_key(print_key)
}

/// Removes the program and gives Print Screen back to Spectacle.
pub fn uninstall() -> io::Result<()> {
    let _ = set_print_key(false);
    let _ = fs::remove_file(start_menu_link(APP)?);
    remove_icon(APP);
    let dir = install_dir(APP)?;
    if dir.exists() {
        // Linux lets a running program be deleted.
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

fn capture() {
    if let Ok(dir) = install_dir(APP) {
        let _ = Command::new(dir.join(EXE)).arg("--capture").spawn();
    }
}

/// What is shown when the installer is opened by hand (`--setup`).
pub fn product() -> setup::Product {
    let mut choices = Vec::new();
    if plasma() {
        // The program that has the key today, by the name Plasma knows it by.
        let before = remembered().map(|s| s.component_name).or_else(|| print_holder().map(|s| s.component_name));
        let detail = match before {
            Some(name) => talis_shared::trf!("Captures with Talis Shot instead of {}. Turning it off gives the key back.", "Captura con Talis Shot en vez de {}. Al apagarlo se le devuelve la tecla.", name),
            None => tr("Captures with Talis Shot. Nobody else uses the key.", "Captura con Talis Shot. Nadie más usa la tecla.").to_owned(),
        };
        choices.push(setup::Choice {
            icon: Lucide::Camera,
            title: tr("Print Screen key", "Tecla Impr Pant").into(),
            detail: detail.into(),
            on: taken().is_ok_and(|file| file.exists()) || !installed(),
        });
    }
    setup::Product {
        name: APP,
        version: env!("CARGO_PKG_VERSION"),
        icon: Lucide::Camera,
        installed: installed() && installed_version(&install_dir(APP).unwrap_or_default()).is_some(),
        choices,
        install: |on| install(on.first().copied().unwrap_or(false)),
        open: || Command::new(install_dir(APP)?.join(EXE)).arg("--capture").spawn().map(drop),
        tip: plasma().then(|| setup::Tip {
            choice: 0,
            keys: vec!["Print".into()],
            text: tr("captures the screen", "captura la pantalla").into(),
            button: tr("Try it now", "Probarlo ahora").into(),
            run: capture,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_plasma_answers_is_read() {
        let answer = r#"a(ssssssaiai) 2 "FullScreenScreenShot" "Capturar todo el escritorio" "org.kde.spectacle.desktop" "Spectacle" "default" "Default Context" 1 50331657 1 50331657 "_launch" "Iniciar Spectacle \303\241" "org.kde.spectacle.desktop" "Spectacle" "default" "Default Context" 2 301989971 16777225 2 301989971 16777225"#;
        let found = shortcuts(answer);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].keys, vec![50331657]);
        assert_eq!(found[1].action, "_launch");
        assert_eq!(found[1].action_name, "Iniciar Spectacle á");
        assert_eq!(found[1].component_name, "Spectacle");
        assert_eq!(found[1].keys, vec![301989971, PRINT]);
        assert!(shortcuts("a(ssssssaiai) 0").is_empty());
        assert!(shortcuts("").is_empty());
    }

    #[test]
    fn a_list_of_components_is_read() {
        let paths: Vec<String> = tokens(r#"ao 2 "/component/a_desktop" "/component/b_desktop""#).into_iter().filter_map(Result::ok).collect();
        assert_eq!(paths, ["/component/a_desktop", "/component/b_desktop"]);
    }
}
