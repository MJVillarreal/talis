# Explorador

Explorador de archivos para Windows escrito en Rust, pensado como reemplazo del Explorador de
Windows. El objetivo es que abra mucho más rápido y gaste menos memoria, con una estética cuidada y
animaciones fluidas.

La interfaz está hecha con [GPUI](https://crates.io/crates/gpui), que dibuja en la GPU con
Direct3D 11.

## Estado

El paso de egui a GPUI es reciente:

- La pantalla principal se ve como antes y los 11 tests pasan.
- **Sin probar todavía en GPUI:** menú contextual, diálogos, vista previa, reproductor, vista de
  iconos, arrastrar y soltar y los atajos de teclado.
- **Sin medir todavía** el tiempo de apertura ni la memoria de la aplicación completa en GPUI.

La versión anterior, sobre egui, es el primer commit del historial.

## Funciones

### Navegación
- Pestañas (se cierran con la rueda), historial atrás y adelante, subir de nivel.
- Ruta por tramos que se puede escribir a mano.
- Accesos rápidos y discos en el panel lateral.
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
- `Ctrl+Z` deshace movimientos y cambios de nombre.
- Cambiar varios nombres a la vez con `{n}` (número) y `{nombre}` (nombre actual).
- Arrastrar y soltar dentro del explorador (`Ctrl` copia en vez de mover). Al esperar sobre una
  carpeta, se abre. También se puede soltar desde otros programas; todavía no hacia ellos.
- ZIP, RAR y 7z se abren como carpetas de solo lectura.

### Vista previa (`Espacio`)

| Tipo | Qué muestra |
|------|-------------|
| PNG, JPG, BMP, TIFF, ICO, SVG | La imagen |
| GIF, WebP | La animación (hasta 200 fotogramas) |
| PDF | Las 10 primeras páginas |
| DOCX, PPTX, ODT, ODP | Solo el texto |
| XLSX, XLS, XLSM, XLSB, ODS | Las primeras 100 filas de 3 hojas |
| Vídeo y audio | Reproductor con pausa, línea de tiempo y silencio |
| Texto y código | Los primeros 32 KB. En HTML, además, "Abrir en el navegador" |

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
