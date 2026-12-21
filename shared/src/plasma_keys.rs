//! Plasma's shortcut service (KGlobalAccel): giving a global key to a program of ours, taking it from whoever had it and
//! giving it back as it was. Only Plasma lets a program do this by itself; anywhere else these do nothing.

use std::{fs, io, path::Path, process::Command};

use crate::i18n::tr;

/// Plasma is the one desktop that lets a program assign a global shortcut to another by itself.
pub fn plasma() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.to_lowercase().contains("kde"))
}

/// The program that gets the key: the entry of the application menu, which Plasma runs (`_launch`), and its names.
pub struct Ours<'a> {
    pub component: &'a str,
    pub action: &'a str,
    pub name: &'a str,
}

/// Gives `action` of `component` exactly these keys, through Plasma's shortcut service.
pub fn set_keys(component: &str, action: &str, component_name: &str, action_name: &str, keys: &[i32]) -> bool {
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
pub struct Shortcut {
    pub component: String,
    pub component_name: String,
    pub action: String,
    pub action_name: String,
    pub keys: Vec<i32>,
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

/// Who has `key` now, other than `ours`: the shortcut of another program.
pub fn holder(key: i32, ours: &str) -> Option<Shortcut> {
    let answer = busctl(&["call", "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel", "getGlobalShortcutsByKey", "i", &key.to_string()])?;
    shortcuts(&answer).into_iter().find(|s| s.component != ours && s.keys.contains(&key))
}

/// What was taken is written down, to be given back as it was: component, action, their names and the keys it had.
fn remember(file: &Path, holder: &Shortcut) -> io::Result<()> {
    let keys: Vec<String> = holder.keys.iter().map(i32::to_string).collect();
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(file, format!("{}\n{}\n{}\n{}\n{}\n", holder.component, holder.action, holder.component_name, holder.action_name, keys.join(",")))
}

pub fn remembered(file: &Path) -> Option<Shortcut> {
    let text = fs::read_to_string(file).ok()?;
    let mut lines = text.lines();
    let (component, action, component_name, action_name) = (lines.next()?.to_owned(), lines.next()?.to_owned(), lines.next()?.to_owned(), lines.next()?.to_owned());
    let keys = lines.next().unwrap_or("").split(',').filter_map(|k| k.parse().ok()).collect();
    Some(Shortcut { component, component_name, action, action_name, keys }).filter(|s| !s.component.is_empty())
}

/// Whether `key` was taken (and is still to be given back): `file` is where that is written down.
pub fn taken(file: &Path) -> bool {
    file.exists()
}

/// `key` goes from whoever has it to `ours`, which keeps it until `give_back`. Whoever had it keeps its other keys.
pub fn take(key: i32, ours: &Ours, file: &Path) -> io::Result<()> {
    if !plasma() {
        return Ok(());
    }
    let give = |s: &Shortcut, keys: &[i32]| set_keys(&s.component, &s.action, &s.component_name, &s.action_name, keys);
    // If this program already has it, the one it took it from is still written down.
    if let Some(holder) = holder(key, ours.component) {
        remember(file, &holder)?;
        let rest: Vec<i32> = holder.keys.iter().copied().filter(|k| *k != key).collect();
        if !give(&holder, &rest) {
            return Err(io::Error::other(tr("could not take the shortcut from the program that has it", "no se pudo quitar el atajo al programa que lo tiene")));
        }
    } else if !file.exists() {
        remember_nobody(file)?;
    }
    if !set_keys(ours.component, ours.action, ours.name, ours.name, &[key]) {
        return Err(io::Error::other(tr("could not assign the shortcut: this needs the KDE Plasma desktop", "no se pudo asignar el atajo: esto necesita el escritorio KDE Plasma")));
    }
    Ok(())
}

fn remember_nobody(file: &Path) -> io::Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(file, "")
}

/// The key goes back to whoever had it, with the keys it had.
pub fn give_back(ours: &Ours, file: &Path) -> io::Result<()> {
    if !plasma() {
        return Ok(());
    }
    let _ = set_keys(ours.component, ours.action, ours.name, ours.name, &[]);
    if let Some(before) = remembered(file) {
        set_keys(&before.component, &before.action, &before.component_name, &before.action_name, &before.keys);
    }
    let _ = fs::remove_file(file);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Print Screen as Qt numbers it.
    const PRINT: i32 = 0x0100_0009;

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
