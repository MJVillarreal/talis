//! Configuración del usuario: `%APPDATA%\Explorador\config.toml`.
//!
//! Todo lo configurable vive aquí y lo que falta en el archivo toma su valor por defecto, que es
//! el comportamiento de serie. La lógica (qué entradas lleva un menú, qué atajo dispara qué,
//! cómo se rellenan los comandos) no depende de la interfaz y se prueba sola.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub fn file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join(r"Explorador\config.toml")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// El de Windows.
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Animations {
    /// El ajuste "Mostrar animaciones" de Windows.
    #[default]
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    List,
    Grid,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct General {
    pub theme: Theme,
    pub animations: Animations,
    /// Tamaño de los iconos en la vista de iconos (48 a 192).
    pub icon_size: f32,
    pub show_hidden: bool,
    /// Tiempo máximo entre dos clics para que cuenten como doble clic.
    pub double_click_ms: u64,
    pub default_view: View,
    /// Recorre los discos fijos en segundo plano para buscar al instante en todo el equipo.
    pub search_index: bool,
}

impl Default for General {
    fn default() -> Self {
        General { theme: Theme::Auto, animations: Animations::Auto, icon_size: 64.0, show_hidden: false, double_click_ms: 500, default_view: View::List, search_index: true }
    }
}

/// Sobre qué tipo de elemento se ofrece un comando.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    #[default]
    Any,
    File,
    Folder,
}

/// Un comando propio: un programa con argumentos que puede llevar la selección.
///
/// En los argumentos: `{path}` (el primer elemento elegido), `{paths}` (todos, como argumentos
/// separados), `{name}`, `{stem}` (nombre sin extensión), `{ext}`, `{parent}` (carpeta del
/// elemento) y `{dir}` (la carpeta que se está viendo). También se expanden `%VARIABLES%` de Windows.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Command {
    /// Identificador estable: lo usan los menús, los atajos y la barra (`cmd:<id>`).
    pub id: String,
    pub name: String,
    /// Nombre de un icono de Lucide ("terminal", "code", "git-branch"...).
    pub icon: String,
    /// Programa (en el PATH o con ruta completa).
    pub run: String,
    pub args: Vec<String>,
    pub applies_to: Target,
    /// Solo para estas extensiones (sin punto). Vacío: todas.
    pub extensions: Vec<String>,
    /// Muestra la ventana del programa. Desactivado, una consola no llega a verse.
    pub show_window: bool,
}

impl Default for Command {
    fn default() -> Self {
        Command { id: String::new(), name: String::new(), icon: "terminal".into(), run: String::new(), args: Vec::new(), applies_to: Target::Any, extensions: Vec::new(), show_window: true }
    }
}

/// Entrada de un menú: el nombre de una de serie, `cmd:<id>` para un comando, `group:<id>` para un
/// desplegable propio, `windows` para las órdenes de Windows, o `-` para un separador.
pub const SEPARATOR: &str = "-";
pub const WINDOWS: &str = "windows";
/// El desplegable "Nuevo" de Windows (documentos, accesos directos...), solo en el menú del hueco.
pub const NEW: &str = "new";

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MenuConfig {
    /// Menú de un archivo o carpeta.
    pub items: Vec<String>,
    /// Menú del hueco vacío de la lista.
    pub background: Vec<String>,
    /// Entradas (de menú o de barra) que se pintan como destructivas, en rojo: el nombre de serie,
    /// `cmd:<id>` o `group:<id>`.
    pub destructive: Vec<String>,
    /// Versión de las listas de serie con las que se guardó este archivo: permite añadir entradas nuevas
    /// a quien conserva la lista de serie anterior sin volver a ponerlas a quien las quitó a propósito.
    #[serde(default = "no_revision")]
    pub revision: u32,
}

/// Las listas de serie actuales. 2: el menú del hueco lleva "Nuevo". 3: y ya no "Nueva carpeta", que
/// ese desplegable trae como "Carpeta".
const MENU_REVISION: u32 = 3;

fn no_revision() -> u32 {
    0
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

impl Default for MenuConfig {
    fn default() -> Self {
        MenuConfig {
            items: strings(&[
                "open", "open_in_tab", "open_with", "pin", "-", "cut", "copy", "compress", "extract", "copy_path", "paste", "-", "rename",
                "delete", "-", "properties", "windows",
            ]),
            background: strings(&["new", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"]),
            destructive: strings(&["delete"]),
            revision: MENU_REVISION,
        }
    }
}

/// Un desplegable propio del menú: contiene entradas como las de un menú (y puede contener otros).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub items: Vec<String>,
}

impl Default for Group {
    fn default() -> Self {
        Group { id: String::new(), name: String::new(), icon: "folder".into(), items: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Toolbar {
    pub new_folder: bool,
    /// Botones de la cápsula: nombres de serie o `cmd:<id>`.
    pub buttons: Vec<String>,
    pub hidden_toggle: bool,
    pub view_switch: bool,
}

impl Default for Toolbar {
    fn default() -> Self {
        Toolbar { new_folder: true, buttons: strings(&["cut", "copy", "paste", "rename", "delete"]), hidden_toggle: true, view_switch: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub menu: MenuConfig,
    pub toolbar: Toolbar,
    /// Atajos que cambian los de serie: `copy = "ctrl+c"`. Varios separados por coma; vacío lo quita.
    pub shortcuts: BTreeMap<String, String>,
    /// Atajos de los comandos propios, por su `id`.
    pub command_shortcuts: BTreeMap<String, String>,
    #[serde(rename = "command")]
    pub commands: Vec<Command>,
    #[serde(rename = "group")]
    pub groups: Vec<Group>,
}

/// Las acciones de serie que pueden ir en un menú o en la barra, o tener atajo.
pub const BUILTINS: [&str; 33] = [
    "open", "open_in_tab", "open_with", "pin", "unpin", "cut", "copy", "paste", "compress", "extract", "copy_path", "rename", "delete",
    "properties", "new_folder", "undo", "select_all", "reload", "pin_here", "folder_properties", "back", "forward", "up", "edit_address",
    "new_tab", "close_tab", "toggle_hidden", "toggle_view", "settings", "preview", "deep_search", "search_everywhere", "split_view",
];

/// Atajos de serie. Varios se separan con coma. Las flechas, Esc y escribir para saltar a un nombre
/// no se pueden cambiar.
pub const DEFAULT_SHORTCUTS: [(&str, &str); 22] = [
    ("open", "enter"),
    ("properties", "alt+enter"),
    ("cut", "ctrl+x"),
    ("copy", "ctrl+c"),
    ("paste", "ctrl+v"),
    ("rename", "f2"),
    ("delete", "delete"),
    ("new_folder", "ctrl+shift+n"),
    ("undo", "ctrl+z"),
    ("select_all", "ctrl+a"),
    ("reload", "f5"),
    ("back", "alt+left, backspace"),
    ("forward", "alt+right"),
    ("up", "alt+up"),
    ("edit_address", "ctrl+l"),
    ("new_tab", "ctrl+t"),
    ("close_tab", "ctrl+w"),
    ("settings", "ctrl+,"),
    ("toggle_hidden", "ctrl+h"),
    ("copy_path", "ctrl+shift+c"),
    ("search_everywhere", "ctrl+shift+f"),
    ("split_view", "ctrl+shift+s"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String,
}

impl Shortcut {
    /// "Ctrl+Shift+N" o "ctrl+shift+n": modificadores en cualquier orden y una tecla.
    pub fn parse(text: &str) -> Option<Shortcut> {
        let mut shortcut = Shortcut { ctrl: false, shift: false, alt: false, key: String::new() };
        for part in text.split('+').map(|p| p.trim().to_lowercase()) {
            match part.as_str() {
                "" if text.trim().ends_with('+') && shortcut.key.is_empty() => shortcut.key = "+".into(),
                "" => {}
                "ctrl" | "control" => shortcut.ctrl = true,
                "shift" | "mayus" => shortcut.shift = true,
                "alt" => shortcut.alt = true,
                "intro" | "return" => shortcut.key = "enter".into(),
                "supr" | "del" => shortcut.key = "delete".into(),
                "esc" => shortcut.key = "escape".into(),
                "espacio" => shortcut.key = "space".into(),
                other if shortcut.key.is_empty() => shortcut.key = other.to_owned(),
                // Dos teclas que no son modificadores: no es un atajo.
                _ => return None,
            }
        }
        (!shortcut.key.is_empty()).then_some(shortcut)
    }

    /// "ctrl+shift+n" -> "Ctrl+Shift+N", para mostrar.
    pub fn label(&self) -> String {
        let key = match self.key.as_str() {
            "enter" => "Intro".to_owned(),
            "delete" => "Supr".to_owned(),
            "backspace" => "Retroceso".to_owned(),
            "escape" => "Esc".to_owned(),
            "space" => "Espacio".to_owned(),
            "left" => "←".to_owned(),
            "right" => "→".to_owned(),
            "up" => "↑".to_owned(),
            "down" => "↓".to_owned(),
            k => k.to_uppercase(),
        };
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_owned());
        }
        if self.shift {
            parts.push("Mayús".to_owned());
        }
        if self.alt {
            parts.push("Alt".to_owned());
        }
        parts.push(key);
        parts.join("+")
    }

    pub fn matches(&self, key: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        self.key == key && self.ctrl == ctrl && self.shift == shift && self.alt == alt
    }
}

/// Varios atajos de una misma acción: "alt+left, backspace". Se separan con coma y espacio, porque
/// la coma también puede ser la tecla ("ctrl+,").
fn parse_many(text: &str) -> Vec<Shortcut> {
    text.split(", ").filter_map(Shortcut::parse).collect()
}

/// Qué dispara un atajo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    Builtin(String),
    Command(String),
}

/// Lo que hace falta saber de un elemento para decidir si se le ofrece algo.
#[derive(Clone, Debug, Default)]
pub struct Subject {
    pub is_dir: bool,
    pub extension: String,
    pub is_archive: bool,
    pub pinned: bool,
}

/// Una entrada de menú ya resuelta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    Separator,
    Builtin(String),
    Command(String),
    Windows,
    /// El "Nuevo" de Windows.
    New,
    /// Un desplegable propio con sus entradas ya resueltas.
    Group { id: String, name: String, icon: String, items: Vec<Slot> },
}

impl Config {
    /// Lee el archivo. Si no existe, sale la configuración de serie; si está mal escrito, también,
    /// con el motivo para avisar al usuario.
    pub fn load(path: &Path) -> (Config, Option<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(mut config) => {
                    config.sanitize();
                    (config, None)
                }
                Err(e) => (Config::default(), Some(format!("config.toml no es válido, se usa la configuración de serie:\n{e}"))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), None),
            Err(e) => (Config::default(), Some(format!("No se pudo leer config.toml: {e}"))),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Se escribe a un archivo vecino y se renombra: un corte a medias no deja el archivo roto.
        let temp = path.with_extension("toml.tmp");
        std::fs::write(&temp, format!("# Configuración de Explorador. Se puede editar a mano; se recarga sola.\n\n{text}"))?;
        std::fs::rename(temp, path)
    }

    /// Deja valores seguros: rangos razonables y comandos con identificador único.
    pub fn sanitize(&mut self) {
        // Archivos con el menú del hueco de serie de una versión anterior: se pone el actual. Una lista
        // que el usuario personalizó no se toca, y tras guardar con la revisión nueva no se vuelve a tocar.
        let past: [Vec<String>; 2] = [
            strings(&["new_folder", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"]),
            strings(&["new_folder", "new", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"]),
        ];
        if self.menu.revision < MENU_REVISION && past.contains(&self.menu.background) {
            self.menu.background = MenuConfig::default().background;
        }
        self.menu.revision = MENU_REVISION;
        self.general.icon_size = self.general.icon_size.clamp(48.0, 192.0);
        self.general.double_click_ms = self.general.double_click_ms.clamp(150, 2000);
        let mut seen = std::collections::HashSet::new();
        self.commands.retain(|c| !c.id.trim().is_empty() && !c.run.trim().is_empty() && seen.insert(c.id.clone()));
        let mut seen = std::collections::HashSet::new();
        self.groups.retain(|g| !g.id.trim().is_empty() && seen.insert(g.id.clone()));
        for command in &mut self.commands {
            command.extensions = command.extensions.iter().map(|e| e.trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect();
        }
    }

    pub fn command(&self, id: &str) -> Option<&Command> {
        self.commands.iter().find(|c| c.id == id)
    }

    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// ¿Se pinta esta entrada (de serie, `cmd:` o `group:`) como destructiva?
    pub fn is_destructive(&self, id: &str) -> bool {
        self.menu.destructive.iter().any(|d| d == id)
    }

    /// Los atajos de una acción de serie, con los cambios del usuario por encima de los de serie.
    pub fn shortcuts_of(&self, builtin: &str) -> Vec<Shortcut> {
        let text = self.shortcuts.get(builtin).map(String::as_str).or_else(|| DEFAULT_SHORTCUTS.iter().find(|d| d.0 == builtin).map(|d| d.1));
        text.map(parse_many).unwrap_or_default()
    }

    pub fn command_shortcuts_of(&self, id: &str) -> Vec<Shortcut> {
        self.command_shortcuts.get(id).map(|t| parse_many(t)).unwrap_or_default()
    }

    /// El texto del primer atajo, para el menú ("Ctrl+C"); vacío si no tiene.
    pub fn shortcut_label(&self, builtin: &str) -> String {
        self.shortcuts_of(builtin).first().map(Shortcut::label).unwrap_or_default()
    }

    /// Qué dispara esta pulsación. Gana el comando propio si choca con uno de serie.
    pub fn binding_for(&self, key: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Binding> {
        for command in &self.commands {
            if self.command_shortcuts_of(&command.id).iter().any(|s| s.matches(key, ctrl, shift, alt)) {
                return Some(Binding::Command(command.id.clone()));
            }
        }
        BUILTINS.iter().find(|b| self.shortcuts_of(b).iter().any(|s| s.matches(key, ctrl, shift, alt))).map(|b| Binding::Builtin((*b).to_owned()))
    }

    /// Dos acciones con el mismo atajo (para avisar en la pantalla de configuración).
    pub fn conflicts(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, Shortcut)> = Vec::new();
        for b in BUILTINS {
            all.extend(self.shortcuts_of(b).into_iter().map(|s| (b.to_owned(), s)));
        }
        for c in &self.commands {
            all.extend(self.command_shortcuts_of(&c.id).into_iter().map(|s| (format!("cmd:{}", c.id), s)));
        }
        let mut out = Vec::new();
        for (i, (a, sa)) in all.iter().enumerate() {
            for (b, sb) in &all[i + 1..] {
                if sa == sb && a != b {
                    out.push((a.clone(), b.clone()));
                }
            }
        }
        out
    }

    /// ¿Se ofrece este comando para este elemento?
    pub fn offers(&self, command: &Command, subject: Option<&Subject>) -> bool {
        let Some(s) = subject else {
            // En el hueco de la lista no hay elemento: solo valen los que sirven para cualquier cosa o carpetas.
            return command.applies_to != Target::File && command.extensions.is_empty();
        };
        let kind_ok = match command.applies_to {
            Target::Any => true,
            Target::File => !s.is_dir,
            Target::Folder => s.is_dir,
        };
        kind_ok && (command.extensions.is_empty() || command.extensions.iter().any(|e| e.eq_ignore_ascii_case(&s.extension)))
    }

    /// Las entradas del menú de un elemento (`Some`) o del hueco de la lista (`None`), sin separadores
    /// de más y sin lo que no corresponde a ese elemento. Los desplegables vacíos se omiten.
    pub fn menu_for(&self, subject: Option<&Subject>) -> Vec<Slot> {
        let list = if subject.is_some() { &self.menu.items } else { &self.menu.background };
        self.resolve(list, subject, &mut Vec::new())
    }

    /// `open` lleva los desplegables que se están abriendo: uno que ya está dentro de sí mismo se corta.
    fn resolve(&self, list: &[String], subject: Option<&Subject>, open: &mut Vec<String>) -> Vec<Slot> {
        let mut out: Vec<Slot> = Vec::new();
        for id in list {
            let slot = match id.as_str() {
                SEPARATOR => Slot::Separator,
                WINDOWS if subject.is_some() => Slot::Windows,
                WINDOWS => continue,
                NEW if subject.is_none() => Slot::New,
                NEW => continue,
                other => {
                    if let Some(group) = other.strip_prefix("group:") {
                        let Some(group) = self.group(group).filter(|g| open.len() < MAX_DEPTH && !open.contains(&g.id)) else { continue };
                        open.push(group.id.clone());
                        let items = self.resolve(&group.items, subject, open);
                        open.pop();
                        if items.is_empty() {
                            continue;
                        }
                        Slot::Group { id: group.id.clone(), name: group.name.clone(), icon: group.icon.clone(), items }
                    } else if let Some(command) = other.strip_prefix("cmd:") {
                        match self.command(command).filter(|c| self.offers(c, subject)) {
                            Some(c) => Slot::Command(c.id.clone()),
                            None => continue,
                        }
                    } else if applies_builtin(other, subject) {
                        Slot::Builtin(other.to_owned())
                    } else {
                        continue;
                    }
                }
            };
            if matches!(slot, Slot::Separator) && matches!(out.last(), None | Some(Slot::Separator)) {
                continue;
            }
            out.push(slot);
        }
        while matches!(out.last(), Some(Slot::Separator)) {
            out.pop();
        }
        out
    }
}

/// Niveles máximos de desplegables dentro de desplegables.
pub const MAX_DEPTH: usize = 4;

/// ¿Tiene sentido esta acción de serie para este elemento?
fn applies_builtin(id: &str, subject: Option<&Subject>) -> bool {
    match (id, subject) {
        ("open_in_tab" | "pin" | "unpin", Some(s)) if !s.is_dir => false,
        ("pin", Some(s)) => !s.pinned,
        ("unpin", Some(s)) => s.pinned,
        ("open_with", Some(s)) => !s.is_dir,
        ("extract", Some(s)) => s.is_archive,
        // Solo valen en el menú del elemento, o solo en el del hueco.
        ("open" | "open_in_tab" | "open_with" | "pin" | "unpin" | "extract" | "copy_path" | "rename" | "delete" | "properties", None) => false,
        ("pin_here" | "folder_properties" | "new_folder" | "undo" | "select_all" | "reload", Some(_)) => false,
        _ => true,
    }
}

/// "a b \"c d\"" -> ["a", "b", "c d"]: separa por espacios respetando las comillas dobles.
pub fn split_args(text: &str) -> Vec<String> {
    let (mut out, mut current, mut quoted, mut started) = (Vec::new(), String::new(), false, false);
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// Lo contrario de `split_args`: pone comillas a lo que tiene espacios.
pub fn join_args(args: &[String]) -> String {
    args.iter().map(|a| if a.is_empty() || a.contains(char::is_whitespace) { format!("\"{a}\"") } else { a.clone() }).collect::<Vec<_>>().join(" ")
}

/// Un comando ya listo para lanzar: programa y argumentos con la selección puesta.
#[derive(Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub show_window: bool,
}

/// Sustituye `%VARIABLES%` de Windows. Una que no existe se deja tal cual.
fn expand_env(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match std::env::var(&after[..end]) {
                Ok(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Rellena el comando con la selección. Sin selección, `{path}` es la carpeta que se está viendo.
pub fn expand(command: &Command, selected: &[PathBuf], dir: &Path) -> Launch {
    let subject = selected.first().map_or(dir, PathBuf::as_path);
    let text = |p: &Path| p.display().to_string();
    let name = subject.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = subject.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = subject.extension().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let parent = subject.parent().map(text).unwrap_or_default();
    let mut args = Vec::new();
    for arg in &command.args {
        if arg == "{paths}" {
            if selected.is_empty() {
                args.push(text(dir));
            } else {
                args.extend(selected.iter().map(|p| text(p)));
            }
            continue;
        }
        let filled = arg
            .replace("{path}", &text(subject))
            .replace("{name}", &name)
            .replace("{stem}", &stem)
            .replace("{ext}", &ext)
            .replace("{parent}", &parent)
            .replace("{dir}", &text(dir));
        args.push(expand_env(&filled));
    }
    Launch { program: expand_env(&command.run), args, dir: dir.to_owned(), show_window: command.show_window }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(id: &str, target: Target, extensions: &[&str]) -> Command {
        Command { id: id.into(), name: id.into(), run: "x.exe".into(), applies_to: target, extensions: strings(extensions), ..Command::default() }
    }

    #[test]
    fn la_configuracion_de_serie_es_la_de_antes() {
        let config = Config::default();
        let file = Subject { is_dir: false, extension: "txt".into(), ..Subject::default() };
        let menu = config.menu_for(Some(&file));
        assert_eq!(menu.first(), Some(&Slot::Builtin("open".into())));
        assert!(menu.contains(&Slot::Builtin("open_with".into())) && !menu.contains(&Slot::Builtin("open_in_tab".into())));
        assert_eq!(menu.last(), Some(&Slot::Windows));
        assert_eq!(config.shortcut_label("copy"), "Ctrl+C");
        assert_eq!(config.shortcut_label("delete"), "Supr");
        // Tras escribir a mano `back`, "backspace" también sigue siendo "atrás".
        assert!(config.binding_for("backspace", false, false, false) == Some(Binding::Builtin("back".into())));
        assert!(config.conflicts().is_empty(), "{:?}", config.conflicts());
        // La coma es a la vez separador de varios atajos y una tecla: "ctrl+," ha de seguir siendo uno.
        assert_eq!(config.binding_for(",", true, false, false), Some(Binding::Builtin("settings".into())));
        assert_eq!(config.shortcuts_of("back").len(), 2);
    }

    #[test]
    fn el_menu_depende_del_elemento() {
        let config = Config::default();
        let folder = Subject { is_dir: true, pinned: false, ..Subject::default() };
        let pinned = Subject { is_dir: true, pinned: true, ..Subject::default() };
        let zip = Subject { is_archive: true, extension: "zip".into(), ..Subject::default() };
        assert!(config.menu_for(Some(&folder)).contains(&Slot::Builtin("open_in_tab".into())));
        assert!(config.menu_for(Some(&folder)).contains(&Slot::Builtin("pin".into())));
        assert!(!config.menu_for(Some(&pinned)).contains(&Slot::Builtin("pin".into())));
        assert!(config.menu_for(Some(&zip)).contains(&Slot::Builtin("extract".into())));
        assert!(!config.menu_for(Some(&folder)).contains(&Slot::Builtin("extract".into())));
        // El hueco tiene su propio menú, sin lo de un elemento ni las órdenes de Windows.
        let background = config.menu_for(None);
        // "Nueva carpeta" ya no está: el "Nuevo ▸" de Windows trae "Carpeta", y es lo primero del menú.
        assert!(!background.contains(&Slot::Builtin("new_folder".into())) && !background.contains(&Slot::Windows));
        assert_eq!(background.first(), Some(&Slot::New));
        // "Nuevo" de Windows: solo en el hueco, nunca en el menú de un elemento.
        assert!(background.contains(&Slot::New) && !config.menu_for(Some(&folder)).contains(&Slot::New));
        assert!(!background.contains(&Slot::Builtin("delete".into())));
    }

    #[test]
    fn los_comandos_se_ofrecen_segun_tipo_y_extension() {
        let mut config = Config::default();
        config.commands = vec![cmd("term", Target::Folder, &[]), cmd("edit", Target::File, &["rs", "toml"]), cmd("any", Target::Any, &[])];
        config.menu.items = strings(&["cmd:term", "cmd:edit", "-", "cmd:any", "cmd:no_existe"]);
        let folder = Subject { is_dir: true, ..Subject::default() };
        let rust = Subject { extension: "RS".into(), ..Subject::default() };
        let text = Subject { extension: "txt".into(), ..Subject::default() };
        assert_eq!(config.menu_for(Some(&folder)), vec![Slot::Command("term".into()), Slot::Separator, Slot::Command("any".into())]);
        assert_eq!(config.menu_for(Some(&rust)), vec![Slot::Command("edit".into()), Slot::Separator, Slot::Command("any".into())]);
        assert_eq!(config.menu_for(Some(&text)), vec![Slot::Command("any".into())]);
    }

    #[test]
    fn los_desplegables_se_resuelven_anidados_y_sin_vacios() {
        let mut config = Config::default();
        config.commands = vec![cmd("term", Target::Folder, &[]), cmd("edit", Target::File, &[])];
        config.groups = vec![
            Group { id: "git".into(), name: "Git".into(), items: strings(&["cmd:term", "-", "group:mas"]), ..Group::default() },
            Group { id: "mas".into(), name: "Más".into(), items: strings(&["copy"]), ..Group::default() },
            Group { id: "vacio".into(), name: "Vacío".into(), items: strings(&["cmd:edit"]), ..Group::default() },
            Group { id: "bucle".into(), name: "Bucle".into(), items: strings(&["group:bucle", "delete"]), ..Group::default() },
        ];
        config.menu.items = strings(&["group:git", "group:vacio", "group:no_existe", "-", "group:bucle"]);
        let folder = Subject { is_dir: true, ..Subject::default() };
        let menu = config.menu_for(Some(&folder));
        let Slot::Group { name, items, .. } = &menu[0] else { panic!("{menu:?}") };
        assert_eq!(name, "Git");
        assert!(matches!(&items[0], Slot::Command(c) if c == "term") && matches!(&items[2], Slot::Group { name, .. } if name == "Más"));
        // "vacio" solo tiene un comando de archivos y esto es una carpeta: no se ofrece. "bucle" se contiene a sí mismo: solo queda "delete".
        assert_eq!(menu.len(), 3, "{menu:?}");
        assert!(matches!(&menu[2], Slot::Group { items, .. } if items == &vec![Slot::Builtin("delete".into())]));
        // Para un archivo, "Git" pierde el comando de carpetas (queda su subgrupo) y "vacio" ya sí se ofrece.
        let file = Subject::default();
        let menu = config.menu_for(Some(&file));
        assert!(matches!(&menu[0], Slot::Group { id, items, .. } if id == "git" && matches!(&items[..], [Slot::Group { id, .. }] if id == "mas")));
        assert!(matches!(&menu[1], Slot::Group { id, .. } if id == "vacio"));
    }

    #[test]
    fn el_menu_del_hueco_antiguo_recibe_nuevo_una_sola_vez() {
        let old = r#"[menu]
background = ["new_folder", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"]
"#;
        let mut config: Config = toml::from_str(old).unwrap();
        config.sanitize();
        assert_eq!(config.menu.background, MenuConfig::default().background);
        assert!(config.menu.background.first().is_some_and(|e| e == NEW) && !config.menu.background.iter().any(|e| e == "new_folder"));
        // Lo mismo para la lista de serie de la versión intermedia (con "Nuevo" detrás de "Nueva carpeta").
        let middle = "[menu]\nrevision = 2\nbackground = [\"new_folder\", \"new\", \"paste\", \"undo\", \"select_all\", \"reload\", \"pin_here\", \"folder_properties\"]\n";
        let mut intermediate: Config = toml::from_str(middle).unwrap();
        intermediate.sanitize();
        assert_eq!(intermediate.menu.background, MenuConfig::default().background);
        // Si el usuario la quita después, ya con la revisión nueva guardada, no vuelve.
        config.menu.background.retain(|e| e != NEW);
        let text = toml::to_string_pretty(&config).unwrap();
        let mut again: Config = toml::from_str(&text).unwrap();
        again.sanitize();
        assert!(!again.menu.background.iter().any(|e| e == NEW));
        // Una lista personalizada de un archivo antiguo no se toca.
        let mut custom: Config = toml::from_str("[menu]
background = [\"paste\"]
").unwrap();
        custom.sanitize();
        assert_eq!(custom.menu.background, ["paste"]);
    }

    #[test]
    fn lo_destructivo_se_configura() {
        let mut config = Config::default();
        assert!(config.is_destructive("delete") && !config.is_destructive("copy"));
        config.menu.destructive = strings(&["cmd:borrar", "group:peligro"]);
        assert!(!config.is_destructive("delete") && config.is_destructive("group:peligro"));
        // Ida y vuelta por el archivo, con desplegables.
        config.groups = vec![Group { id: "peligro".into(), name: "Peligro".into(), items: strings(&["delete"]), ..Group::default() }];
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
        // Un archivo antiguo, sin `destructive` ni grupos, sigue valiendo y marca Eliminar.
        let old: Config = toml::from_str("[menu]\nitems = [\"delete\"]\n").unwrap();
        assert!(old.is_destructive("delete") && old.groups.is_empty());
    }

    #[test]
    fn los_atajos_se_cambian_y_se_detectan_choques() {
        let mut config = Config::default();
        config.shortcuts.insert("copy".into(), "ctrl+alt+k".into());
        config.shortcuts.insert("cut".into(), String::new());
        config.commands = vec![cmd("term", Target::Folder, &[])];
        config.command_shortcuts.insert("term".into(), "Ctrl+Shift+T".into());
        assert_eq!(config.binding_for("k", true, false, true), Some(Binding::Builtin("copy".into())));
        assert_eq!(config.binding_for("c", true, false, false), None);
        assert_eq!(config.binding_for("x", true, false, false), None);
        assert_eq!(config.binding_for("t", true, true, false), Some(Binding::Command("term".into())));
        assert!(config.conflicts().is_empty());
        config.command_shortcuts.insert("term".into(), "ctrl+v".into());
        assert_eq!(config.conflicts(), vec![("paste".to_owned(), "cmd:term".to_owned())]);
        // El comando gana al de serie.
        assert_eq!(config.binding_for("v", true, false, false), Some(Binding::Command("term".into())));
    }

    #[test]
    fn separa_y_une_argumentos() {
        assert_eq!(split_args(r#"/c copy "{path}" {dir}\x.txt"#), ["/c", "copy", "{path}", r"{dir}\x.txt"]);
        assert_eq!(split_args("  a   b  "), ["a", "b"]);
        assert_eq!(split_args(r#"a "" b"#), ["a", "", "b"]);
        assert_eq!(split_args(""), Vec::<String>::new());
        let args = split_args(r#"-d "C:\mi carpeta" x"#);
        assert_eq!(split_args(&join_args(&args)), args);
        assert_eq!(join_args(&["a b".to_owned(), "c".to_owned()]), r#""a b" c"#);
    }

    #[test]
    fn interpreta_atajos() {
        assert_eq!(Shortcut::parse("Ctrl+Shift+N"), Some(Shortcut { ctrl: true, shift: true, alt: false, key: "n".into() }));
        assert_eq!(Shortcut::parse("alt + Intro").map(|s| s.key), Some("enter".into()));
        assert_eq!(Shortcut::parse("ctrl+,").map(|s| s.key), Some(",".into()));
        assert_eq!(Shortcut::parse("ctrl++").map(|s| s.key), Some("+".into()));
        assert_eq!(Shortcut::parse("ctrl+a+b"), None);
        assert_eq!(Shortcut::parse("ctrl"), None);
        assert_eq!(Shortcut::parse("ctrl+shift+n").unwrap().label(), "Ctrl+Mayús+N");
        assert_eq!(Shortcut::parse("ctrl+,").unwrap().label(), "Ctrl+,");
    }

    #[test]
    fn rellena_los_comandos_con_la_seleccion() {
        let command = Command { id: "t".into(), run: "%COMSPEC%".into(), args: strings(&["/c", "echo", "{name}|{stem}|{ext}|{parent}|{dir}", "{paths}"]), ..Command::default() };
        let picked = vec![PathBuf::from(r"C:\x\foto.png"), PathBuf::from(r"C:\x\otra.jpg")];
        let launch = expand(&command, &picked, Path::new(r"C:\x"));
        assert_ne!(launch.program, "%COMSPEC%");
        assert_eq!(launch.args[2], r"foto.png|foto|png|C:\x|C:\x");
        assert_eq!(&launch.args[3..], [r"C:\x\foto.png", r"C:\x\otra.jpg"]);
        // Sin selección, la carpeta que se ve hace de elemento.
        let launch = expand(&Command { args: strings(&["{path}", "{paths}"]), ..command.clone() }, &[], Path::new(r"D:\carpeta"));
        assert_eq!(launch.args, [r"D:\carpeta", r"D:\carpeta"]);
        // Los argumentos van separados: un nombre con espacios o símbolos no se parte ni se interpreta.
        let weird = vec![PathBuf::from(r"C:\x\a b & c.txt")];
        assert_eq!(expand(&Command { args: strings(&["{path}"]), ..command }, &weird, Path::new(r"C:\x")).args, [r"C:\x\a b & c.txt"]);
        assert_eq!(expand_env("%NO_EXISTE_JAMAS% 100%"), "%NO_EXISTE_JAMAS% 100%");
    }

    #[test]
    fn guarda_y_lee_y_tolera_errores() {
        let root = std::env::temp_dir().join(format!("explorador-config-{}", std::process::id()));
        let path = root.join("config.toml");
        let mut config = Config::default();
        config.general.theme = Theme::Dark;
        config.commands = vec![cmd("term", Target::Folder, &["rs"])];
        config.shortcuts.insert("copy".into(), "ctrl+shift+c".into());
        config.save(&path).unwrap();
        let (loaded, error) = Config::load(&path);
        assert_eq!(error, None);
        assert_eq!(loaded, config);
        // Un archivo roto no impide arrancar: vuelve a la configuración de serie y lo dice.
        std::fs::write(&path, "[general\ntheme = ").unwrap();
        let (loaded, error) = Config::load(&path);
        assert_eq!(loaded, Config::default());
        assert!(error.is_some());
        // Valores fuera de rango o comandos sin programa se corrigen.
        std::fs::write(&path, "[general]\nicon_size = 9999\ndouble_click_ms = 1\n[[command]]\nid = \"a\"\n[[command]]\nid = \"b\"\nrun = \"x\"\n[[command]]\nid = \"b\"\nrun = \"y\"\n").unwrap();
        let (loaded, error) = Config::load(&path);
        assert_eq!(error, None);
        assert_eq!((loaded.general.icon_size, loaded.general.double_click_ms), (192.0, 150));
        assert_eq!(loaded.commands.len(), 1);
        assert_eq!(loaded.commands[0].run, "x");
        // Falta el archivo: configuración de serie, sin error.
        assert_eq!(Config::load(&root.join("no_hay.toml")), (Config::default(), None));
        let _ = std::fs::remove_dir_all(&root);
    }
}
