# Talis Files

Explorador de archivos para Windows escrito en Rust, pensado como reemplazo del Explorador de
Windows. El objetivo es que abra mucho más rápido y gaste menos memoria, con una estética cuidada y
animaciones fluidas.

La interfaz está hecha con [GPUI](https://crates.io/crates/gpui), que dibuja en la GPU con
Direct3D 11.

## Estado

La aplicación está hecha con GPUI; la versión anterior, sobre egui, es el primer commit del historial.
Las pruebas automáticas (`cargo test --release`) cubren la lógica; la interfaz se prueba a mano.

## Funciones

### Navegación
- Pestañas (se cierran con la rueda; arrastrándolas cambian de sitio y, soltadas fuera de la ventana, se abren en
  una nueva), historial atrás y adelante, subir de nivel.
- **Recientes**, en el panel lateral: los últimos archivos abiertos, también desde otros programas. Se quita con clic derecho
  y vuelve desde el clic derecho en "Favoritos".
- **Agrupar por** tipo, fecha o tamaño (clic derecho en el hueco; solo en la vista de lista).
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
  carpeta, se abre. También se puede arrastrar desde y hacia otros programas.
- ZIP, RAR, 7z, TAR, TAR.GZ y GZ se abren como carpetas de solo lectura. Se comprime en ZIP, 7z, TAR y TAR.GZ.
- En OneDrive cada archivo dice dónde está (solo en la nube, descargado o siempre en el equipo) y de lo que está
  solo en la nube no se hacen miniaturas, para no descargarlo. Sin OneDrive no se ve nada de esto.

### Convertir imágenes
Con clic derecho sobre una o varias imágenes, **Convertir a** JPEG, PNG o WebP (sin pérdida). La copia queda al
lado, sin pisar nada.

### Etiquetas
Clic derecho → **Etiqueta** pone un punto de color (rojo, naranja, verde, azul o violeta). Las que estén en uso salen en el panel lateral; al pulsar una
se ve todo lo que la lleva. Se guardan en `%APPDATA%\Talis Files\etiquetas.txt`; lo que se mueva fuera del
explorador la pierde.

### Git
Dentro de un repositorio, cada archivo o carpeta con cambios lleva su marca (Nuevo, Modificado, Preparado o
Conflicto). Usa el `git` instalado, se ve en la vista de lista y en un repositorio sin cambios no aparece nada.

### Búsqueda en todo el equipo
- El selector **Aquí / Equipo** de la caja de búsqueda (o `Ctrl+Mayús+F`) busca en todos los discos fijos
  mientras escribes, con un índice de nombres en memoria. Se guarda en
  `%LOCALAPPDATA%\Talis Files\indice.bin`, así la vez siguiente responde al momento. Se arma recién en la primera búsqueda en todo el
  equipo (unos segundos; unos 55 MB por 1,3 millones de archivos), así que abrir el explorador no cuesta nada.
  Se refresca cada 15 minutos; lo creado o renombrado entre medias sale al momento.
- Varias palabras: todas deben aparecer en el nombre, sin distinguir mayúsculas. Una palabra con `\` se
  busca en la ruta (`program files\micro`).
- Se puede desactivar en Configuración. No necesita permisos de administrador.

### Talis Launcher (`Win+Alt+Espacio`)
- Una barra flotante para buscar y abrir programas, también los de la Microsoft Store. Flechas para
  elegir, `Intro` para abrir, `Esc` o clic fuera para cerrar.
- Con `→` pasa a **Archivos** (todo el equipo) y con `←` vuelve. El índice de archivos se arma la primera vez
  que se pide y se queda; lo que se crea después sale al momento.
- Queda en segundo plano y arranca con la sesión (`--lanzador`). Se activa al instalar y se cambia en Configuración.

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
| `Ctrl+Shift+F` / `Ctrl+Shift+S` | Buscar en todo el equipo / vista dividida |
| `Ctrl+H` / `Ctrl+Shift+C` | Ver ocultos / copiar ruta |
| `Ctrl+,` | Configuración |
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
5. `cargo build --release` (queda en `target\release\talis-files.exe`).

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
guarda en `%APPDATA%\Talis Files\config.toml`, un archivo de texto que también se puede editar a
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

- **Una sola ventana.** Abrir el programa de nuevo (o `talis-files.exe D:\fotos`) reutiliza la ventana
  que ya está abierta y abre la carpeta en una pestaña nueva. `--nueva-ventana` fuerza una aparte.
- **Instalar:** `talis-files.exe --instalar` lo copia a `%LOCALAPPDATA%\Programs\Talis Files` y lo añade al menú
  Inicio. El explorador predeterminado y Talis Launcher quedan como estuvieran (de cero, activados). Para actualizar, repetirlo con el `.exe` nuevo. `--desinstalar` lo quita.
- **"Abrir en Talis Files"** en el menú de carpetas, fondos de carpeta y discos de Windows. No se instala
  solo; se pide, y se puede quitar:
  - `talis-files.exe --registrar`: añade la entrada al menú.
  - `talis-files.exe --predeterminado`: además la pone como acción por defecto de carpetas y discos, y hace que `Win+E` abra este programa.
  - `talis-files.exe --quitar-registro`: lo deshace todo.

  Solo escribe bajo `HKCU\Software\Classes` (el usuario actual, sin permisos de administrador).
  El registro guarda la ruta del `.exe`: si lo movés, hay que volver a registrarlo.
- **Órdenes de Windows en el menú de archivos** (7-Zip, Git, Compartir, "Enviar a", Defender...): se leen de la shell y se pintan en el propio menú, con sus submenús, tras las órdenes propias. Se omiten las que el programa ya tiene (Abrir, Cortar, Copiar, Eliminar, Propiedades...). No llevan icono.
- **Arrastrar hacia otros programas**, y **Expulsar** unidades extraíbles (clic derecho en la unidad, con el resto de órdenes de Windows).

## Versiones y actualizaciones

La versión es la de `Cargo.toml`. `./publicar.sh 0.2.0` la sube, compila, prueba y publica una release en
GitHub con `TalisFiles-Setup.exe`. La aplicación instalada la consulta al abrirse y, si es mayor, muestra
**Actualizar** abajo a la izquierda: descarga, comprueba el SHA-256, instala y se reabre. Necesita que el
repositorio sea público.

`TalisFiles-Setup.exe` es el mismo programa: abierto a mano, muestra el instalador, donde se elige si
queda como explorador predeterminado y si se activa Talis Launcher. No va firmado, así que Windows
avisa la primera vez. No incluye mpv (sin él no hay vista previa de vídeo ni audio).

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
| `src/recycle.rs` | La papelera |
| `src/git.rs` | Estado de Git de cada entrada |
| `src/tags.rs` | Etiquetas de color |
| `src/recent.rs` | Archivos recientes de Windows |
| `src/cloud.rs` | Estado de lo que está en OneDrive |
| `src/launcher.rs` | El lanzador |
| `src/setup.rs` | La ventana del instalador (sirve para cualquier programa de la suite) |
| `src/zips.rs` | Comprimidos como carpetas, extraer y comprimir |
| `src/extras.rs` | Portapapeles, vistas previas, miniaturas, búsqueda y vigilancia de carpetas |
| `src/player.rs` | mpv incrustado en una ventana hija, controlado por una tubería |
| `src/theme.rs` | Colores, tipografía e iconos |
| `src/config.rs` | Configuración: archivo, atajos, comandos propios y qué entradas lleva cada menú |
| `src/ui/settings.rs` | La pantalla de Configuración |
| `src/index.rs` | Índice de nombres de todos los discos para la búsqueda instantánea |
| `src/system.rs`, `src/shellmenu.rs` | Una sola ventana, registro en Windows y órdenes del menú de Windows |

Las pestañas, el orden, la vista y la posición de la ventana se guardan en
`%APPDATA%\Talis Files\estado.txt`.

## Rendimiento

Medido en Windows 10 con un Ryzen 5 5600G, contra el Explorador de Windows:

| | Este | Explorador |
|---|------|------------|
| Ventana visible | unos 125 ms | 260-280 ms |
| Lista para usar | 217 ms | 315-327 ms |

Memoria: entre 57 y 65 MB. El índice de 1,3 millones de nombres se carga del disco en 57 ms y responde en
5-45 ms.

## Diseño

Colores, medidas, componentes y movimiento: [DESIGN.md](DESIGN.md).

## Detalles de GPUI

- GPUI descarta sin avisar un texto cuya primera fuente no tenga el carácter espacio. La fuente de
  iconos Lucide no lo tiene, así que `theme::lucide` antepone un carácter de ancho nulo en Inter y
  baja el dibujo para que quede centrado.
- La ventana de vídeo de mpv es hija de la de GPUI y se ve por encima; por eso no se puede
  desvanecer y aparece cuando termina la animación de entrada.

## Licencia

[MIT](LICENSE).

## Licencias de terceros

- [Inter](https://rsms.me/inter/): SIL Open Font License, en `assets/fonts/LICENSE-Inter.txt`.
- [Lucide](https://lucide.dev): licencia ISC.
- GPUI (cuyos sombreadores compilados están en `build/shaders`) y
  [gpui-component](https://github.com/longbridge/gpui-kit): Apache-2.0.
- mpv y WinRAR son programas aparte, con sus propias licencias.
