//! Integración con Windows: una sola ventana (las demás aperturas le pasan la carpeta y se
//! cierran) y registro en el menú de carpetas.

use std::{
    ffi::c_void,
    fs,
    io::{self, Read, Write},
    os::windows::{io::FromRawHandle, process::CommandExt},
    process::Command,
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::Duration,
};

use crate::extras::Wake;

/// Lo que mandaron otras aperturas y la ventana aún no ha recogido.
static INBOX: Mutex<Vec<String>> = Mutex::new(Vec::new());
static OWNER: AtomicBool = AtomicBool::new(false);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attributes: *const c_void, owner: i32, name: *const u16) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, max: u32, out: u32, input: u32, timeout: u32, attributes: *const c_void) -> *mut c_void;
    fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn AllowSetForegroundWindow(pid: u32) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn ShowWindow(hwnd: isize, command: i32) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
}

fn user() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

fn pipe_name() -> String {
    format!(r"\\.\pipe\Explorador-{}", user())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// `true` si esta es la primera ventana del usuario. La marca dura hasta que el proceso termina.
pub fn first_instance() -> bool {
    let name = wide(&format!("Local\\Explorador-{}", user()));
    let first = unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        const ALREADY_EXISTS: u32 = 183;
        handle.is_null() || GetLastError() != ALREADY_EXISTS
    };
    OWNER.store(first, Relaxed);
    first
}

/// Le pasa la carpeta (o nada) a la ventana que ya está abierta. `false` si no contesta.
pub fn forward(arg: &str) -> bool {
    // Este proceso acaba de recibir el foco del usuario: se lo cede a la ventana abierta.
    unsafe { AllowSetForegroundWindow(u32::MAX) };
    for _ in 0..20 {
        if let Ok(mut pipe) = fs::OpenOptions::new().write(true).open(pipe_name()) {
            return pipe.write_all(arg.as_bytes()).is_ok();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// La ventana propietaria escucha a las demás aperturas.
pub fn listen(wake: Wake) {
    if !OWNER.load(Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let name = wide(&pipe_name());
        loop {
            const INBOUND: u32 = 1;
            const INVALID: isize = -1;
            let pipe = unsafe { CreateNamedPipeW(name.as_ptr(), INBOUND, 0, 255, 0, 4096, 0, std::ptr::null()) };
            if pipe.is_null() || pipe as isize == INVALID {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            const PIPE_CONNECTED: u32 = 535; // el cliente se conectó antes de esperarlo
            let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) != 0 || GetLastError() == PIPE_CONNECTED };
            // El `File` cierra el extremo al soltarse.
            let mut file = unsafe { fs::File::from_raw_handle(pipe) };
            let mut text = String::new();
            if connected && file.read_to_string(&mut text).is_ok() {
                if let Ok(mut inbox) = INBOX.lock() {
                    inbox.push(text);
                }
                wake.ping();
            }
        }
    });
}

pub fn take_inbox() -> Vec<String> {
    INBOX.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default()
}

/// Trae la ventana al frente, también si estaba minimizada.
pub fn raise(hwnd: isize) {
    const RESTORE: i32 = 9;
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

const CLASSES: &str = r"HKCU\Software\Classes";
const VERB: &str = "Explorador";
/// Lo que lanzan Win+E y el icono del Explorador: definirlo en HKCU tapa el de Windows solo para este usuario.
const WIN_E: &str = r"HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow";

/// Las órdenes de `reg.exe` que registran "Abrir en Explorador" en carpetas, fondos de carpeta y
/// discos. Con `default`, además lo hacen la acción por defecto de carpetas y discos, y de Win+E.
pub fn register_commands(exe: &str, default: bool) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for (place, arg) in [("Directory", "%1"), ("Directory\\Background", "%V"), ("Drive", "%1")] {
        let key = format!(r"{CLASSES}\{place}\shell\{VERB}");
        all.push(vec!["add".into(), key.clone(), "/ve".into(), "/d".into(), "Abrir en Explorador".into(), "/f".into()]);
        all.push(vec!["add".into(), format!(r"{key}\command"), "/ve".into(), "/d".into(), format!("\"{exe}\" \"{arg}\""), "/f".into()]);
    }
    if default {
        for place in ["Directory", "Drive"] {
            all.push(vec!["add".into(), format!(r"{CLASSES}\{place}\shell"), "/ve".into(), "/d".into(), VERB.into(), "/f".into()]);
        }
        let command = format!(r"{WIN_E}\command");
        all.push(vec!["add".into(), command.clone(), "/ve".into(), "/d".into(), format!("\"{exe}\""), "/f".into()]);
        // Vacío: sin esto Windows sigue usando su propio manejador e ignora la orden.
        all.push(vec!["add".into(), command, "/v".into(), "DelegateExecute".into(), "/d".into(), "".into(), "/f".into()]);
    }
    all
}

/// Lo contrario: quita todo lo que añade `register_commands`, sin tocar nada más.
pub fn unregister_commands() -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for place in ["Directory", "Directory\\Background", "Drive"] {
        all.push(vec!["delete".into(), format!(r"{CLASSES}\{place}\shell\{VERB}"), "/f".into()]);
    }
    for place in ["Directory", "Drive"] {
        all.push(vec!["delete".into(), format!(r"{CLASSES}\{place}\shell"), "/ve".into(), "/f".into()]);
    }
    all.push(vec!["delete".into(), WIN_E.into(), "/f".into()]);
    all
}

/// Ejecuta las órdenes. Al desregistrar, que algo no exista no es un fallo.
pub fn run_registry(commands: Vec<Vec<String>>, tolerant: bool) -> io::Result<()> {
    for args in commands {
        let status = Command::new("reg.exe").args(&args).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status()?;
        if !status.success() && !tolerant {
            return Err(io::Error::other(format!("reg {} falló", args.join(" "))));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_registro_solo_toca_claves_propias_del_usuario() {
        let add = register_commands(r"C:\x\explorador.exe", true);
        for args in add.iter().chain(&unregister_commands()) {
            // Nunca en HKLM y siempre dentro de Classes del usuario.
            assert!(args[1].starts_with(r"HKCU\Software\Classes\"), "{args:?}");
        }
        // La orden de abrir lleva la ruta entre comillas y la carpeta como argumento.
        let open = "\"C:\\x\\explorador.exe\" \"%1\"".to_owned();
        assert!(add.iter().any(|a| a.contains(&open)));
        // Sin `default` no se cambia la acción por defecto de carpetas ni discos.
        let plain = register_commands("x", false);
        assert!(plain.iter().all(|a| a[1].contains(&format!("shell\\{VERB}"))));
        // Win+E se pone y se quita.
        assert!(add.iter().any(|a| a[1].starts_with(WIN_E)) && unregister_commands().iter().any(|a| a[1] == WIN_E));
    }
}
