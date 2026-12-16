//! Integración con Windows: una sola ventana (las demás aperturas le pasan la carpeta y se
//! cierran) y registro en el menú de carpetas.

use std::{
    ffi::c_void,
    fs,
    io::{self, Read, Write},
    os::windows::{io::FromRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::Duration,
};

use crate::extras::Wake;

/// Lo que mandaron otras aperturas y la ventana aún no ha recogido.
static INBOX: Mutex<Vec<String>> = Mutex::new(Vec::new());
static OWNER: AtomicBool = AtomicBool::new(false);

const APP: &str = "Talis Files";
/// El nombre del lanzador.
pub const LAUNCHER_NAME: &str = "Talis Launcher";
const EXE: &str = "talis-files.exe";
/// El nombre que tuvo antes: al instalar se retira lo suyo y sus datos pasan a este.
const OLD: &str = "Lumifile";
const OLD_EXE: &str = "lumifile.exe";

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
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
}

fn user() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

fn pipe_name() -> String {
    format!(r"\\.\pipe\{APP}-{}", user())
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
    let first = claim(APP);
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

/// Deja la ventana sin el marco que Windows pone a una creada sin estilo (lo hace GPUI con las
/// emergentes): sin esto se ve un borde alrededor de lo transparente.
pub fn remove_frame(hwnd: isize) {
    const GWL_STYLE: i32 = -16;
    const WS_POPUP: u32 = 0x8000_0000;
    // NOSIZE | NOMOVE | NOZORDER | NOACTIVATE | FRAMECHANGED
    const REFRAME: u32 = 0x1 | 0x2 | 0x4 | 0x10 | 0x20;
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, WS_POPUP as i32 as isize);
        SetWindowPos(hwnd, 0, 0, 0, 0, 0, REFRAME);
    }
}

const CLASSES: &str = r"HKCU\Software\Classes";
const VERB: &str = APP;
/// Lo que lanzan Win+E y el icono del Explorador: definirlo en HKCU tapa el de Windows solo para este usuario.
const WIN_E: &str = r"HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow";

/// Las órdenes de `reg.exe` que registran "Abrir en Talis Files" en carpetas, fondos de carpeta y
/// discos. Con `default`, además lo hacen la acción por defecto de carpetas y discos, y de Win+E.
pub fn register_commands(exe: &str, default: bool) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for (place, arg) in [("Directory", "%1"), ("Directory\\Background", "%V"), ("Drive", "%1")] {
        let key = format!(r"{CLASSES}\{place}\shell\{VERB}");
        all.push(vec!["add".into(), key.clone(), "/ve".into(), "/d".into(), format!("Abrir en {APP}"), "/f".into()]);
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
    all.extend(default_off_commands());
    all
}

/// Devuelve carpetas, discos y Win+E a Windows; las entradas "Abrir en" se quedan.
fn default_off_commands() -> Vec<Vec<String>> {
    let mut all: Vec<_> = ["Directory", "Drive"].iter().map(|place| words(&["delete", &format!(r"{CLASSES}\{place}\shell"), "/ve", "/f"])).collect();
    all.push(words(&["delete", WIN_E, "/f"]));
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

fn env_dir(name: &str) -> io::Result<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).ok_or_else(|| io::Error::other(format!("falta {name}")))
}

/// Dónde queda instalado: una carpeta del usuario, sin permisos de administrador.
fn install_dir(name: &str) -> io::Result<PathBuf> {
    Ok(env_dir("LOCALAPPDATA")?.join("Programs").join(name))
}

fn start_menu_link(name: &str) -> io::Result<PathBuf> {
    Ok(env_dir("APPDATA")?.join(format!(r"Microsoft\Windows\Start Menu\Programs\{name}.lnk")))
}

/// Este ejecutable es el instalado (no una compilación ni una descarga).
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| install_dir(APP).is_ok_and(|dir| exe.starts_with(dir)))
}

/// Lo que arranca con la sesión del usuario.
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const LAUNCHER: &str = "TalisFilesLanzador";
/// La entrada de "Aplicaciones instaladas".
const UNINSTALL: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Talis Files";

fn words(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

/// Cierra el lanzador en marcha (y nada más), para poder reemplazar el ejecutable.
fn stop_launcher(exe: &str) {
    let script = format!("Get-CimInstance Win32_Process -Filter \"name='{exe}'\" | Where-Object CommandLine -like '*--lanzador*' | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force; Wait-Process -Id $_.ProcessId -ErrorAction SilentlyContinue }}");
    let _ = Command::new("powershell.exe").args(["-NoProfile", "-Command", &script]).creation_flags(0x0800_0000).status();
}

/// Los datos (configuración, pestañas, etiquetas e índice) pasan de la carpeta con el nombre anterior a la nueva.
fn migrate(base: &Path) {
    let (old, new) = (base.join(OLD), base.join(APP));
    if !old.is_dir() {
        return;
    }
    // Una carpeta nueva vacía (basta con haber abierto el programa sin instalar) no debe impedirlo; solo se
    // borra si de verdad no tiene nada.
    let _ = fs::remove_dir(&new);
    if !new.exists() {
        // Si algo la tiene abierta se queda donde está, sin perder nada.
        let _ = fs::rename(old, new);
    }
}

/// Quita la instalación con el nombre anterior, si la hay, conservando sus datos y su mpv.
fn retire_old(dir: &Path) -> io::Result<()> {
    let old = install_dir(OLD)?;
    if !old.exists() {
        return Ok(());
    }
    stop_launcher(OLD_EXE);
    let mut commands: Vec<_> = ["Directory", "Directory\\Background", "Drive"]
        .iter()
        .map(|place| words(&["delete", &format!(r"{CLASSES}\{place}\shell\{OLD}"), "/f"]))
        .collect();
    commands.push(words(&["delete", RUN, "/v", "LumifileLanzador", "/f"]));
    commands.push(words(&["delete", &UNINSTALL.replace(APP, OLD), "/f"]));
    run_registry(commands, true)?;
    let _ = fs::remove_file(start_menu_link(OLD)?);
    if !dir.join("mpv").exists() {
        let _ = fs::rename(old.join("mpv"), dir.join("mpv"));
    }
    // Con una ventana antigua abierta queda el .exe en uso: no estorba.
    let _ = fs::remove_dir_all(old);
    Ok(())
}

/// Copia este ejecutable a su sitio, anota la versión y (re)arranca el lanzador.
pub fn update() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    stop_launcher(EXE);
    if source != target {
        // Uno en uso no se puede sobrescribir, pero sí apartar: así se actualiza con ventanas abiertas.
        let old = dir.join("talis-files.viejo.exe");
        let _ = fs::remove_file(&old);
        let _ = fs::rename(&target, &old);
        fs::copy(&source, &target)?;
    }
    let exe = target.display().to_string();
    let entry = [("DisplayName", APP.to_owned()), ("DisplayVersion", crate::update::VERSION.to_owned()), ("DisplayIcon", exe.clone()), ("Publisher", APP.to_owned()), ("UninstallString", format!("\"{exe}\" --desinstalar"))];
    run_registry(entry.iter().map(|(name, value)| words(&["add", UNINSTALL, "/v", name, "/d", value, "/f"])).collect(), false)?;
    if options().launcher {
        Command::new(target).arg("--lanzador").spawn()?;
    }
    Ok(())
}

/// Lo que se elige al instalar y se cambia después en Configuración. La verdad está en el registro.
#[derive(Clone, Copy)]
pub struct Options {
    pub default_explorer: bool,
    pub launcher: bool,
}

fn reg_query(key: &str, value: &[&str]) -> Option<String> {
    let out = Command::new("reg.exe").args(["query", key]).args(value).creation_flags(0x0800_0000).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn options() -> Options {
    Options {
        default_explorer: reg_query(&format!(r"{CLASSES}\Directory\shell"), &["/ve"]).is_some_and(|out| out.contains(APP)),
        launcher: reg_query(RUN, &["/v", LAUNCHER]).is_some(),
    }
}

/// Lo que se propone al instalar: lo que ya estuviera elegido o, de cero, todo.
pub fn proposed() -> Options {
    let fresh = !install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file());
    if fresh { Options { default_explorer: true, launcher: true } } else { options() }
}

pub fn set_default_explorer(on: bool) -> io::Result<()> {
    if on {
        let target = install_dir(APP)?.join(EXE);
        run_registry(register_commands(&target.display().to_string(), true), false)
    } else if options().default_explorer {
        run_registry(default_off_commands(), true)
    } else {
        // El predeterminado es otro: no se toca.
        Ok(())
    }
}

/// Activa o desactiva el lanzador: su arranque con Windows y el proceso que escucha el atajo.
pub fn set_launcher(on: bool) -> io::Result<()> {
    let target = install_dir(APP)?.join(EXE);
    if on {
        let autostart = format!("\"{}\" --lanzador", target.display());
        run_registry(vec![words(&["add", RUN, "/v", LAUNCHER, "/d", &autostart, "/f"])], false)?;
        Command::new(target).arg("--lanzador").spawn()?;
    } else {
        run_registry(vec![words(&["delete", RUN, "/v", LAUNCHER, "/f"])], true)?;
        stop_launcher(EXE);
    }
    Ok(())
}

/// Lo que se ve al abrir a mano el instalador.
pub fn product() -> crate::setup::Product {
    use crate::{setup, theme::Lucide};
    let now = proposed();
    setup::Product {
        name: APP,
        version: crate::update::VERSION,
        icon: Lucide::FolderOpen,
        installed: install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file()),
        choices: vec![
            setup::Choice { icon: Lucide::FolderOpen, title: "Explorador predeterminado".into(), detail: "Las carpetas y Win+E abren Talis Files.".into(), on: now.default_explorer },
            setup::Choice { icon: Lucide::Search, title: LAUNCHER_NAME.into(), detail: "Win+Alt+Espacio para abrir programas y archivos. Arranca con Windows.".into(), on: now.launcher },
        ],
        install: |on| install(Options { default_explorer: on[0], launcher: on[1] }),
        open: || Command::new(install_dir(APP)?.join(EXE)).spawn().map(drop),
    }
}

/// Instala: el programa (y mpv, si lo tiene), el menú Inicio, "Abrir en" y lo que se haya elegido.
pub fn install(chosen: Options) -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    // El lanzador vigila la carpeta de la configuración: se cierra antes de traer los datos.
    stop_launcher(EXE);
    stop_launcher(OLD_EXE);
    migrate(&env_dir("APPDATA")?);
    migrate(&env_dir("LOCALAPPDATA")?);
    retire_old(&dir)?;
    // mpv está junto al ejecutable o en la raíz del proyecto (dos niveles sobre target\release).
    let mpv = source.ancestors().skip(1).take(3).map(|a| a.join(r"mpv\mpv.exe")).find(|p| p.is_file());
    let installed_mpv = dir.join(r"mpv\mpv.exe");
    if let Some(mpv) = mpv.filter(|m| *m != installed_mpv) {
        fs::create_dir_all(dir.join("mpv"))?;
        fs::copy(mpv, installed_mpv)?;
    }
    update()?;
    // Las rutas van por variables de entorno: así no hay que escaparlas dentro de la orden.
    let script = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:TALIS_LINK); $s.TargetPath = $env:TALIS_EXE; $s.Save()";
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", script])
        .env("TALIS_LINK", start_menu_link(APP)?)
        .env("TALIS_EXE", &target)
        .creation_flags(0x0800_0000)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("no se pudo crear el acceso del menú Inicio"));
    }
    run_registry(register_commands(&target.display().to_string(), false), false)?;
    set_default_explorer(chosen.default_explorer)?;
    set_launcher(chosen.launcher)
}

/// Espera (10 s como mucho) a que termine el proceso `pid`: la ventana que se actualizó.
pub fn wait_for(pid: u32) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe {
        let process = OpenProcess(SYNCHRONIZE, 0, pid);
        if process != 0 {
            WaitForSingleObject(process, 10_000);
            CloseHandle(process);
        }
    }
}

/// Deshace `install`. La configuración y las etiquetas se conservan.
pub fn uninstall() -> io::Result<()> {
    run_registry(unregister_commands(), true)?;
    run_registry(vec![words(&["delete", RUN, "/v", LAUNCHER, "/f"]), words(&["delete", UNINSTALL, "/f"])], true)?;
    stop_launcher(EXE);
    let _ = fs::remove_file(start_menu_link(APP)?);
    if let Some(index) = crate::index::cache_file() {
        let _ = fs::remove_file(index);
    }
    let dir = install_dir(APP)?;
    if installed() {
        // Un ejecutable en marcha no se puede borrar: lo hace una consola oculta un momento después.
        Command::new("cmd.exe")
            .raw_arg(format!("/c ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display()))
            .current_dir(std::env::temp_dir())
            .creation_flags(0x0800_0000)
            .spawn()?;
    } else if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_datos_del_nombre_anterior_pasan_al_nuevo() {
        let base = std::env::temp_dir().join(format!("talis-migrar-{}", std::process::id()));
        fs::create_dir_all(base.join(OLD)).unwrap();
        fs::write(base.join(OLD).join("etiquetas.txt"), "a").unwrap();
        fs::create_dir_all(base.join(APP)).unwrap();
        migrate(&base);
        assert_eq!(fs::read_to_string(base.join(APP).join("etiquetas.txt")).unwrap(), "a");
        // Lo que ya hay con el nombre nuevo no se pisa.
        fs::create_dir_all(base.join(OLD)).unwrap();
        migrate(&base);
        assert!(base.join(OLD).is_dir() && base.join(APP).join("etiquetas.txt").is_file());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn el_registro_solo_toca_claves_propias_del_usuario() {
        let add = register_commands(r"C:\x\talis-files.exe", true);
        for args in add.iter().chain(&unregister_commands()) {
            // Nunca en HKLM y siempre dentro de Classes del usuario.
            assert!(args[1].starts_with(r"HKCU\Software\Classes\"), "{args:?}");
        }
        // La orden de abrir lleva la ruta entre comillas y la carpeta como argumento.
        let open = "\"C:\\x\\talis-files.exe\" \"%1\"".to_owned();
        assert!(add.iter().any(|a| a.contains(&open)));
        // Sin `default` no se cambia la acción por defecto de carpetas ni discos.
        let plain = register_commands("x", false);
        assert!(plain.iter().all(|a| a[1].contains(&format!("shell\\{VERB}"))));
        // Volver a Windows solo borra el valor por defecto y Win+E: las entradas "Abrir en" se quedan.
        assert!(default_off_commands().iter().all(|a| a[1] == WIN_E || (a[1].ends_with(r"\shell") && a.contains(&"/ve".to_owned()))));
        // Win+E se pone y se quita.
        assert!(add.iter().any(|a| a[1].starts_with(WIN_E)) && unregister_commands().iter().any(|a| a[1] == WIN_E));
    }
}
