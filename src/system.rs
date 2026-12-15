//! Integración con Windows: una sola ventana (las demás aperturas le pasan la carpeta y se
//! cierran) y registro en el menú de carpetas.

use std::{
    ffi::c_void,
    fs,
    io::{self, Read, Write},
    os::windows::{io::FromRawHandle, process::CommandExt},
    path::PathBuf,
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
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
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

/// `true` si ningún otro proceso del usuario tiene ya esta marca. Dura hasta que el proceso termina.
pub fn claim(what: &str) -> bool {
    let name = wide(&format!("Local\\{what}-{}", user()));
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        const ALREADY_EXISTS: u32 = 183;
        handle.is_null() || GetLastError() != ALREADY_EXISTS
    }
}

/// `true` si esta es la primera ventana del usuario.
pub fn first_instance() -> bool {
    let first = claim("Explorador");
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

/// Deja la ventana sin el marco que Windows pone a una creada sin estilo (lo hace GPUI con las
/// emergentes): sin esto se ve un borde alrededor de lo transparente.
pub fn remove_frame(hwnd: isize) {
    const GWL_STYLE: i32 = -16;
    const WS_POPUP_VISIBLE: u32 = 0x9000_0000;
    // NOSIZE | NOMOVE | NOZORDER | NOACTIVATE | FRAMECHANGED
    const REFRAME: u32 = 0x1 | 0x2 | 0x4 | 0x10 | 0x20;
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, WS_POPUP_VISIBLE as i32 as isize);
        SetWindowPos(hwnd, 0, 0, 0, 0, 0, REFRAME);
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

/// Dónde queda instalado: una carpeta del usuario, sin permisos de administrador.
fn install_dir() -> io::Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("falta LOCALAPPDATA"))?;
    Ok(PathBuf::from(local).join("Programs").join("Explorador"))
}

fn start_menu_link() -> io::Result<PathBuf> {
    let roaming = std::env::var_os("APPDATA").ok_or_else(|| io::Error::other("falta APPDATA"))?;
    Ok(PathBuf::from(roaming).join(r"Microsoft\Windows\Start Menu\Programs\Explorador.lnk"))
}

/// Lo que arranca con la sesión del usuario.
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const LAUNCHER: &str = "ExploradorLanzador";

/// Cierra el lanzador en marcha (y nada más), para poder reemplazar el ejecutable.
fn stop_launcher() {
    let script = "Get-CimInstance Win32_Process -Filter \"name='explorador.exe'\" | Where-Object CommandLine -like '*--lanzador*' | ForEach-Object { Stop-Process -Id $_.ProcessId -Force; Wait-Process -Id $_.ProcessId -ErrorAction SilentlyContinue }";
    let _ = Command::new("powershell.exe").args(["-NoProfile", "-Command", script]).creation_flags(0x0800_0000).status();
}

/// Copia el programa (y mpv, si lo tiene) a su sitio, lo pone en el menú Inicio y lo deja por defecto.
pub fn install() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir()?;
    let target = dir.join("explorador.exe");
    fs::create_dir_all(&dir)?;
    stop_launcher();
    if source != target {
        // Uno en uso no se puede sobrescribir, pero sí apartar: así se actualiza con ventanas abiertas.
        let old = dir.join("explorador.viejo.exe");
        let _ = fs::remove_file(&old);
        let _ = fs::rename(&target, &old);
        fs::copy(&source, &target)?;
    }
    // mpv está junto al ejecutable o en la raíz del proyecto (dos niveles sobre target\release).
    let mpv = source.ancestors().skip(1).take(3).map(|a| a.join(r"mpv\mpv.exe")).find(|p| p.is_file());
    let installed_mpv = dir.join(r"mpv\mpv.exe");
    if let Some(mpv) = mpv.filter(|m| *m != installed_mpv) {
        fs::create_dir_all(dir.join("mpv"))?;
        fs::copy(mpv, installed_mpv)?;
    }
    // Las rutas van por variables de entorno: así no hay que escaparlas dentro de la orden.
    let script = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:EXPLORADOR_LINK); $s.TargetPath = $env:EXPLORADOR_EXE; $s.Save()";
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", script])
        .env("EXPLORADOR_LINK", start_menu_link()?)
        .env("EXPLORADOR_EXE", &target)
        .creation_flags(0x0800_0000)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("no se pudo crear el acceso del menú Inicio"));
    }
    run_registry(register_commands(&target.display().to_string(), true), false)?;
    let autostart = format!("\"{}\" --lanzador", target.display());
    run_registry(vec![["add", RUN, "/v", LAUNCHER, "/d", &autostart, "/f"].map(String::from).to_vec()], false)?;
    // Y ya en marcha, sin esperar a reiniciar la sesión.
    Command::new(target).arg("--lanzador").spawn()?;
    Ok(())
}

/// Deshace `install`. El ejecutable en marcha no se puede borrar a sí mismo: se avisa dónde queda.
pub fn uninstall() -> io::Result<()> {
    run_registry(unregister_commands(), true)?;
    run_registry(vec![["delete", RUN, "/v", LAUNCHER, "/f"].map(String::from).to_vec()], true)?;
    stop_launcher();
    let _ = fs::remove_file(start_menu_link()?);
    let dir = install_dir()?;
    if std::env::current_exe()?.starts_with(&dir) {
        println!("Borra a mano la carpeta {}", dir.display());
    } else if dir.exists() {
        fs::remove_dir_all(dir)?;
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
