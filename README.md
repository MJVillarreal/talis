# Explorador

Explorador de archivos para Windows escrito en Rust, pensado como reemplazo del Explorador de
Windows. El objetivo es que abra mucho más rápido y gaste menos memoria, con una estética cuidada y
animaciones fluidas.

La interfaz está hecha con [GPUI](https://crates.io/crates/gpui), que dibuja en la GPU con
Direct3D 11.

## Estado

El paso de egui a GPUI es reciente:

- La pantalla principal se ve como antes y los tests pasan (`cargo test --release`).
- **Sin probar todavía en GPUI:** menú contextual, diálogos, vista previa, reproductor, vista de
  iconos, arrastrar y soltar y los atajos de teclado.
- **Sin medir todavía** el tiempo de apertura ni la memoria de la aplicación completa en GPUI.

La versión anterior, sobre egui, es el primer commit del historial.

## Funciones

### Navegación
- Pestañas (se cierran con la rueda), historial atrás y adelante, subir de nivel.
- Ruta por tramos que se puede escribir a mano.
- Panel lateral con favoritos y unidades, cada disco con su nombre y una barra de espacio usado.
- Arrastrando desde el hueco de la lista (o desde la fecha, el tipo o el tamaño) se seleccionan varias cosas
  con un recuadro; con `Ctrl` se suman a lo ya seleccionado.
- Una sola barra arriba; los botones sobre archivos salen abajo a la derecha al seleccionar.
- Las imágenes se ven en miniatura y los programas y accesos directos, con su icono.
- Lista de detalles con columnas ordenables y de ancho ajustable, o vista de iconos con miniaturas.
  `Ctrl` + rueda cambia el tamaño de los iconos.
- Filtro mientras se escribe en el buscador; con `Intro` busca también en subcarpetas
  (hasta 5.000 resultados).
- Al escribir en la lista se salta al nombre que empieza así.
- La carpeta se actualiza sola cuando cambia.

### Archivos
- Copiar, cortar y pegar, compatible con el portapapeles del Explorador de Windows.
- Copia en segundo plano con progreso y cancelación. No se puede cerrar la ventana a media copia.
- Ante nombres repetidos se elige: reemplazar, conservar ambos u omitir. Nada se sobrescribe sin
  preguntar, y lo reemplazado va a la papelera.
- Eliminar manda a la papelera. En discos sin papelera (USB o red) puede borrarse para siempre.
- **Papelera** en el panel lateral: ver, restaurar, eliminar para siempre y vaciar.
- `Ctrl+Z` deshace movimientos y cambios de nombre.
- Cambiar varios nombres a la vez con `{n}` (número) y `{nombre}` (nombre actual).
- Arrastrar y soltar dentro del explorador (`Ctrl` copia en vez de mover). Al esperar sobre una
  carpeta, se abre. También se puede soltar desde otros programas; todavía no hacia ellos.
- ZIP, RAR y 7z se abren como carpetas de solo lectura.

### Convertir imágenes
Con clic derecho sobre una o varias imágenes, **Convertir a** JPEG, PNG o WebP (sin pérdida). La copia queda al
lado, sin pisar nada.

### Etiquetas
Clic derecho → **Etiqueta** pone un punto de color. Las que estén en uso salen en el panel lateral; al pulsar una
se ve todo lo que la lleva. Se guardan en `%APPDATA%\\Explorador\\etiquetas.txt`; lo que se mueva fuera del
explorador la pierde.

### Git
Dentro de un repositorio, cada archivo o carpeta con cambios lleva su marca (Nuevo, Modificado, Preparado o
Conflicto). Usa el `git` instalado.

### Búsqueda en todo el equipo
- El selector **Aquí / Equipo** de la caja de búsqueda (o `Ctrl+Mayús+F`) busca en todos los discos fijos
  mientras escribes, con un índice de nombres en memoria. Se guarda en
  `%LOCALAPPDATA%\Explorador\indice.bin`, así la vez siguiente responde al momento. Se arma recién en la primera búsqueda en todo el
  equipo (unos 10 s, unos 75 MB por millón y medio de archivos), así que abrir el explorador no cuesta nada.
  Se refresca cada 15 minutos; lo creado o renombrado entre medias sale al momento.
- Varias palabras: todas deben aparecer en el nombre, sin distinguir mayúsculas. Una palabra con `\` se
  busca en la ruta (`program files\micro`).
- Se puede desactivar en Configuración. No necesita permisos de administrador.

### Lanzador (`Win+Alt+Espacio`)
- Una barra flotante para buscar y abrir programas, también los de la Microsoft Store. Flechas para
  elegir, `Intro` para abrir, `Esc` o clic fuera para cerrar.
- Con `→` pasa a **Archivos** (todo el equipo) y con `←` vuelve. El índice de archivos se arma la primera vez
  que se pide y se queda; lo que se crea después sale al momento.
- Lo instala `--instalar`: queda en segundo plano y arranca con la sesión (`--lanzador`).

### Vista dividida (`Ctrl+Mayús+S`)
- Dos paneles, cada uno con su carpeta, pestañas, selección y orden. El panel con la línea de color
  es el activo: la barra de direcciones, la caja de búsqueda y los atajos actúan sobre él.
- Para pasar archivos de un panel al otro, **arrástralos** (mover; con `Ctrl`, copiar). También se
  puede soltar sobre una carpeta de la lista.
- No se recuerda al cerrar el programa, y una búsqueda de un panel se cierra al pasar al otro.

### Vista previa (`Espacio`)

| Tipo | Qué muestra |
|------|-------------|
| PNG, JPG, BMP, TIFF, ICO, SVG | La imagen |
| GIF, WebP | El primer fotograma al instante y la animación completa después (hasta 192 MB de fotogramas) |
| PDF | Todas las páginas: se dibujan según te desplazas (la que ves, las 2 siguientes y las 2 anteriores) |
| DOCX, PPTX, ODT, ODP | Solo el texto |
| XLSX, XLS, XLSM, XLSB, ODS | Todas las hojas en pestañas, como cuadrícula con desplazamiento (hasta 200.000 filas por hoja) |
| Vídeo y audio | Reproductor con pausa, línea de tiempo y silencio |
| Texto y código | Se lee por tramos de 256 KB según te desplazas (hasta 48 MB). En HTML, además, "Abrir en el navegador" |

No admite HEIC ni AVIF.

## Atajos

| Tecla | Acción |
|-------|--------|
| `Intro` / `Alt+Intro` | Abrir / propiedades |
| `Espacio` | Vista previa; en vídeo y audio, pausa |
| `Esc` | Cerrar la vista previa o el diálogo |
| `Alt+←` `Alt+→` `Alt+↑` | Atrás, adelante, subir |
| `Retroceso` | Atrás |
| `Ctrl+T` / `Ctrl+W` | Abrir / cerrar pestaña |
| `Ctrl+L` | Escribir la ruta |
| `Ctrl+Shift+N` | Carpeta nueva |
| `Ctrl+C` `Ctrl+X` `Ctrl+V` | Copiar, cortar, pegar |
| `Ctrl+A` / `Ctrl+Z` | Seleccionar todo / deshacer |
| `F2` / `F5` / `Supr` | Cambiar nombre / actualizar / eliminar |

## Compilar

Se desarrolla en Windows 10 con Rust 1.100 (toolchain `x86_64-pc-windows-gnu`). No hace falta
Visual Studio ni el SDK de Windows.

1. Instalar Rust con [rustup](https://rustup.rs) y el toolchain GNU.
2. Descomprimir [w64devkit](https://github.com/skeeto/w64devkit) en `%USERPROFILE%\w64devkit` y
   añadir su `bin` al `PATH` (aporta `gcc`, `dlltool`, `windres` y `ar`).
3. Ajustar las dos rutas absolutas de `.cargo/config.toml` (`dlltool` y `windres`) al usuario.
4. Para vídeo y audio, poner `mpv.exe` en `mpv\mpv.exe`, en la raíz del proyecto o junto al
   ejecutable. No va en el repositorio (118 MB); se usa la compilación de
   [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake/releases).
5. `cargo build --release` (queda en `target\release\explorador.exe`).

Para abrir archivos RAR hace falta tener WinRAR instalado.

### Qué hay en `build/`

GPUI no compila tal cual con este toolchain; esta carpeta lo resuelve:

- `shaders/`: sombreadores HLSL de GPUI ya compilados. Normalmente los compila `fxc.exe`, del SDK
  de Windows. `sombreadores.py` los genera con `d3dcompiler_47.dll`, que ya trae Windows. Hay que
  volver a ejecutarlo si cambia la versión de GPUI (la orden está al principio del script).
- `lib/libgcc_eh.a`: biblioteca vacía (`ar rcs libgcc_eh.a`). El enlazador la pide y w64devkit no
  la incluye.

## Configuración

Todo se puede cambiar desde la pantalla de Configuración (engranaje de la barra, o `Ctrl+,`) y se
guarda en `%APPDATA%\Explorador\config.toml`, un archivo de texto que también se puede editar a
mano: se recarga solo al guardarlo y, si está mal escrito, avisa y conserva lo anterior.

- **General:** tema, animaciones, vista inicial, archivos ocultos, tamaño de iconos y velocidad del doble clic.
- **Menú contextual:** qué entradas lleva (de serie, tus comandos y las órdenes de Windows en
  «Más opciones»), en qué orden (arrastrando) y cómo es el menú del hueco de la lista.
- **Barra de herramientas:** los botones de acción y cuáles de los demás se ven.
- **Atajos:** todos los de serie se pueden cambiar o quitar (se graban pulsando las teclas), con aviso si dos se repiten.
- **Comandos propios:** lanzan un programa con lo seleccionado. En los argumentos valen `{path}`,
  `{paths}` (todos, como argumentos separados), `{name}`, `{stem}`, `{ext}`, `{parent}`, `{dir}` y
  `%VARIABLES%` de Windows. Cada argumento va por separado, sin pasar por ninguna consola, así que
  un nombre con espacios o símbolos no se interpreta. Pueden ofrecerse solo en archivos, solo en
  carpetas o solo para ciertas extensiones, y tener atajo y botón en la barra.

```toml
[[command]]
id = "terminal"
name = "Abrir terminal aquí"
icon = "terminal"            # cualquier nombre de icono de Lucide
run = "powershell.exe"
args = ["-NoExit", "-Command", "Set-Location -LiteralPath '{dir}'"]
applies_to = "any"           # any, file o folder

[command_shortcuts]
terminal = "ctrl+shift+t"

[menu]
items = ["open", "-", "cmd:terminal", "-", "copy", "delete", "windows"]
```

## Integración con Windows

- **Una sola ventana.** Abrir el programa de nuevo (o `explorador.exe D:\fotos`) reutiliza la ventana
  que ya está abierta y abre la carpeta en una pestaña nueva. `--nueva-ventana` fuerza una aparte.
- **Instalar:** `explorador.exe --instalar` lo copia a `%LOCALAPPDATA%\Programs\Explorador`, lo añade al menú
  Inicio y lo deja por defecto. Para actualizar, repetirlo con el `.exe` nuevo. `--desinstalar` lo quita.
- **"Abrir en Explorador"** en el menú de carpetas, fondos de carpeta y discos de Windows. No se instala
  solo; se pide, y se puede quitar:
  - `explorador.exe --registrar`: añade la entrada al menú.
  - `explorador.exe --predeterminado`: además la pone como acción por defecto de carpetas y discos, y hace que `Win+E` abra este programa.
  - `explorador.exe --quitar-registro`: lo deshace todo.

  Solo escribe bajo `HKCU\Software\Classes` (el usuario actual, sin permisos de administrador).
  El registro guarda la ruta del `.exe`: si lo movés, hay que volver a registrarlo.
- **Órdenes de Windows en el menú de archivos** (7-Zip, Git, Compartir, "Enviar a", Defender...): se leen de la shell y se pintan en el propio menú, con sus submenús, tras las órdenes propias. Se omiten las que el programa ya tiene (Abrir, Cortar, Copiar, Eliminar, Propiedades...). No llevan icono.
- **Arrastrar hacia otros programas**, y **Expulsar** unidades extraíbles (clic derecho en la unidad, con el resto de órdenes de Windows).

## Pruebas

```
cargo test
```

Cubren las operaciones de archivos, los comprimidos, las vistas previas y el control de mpv. Las
pruebas que necesitan mpv o WinRAR se saltan si no están.

## Estructura

| Archivo | Contenido |
|---------|-----------|
| `src/main.rs` | Estado y lógica: pestañas, selección, acciones, diálogos, trabajos en segundo plano |
| `src/ui.rs` | La interfaz en GPUI |
| `src/ops.rs` | Copiar, mover y renombrar sin sobrescribir |
| `src/zips.rs` | ZIP, RAR y 7z como carpetas |
| `src/extras.rs` | Portapapeles, vistas previas, miniaturas, búsqueda y vigilancia de carpetas |
| `src/player.rs` | mpv incrustado en una ventana hija, controlado por una tubería |
| `src/theme.rs` | Colores, tipografía e iconos |
| `src/config.rs` | Configuración: archivo, atajos, comandos propios y qué entradas lleva cada menú |
| `src/ui/settings.rs` | La pantalla de Configuración |
| `src/index.rs` | Índice de nombres de todos los discos para la búsqueda instantánea |
| `src/system.rs`, `src/shellmenu.rs` | Una sola ventana, registro en Windows y órdenes del menú de Windows |

Las pestañas, el orden, la vista y la posición de la ventana se guardan en
`%APPDATA%\Explorador\estado.txt`.

## Rendimiento

Mediciones de la **versión anterior (egui)** contra el Explorador de Windows, mediana de 3 en
Windows 10 con una AMD RX 7600:

| Apertura hasta ver la primera fila | Este | Explorador |
|------------------------------------|------|------------|
| Carpeta con 100 archivos | 238 ms | 413 ms |
| Carpeta con 10.000 archivos | 259 ms | 409 ms |

En memoria, aquella versión usaba unos 100 MB, frente a unos 11–13 MB que añade cada ventana nueva
del Explorador (el proceso `explorer.exe` entero ronda los 90 MB).

En GPUI solo se midió una **ventana mínima** (unos 110 ms y 17 MB), antes de portar la aplicación.
La completa pesará más.

## Sistema de diseño

Todos los colores salen de `Palette` (`src/theme.rs`), que explica al principio el uso de cada
token. En `ui.rs` no se escriben colores sueltos (`0x…`): si hace falta uno nuevo, se añade a la
paleta, en claro y oscuro, junto con su regla de contraste.

`cargo test` incluye `contrastes_minimos`, que falla si algún par rompe los mínimos (WCAG 2.1):

- Texto: 4,5:1 sobre todas las superficies donde se usa.
- Gráficos (barras de progreso y de disco): 3:1 contra su pista.
- Estados: el ratón encima debe distinguirse de su base (≥1,25:1) y la selección más (≥1,6:1).

Todo elemento con menú contextual propio sigue resaltado mientras el menú está abierto, aunque el
ratón ya esté sobre el menú (filas del panel lateral, tarjetas de "Este equipo").

Los menús y campos de `gpui-component` toman sus colores de `theme::apply`, que usa
`Theme::update`; con `global_mut` los menús conservaban los colores por defecto.

## Detalles de GPUI

- GPUI descarta sin avisar un texto cuya primera fuente no tenga el carácter espacio. La fuente de
  iconos Lucide no lo tiene, así que `theme::lucide` antepone un carácter de ancho nulo en Inter y
  baja el dibujo para que quede centrado.
- La ventana de vídeo de mpv es hija de la de GPUI y se ve por encima; por eso no se puede
  desvanecer y aparece cuando termina la animación de entrada.

## Licencias de terceros

- [Inter](https://rsms.me/inter/): SIL Open Font License, en `assets/fonts/LICENSE-Inter.txt`.
- [Lucide](https://lucide.dev): licencia ISC.
- GPUI (cuyos sombreadores compilados están en `build/shaders`) y
  [gpui-component](https://github.com/longbridge/gpui-kit): Apache-2.0.
- mpv y WinRAR son programas aparte, con sus propias licencias.
