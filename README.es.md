<p align="center">
  <a href="README.md">English</a> |
  <b>Español</b>
</p>

<img alt="Talis: programas de escritorio pequeños y rápidos escritos en Rust, con un mismo aspecto sereno en todos" src="docs/banner.svg" width="100%">

<p align="center">
  <b>Programas de escritorio pequeños y rápidos escritos en Rust,<br>con un mismo aspecto sereno en todos.</b><br>
  Sin cuentas, sin anuncios y sin enviar nada a ningún lado. Licencia MIT, cada línea se puede leer.
</p>

<p align="center">
  <a href="https://github.com/juanigarciadev/talis/releases?q=files-v"><img alt="Última versión de Talis Files" src="https://img.shields.io/github/v/release/juanigarciadev/talis?filter=files-v*&label=Talis%20Files&labelColor=232326&color=0a64c8"></a>
  <a href="https://github.com/juanigarciadev/talis/releases?q=shot-v"><img alt="Última versión de Talis Shot" src="https://img.shields.io/github/v/release/juanigarciadev/talis?filter=shot-v*&label=Talis%20Shot&labelColor=232326&color=0a64c8"></a>
  <a href="https://github.com/juanigarciadev/talis/releases?q=replay-v"><img alt="Última versión de Talis Replay" src="https://img.shields.io/github/v/release/juanigarciadev/talis?filter=replay-v*&label=Talis%20Replay&labelColor=232326&color=0a64c8"></a>
  <img alt="Windows 10 en adelante" src="https://img.shields.io/badge/Windows-10_en_adelante-3d3d44?labelColor=232326">
  <a href="#linux-en-desarrollo"><img alt="Linux, en desarrollo" src="https://img.shields.io/badge/Linux-en_desarrollo-3d3d44?labelColor=232326"></a>
  <img alt="Hecho en Rust" src="https://img.shields.io/badge/Rust-GPUI-3d3d44?labelColor=232326">
  <a href="LICENSE"><img alt="Licencia MIT" src="https://img.shields.io/badge/licencia-MIT-3d3d44?labelColor=232326"></a>
</p>

<p align="center">
  <a href="https://github.com/juanigarciadev/talis/releases/download/hub-v0.3.0/Talis.exe"><img alt="Descargar Talis, el centro portátil" src="https://img.shields.io/badge/Descargar_Talis-0A64C8?style=for-the-badge&logo=windows11&logoColor=white"></a>
  <a href="https://github.com/juanigarciadev/talis/releases/download/files-v0.4.1/TalisFiles-Setup.exe"><img alt="Descargar Talis Files" src="https://img.shields.io/badge/Talis_Files-232326?style=for-the-badge"></a>
  <a href="https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/TalisShot-Setup.exe"><img alt="Descargar Talis Shot" src="https://img.shields.io/badge/Talis_Shot-232326?style=for-the-badge"></a>
  <a href="https://github.com/juanigarciadev/talis/releases/download/replay-v0.1.5/TalisReplay-Setup.exe"><img alt="Descargar Talis Replay" src="https://img.shields.io/badge/Talis_Replay-232326?style=for-the-badge"></a>
</p>

> [!IMPORTANT]
> **Descargá Talis solo desde las [Releases](https://github.com/juanigarciadev/talis/releases) de este repositorio.**
> Un instalador ofrecido en otro lado no es de este proyecto. Cada archivo de una release está firmado, y los
> programas solo instalan una actualización cuya firma sea válida: mirá [Verificar tu instalador](#verificar-tu-instalador).

> [!NOTE]
> Los instaladores todavía no tienen un certificado de firma de código, así que Windows o tu antivirus pueden
> avisarte la primera vez (**Más información, y luego Ejecutar de todas formas**). Cada release enlaza su análisis de VirusTotal.

<img alt="Talis Files con su tema oscuro, mostrando una carpeta en la lista con detalles" src="docs/files-list.png" width="100%">

<sub>Talis Files con su tema oscuro por defecto (en Configuración, Apariencia, se elige uno más claro o más negro).</sub>

<p align="center"><img alt="Talis Launcher buscando dis: Discord, dos ajustes de Windows y el Liberador de espacio en disco" src="docs/launcher.png" width="520"></p>

<sub>Talis Launcher (`Win+Alt+Space`): programas, archivos y ajustes de Windows desde una sola caja.</sub>

## Programas

| Programa | Qué es | Funciona en | Descargar |
|----------|--------|-------------|-----------|
| **[Talis Shot](apps/shot/README.md)** | Capturas de pantalla sobre las que se puede dibujar: flechas, cajas, elipses, círculos numerados, texto, y pixelar o desenfocar lo que no debe verse. | Windows 10 en adelante. Linux (KDE Plasma): en desarrollo | **[Descargar](https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/TalisShot-Setup.exe)** · [Más info](apps/shot/README.md) |
| **[Talis Files](apps/files/README.md)** | Un explorador de archivos que reemplaza al de Windows, con pestañas, vistas previas, búsqueda instantánea y un lanzador. | Windows 10 en adelante. Linux (KDE Plasma): en desarrollo | **[Descargar](https://github.com/juanigarciadev/talis/releases/download/files-v0.4.1/TalisFiles-Setup.exe)** · [Más info](apps/files/README.md) |
| **[Talis Replay](apps/replay/README.md)** | Guarda lo que acaba de pasar en la pantalla. La PC, Discord y el micrófono quedan separados, así que podés [sacar uno después de guardar](#talis-replay-arreglá-el-sonido-después-del-clip). | Windows 10 (2004) en adelante, con una placa de video que codifique H.264 | **[Descargar](https://github.com/juanigarciadev/talis/releases/download/replay-v0.1.5/TalisReplay-Setup.exe)** · [Más info](apps/replay/README.md) |
| **[Talis Notes](apps/notes/README.md)** | Notas en markdown o texto plano, como archivos comunes, con enlaces entre ellas. | Windows 10 en adelante. Linux (KDE Plasma): en desarrollo | **[Descargar](https://github.com/juanigarciadev/talis/releases/download/notes-v0.1.1/TalisNotes-Setup.exe)** · [Más info](apps/notes/README.md) |

### Descargas portables y para Linux

Los mismos programas sin instalador: el `.zip` de Windows corre desde cualquier carpeta y no toca nada más. En Linux, el
programa solo se instala para tu usuario con `./TalisFiles-linux-x86_64 --setup` (sin permisos de administrador) y es de
donde se actualizan; el `.tar.gz` es lo mismo con su ícono y su entrada de menú; el `.deb` y el `.rpm` son paquetes del sistema (Debian y Ubuntu, Fedora) y el AppImage
corre en cualquier distribución. Todos los archivos están firmados, igual que los instaladores.

| Programa | Windows (portable) | Linux (programa solo) | Linux (portable) | Debian y Ubuntu | Fedora | Cualquier distribución |
|---|---|---|---|---|---|---|
| **Talis Files** | [.zip](https://github.com/juanigarciadev/talis/releases/download/files-v0.4.1/TalisFiles-0.4.0-windows-portable.zip) | [TalisFiles-linux-x86_64](https://github.com/juanigarciadev/talis/releases/download/files-v0.4.1/TalisFiles-linux-x86_64) | [.tar.gz](https://github.com/juanigarciadev/talis/releases/download/files-v0.4.1/TalisFiles-0.4.0-linux-x86_64.tar.gz) | [.deb](https://github.com/juanigarciadev/talis/releases/download/files-v0.4.1/talis-files_0.4.0_amd64.deb) | [.rpm](https://github.com/juanigarciadev/talis/releases/download/files-v0.4.1/talis-files-0.4.0-1.x86_64.rpm) | [AppImage](https://github.com/juanigarciadev/talis/releases/download/files-v0.4.1/TalisFiles-0.4.0-x86_64.AppImage) |
| **Talis Shot** | [.zip](https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/TalisShot-0.2.0-windows-portable.zip) | [TalisShot-linux-x86_64](https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/TalisShot-linux-x86_64) | [.tar.gz](https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/TalisShot-0.2.0-linux-x86_64.tar.gz) | [.deb](https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/talis-shot_0.2.0_amd64.deb) | [.rpm](https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/talis-shot-0.2.0-1.x86_64.rpm) | [AppImage](https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/TalisShot-0.2.0-x86_64.AppImage) |
| **Talis Notes** | [.zip](https://github.com/juanigarciadev/talis/releases/download/notes-v0.1.1/TalisNotes-0.1.1-windows-portable.zip) | [TalisNotes-linux-x86_64](https://github.com/juanigarciadev/talis/releases/download/notes-v0.1.1/TalisNotes-linux-x86_64) | [.tar.gz](https://github.com/juanigarciadev/talis/releases/download/notes-v0.1.1/TalisNotes-0.1.1-linux-x86_64.tar.gz) | [.deb](https://github.com/juanigarciadev/talis/releases/download/notes-v0.1.1/talis-notes_0.1.1_amd64.deb) | [.rpm](https://github.com/juanigarciadev/talis/releases/download/notes-v0.1.1/talis-notes-0.1.1-1.x86_64.rpm) | [AppImage](https://github.com/juanigarciadev/talis/releases/download/notes-v0.1.1/TalisNotes-0.1.1-x86_64.AppImage) |
| **Talis** | [.zip](https://github.com/juanigarciadev/talis/releases/download/hub-v0.3.0/Talis-0.3.0-windows-portable.zip) | [Talis-linux-x86_64](https://github.com/juanigarciadev/talis/releases/download/hub-v0.3.0/Talis-linux-x86_64) | [.tar.gz](https://github.com/juanigarciadev/talis/releases/download/hub-v0.3.0/Talis-0.3.0-linux-x86_64.tar.gz) | [.deb](https://github.com/juanigarciadev/talis/releases/download/hub-v0.3.0/talis_0.3.0_amd64.deb) | [.rpm](https://github.com/juanigarciadev/talis/releases/download/hub-v0.3.0/talis-0.3.0-1.x86_64.rpm) | [AppImage](https://github.com/juanigarciadev/talis/releases/download/hub-v0.3.0/Talis-0.3.0-x86_64.AppImage) |

Linux está **en desarrollo**: mirá [más abajo](#linux-en-desarrollo).

## De un vistazo

<table>
  <tr>
    <td align="center" width="25%"><h3>9×</h3>más rápido en abrir una carpeta, en segundo plano<br><sub>31 ms, el Explorador: 279 ms (2,2× desde cero: 125 ms)</sub></td>
    <td align="center" width="25%"><h3>7×</h3>más rápido en mostrar la carpeta, listo para usar<br><sub>72 ms en segundo plano, el Explorador: 526 ms (2,6× desde cero: 199 ms)</sub></td>
    <td align="center" width="25%"><h3>8,2×</h3>más rápido copiando 10.000 archivos pequeños<br><sub>1,9 s, el motor del Explorador: 15,5 s</sub></td>
    <td align="center" width="25%"><h3>5 a 45 ms</h3>para buscar entre 1,3 millones de nombres<br><sub>el índice carga en 57 ms</sub></td>
  </tr>
</table>

<img alt="Copiar 10.000 archivos pequeños de C: a D:, en segundos: robocopy con 16 hilos 1,89, Talis Files 1,89, Copy-Item 4,35, robocopy 4,86, el motor del Explorador de Windows 15,46" src="docs/copy.svg" width="100%">

<details>
<summary><b>Todas las mediciones y cómo se tomaron</b></summary>

Windows 10 con un Ryzen 5 5600G, una prueba a la vez y sin nada más trabajando. Memoria en uso: 57 a 65 MB, y unos
42 MB mientras espera en segundo plano.

| Tiempo hasta que la ventana de una carpeta es visible (mediana de 10) | Talis Files |
|---|--:|
| Desde cero (un proceso nuevo cada vez) | 125 ms (2,2× más rápido que el Explorador) |
| En segundo plano (opcional) | **31 ms** (9× más rápido que el Explorador) |
| Explorador de Windows, siempre en marcha | 279 ms |

| Tiempo hasta que la lista deja de cambiar, «listo para usar» (mediana de 8) | Talis Files |
|---|--:|
| Desde cero | 199 ms (2,6× más rápido que el Explorador) |
| En segundo plano (opcional) | **72 ms** (7× más rápido que el Explorador) |
| Explorador de Windows, siempre en marcha | 526 ms |


| Copiar de C: a D: (un SSD NVMe) | Talis Files | Motor del Explorador | robocopy | robocopy, 16 hilos | PowerShell Copy-Item |
|---|--:|--:|--:|--:|--:|
| 10.000 archivos pequeños (40 MB) | **1,89 s** | 15,46 s (8,2×) | 4,86 s (2,6×) | 1,89 s | 4,35 s (2,3×) |
| 100 archivos de 20 MB (2 GB) | **3,74 s** | 4,07 s (1,1×) | 3,81 s | 3,65 s | 3,83 s |
| Un archivo de 2 GB | **0,86 s** | 0,98 s (1,1×) | 1,02 s | 0,99 s | 0,87 s |

Mediana de tres corridas, con los archivos ya en la caché de Windows. El número entre paréntesis es cuántas veces más
lenta fue esa herramienta que Talis Files. «Motor del Explorador» es el que usa el Explorador para copiar, manejado
con el objeto de shell de Windows y no con la ventana. Las dos tablas son de la versión actual y se tomaron igual para los tres: desde el momento de lanzar, hasta que la
ventana existe (primera tabla) y hasta que lo que muestra deja de cambiar (segunda tabla, capturando la ventana una y
otra vez, con una resolución de unos 25 ms).

Una lectura honesta: con archivos grandes todas las herramientas dependen del disco y empatan. Con muchos archivos
pequeños Talis Files copia varios a la vez y iguala a robocopy con 16 hilos. Antes de agregarlo (copiaba un archivo
por vez) la misma prueba tardaba 3,98 s, el doble. La velocidad de un archivo grande, o de pocos, es la del disco y
ningún programa la mejora.

</details>

## Talis Replay: arreglá el sonido después del clip

Una jugada buenísima con alguien hablando encima, o tu micrófono captando lo que no debía: con el sonido mezclado en
una sola pista, el clip se pierde. Replay guarda **el sonido de la PC, Discord y tu micrófono en pistas separadas**,
así que decidís qué se escucha **después** de guardar.

1. Apretá **Ctrl+Alt+S** para quedarte con los últimos segundos.
2. En el clip, abrí **⋯ → Editar** y ajustá el volumen de cada sonido o apagá lo que no quieras: sonido de la PC, Discord, micrófono. Escuchás cómo
   queda mientras tanto, y ahí mismo podés recortar el clip.
3. **Guardar copia.** El original queda como estaba, y la imagen se copia tal cual, sin perder calidad.

El clip se reproduce en cualquier lado con todo mezclado, y un editor de video además encuentra cada pista por
separado. Las pistas separadas vienen activadas; Discord tiene la suya cuando está abierto mientras grabás.

También graba a pedido con pausa, comprime un clip para que entre en Discord y graba cualquiera de tus monitores. Más en [su README](apps/replay/README.md).

**[Talis](apps/hub/README.md)** es un programa portátil que instala y actualiza a los otros. [Más info](apps/hub/README.md).

## Linux (en desarrollo)

Talis Hub, Notes, Files y Shot ya funcionan en Linux, probados solo en **KDE Plasma con Wayland**. Se publican en
cada release como [descargas portables y para Linux](#descargas-portables-y-para-linux), o se compilan desde el código
y cada programa tiene su instalador (`talis-files --setup`, `talis-shot --setup`, `talis-notes --setup`). Replay
todavía no funciona ahí.

- **Files:** el lanzador con la tecla Super, el ícono junto al reloj, ubicaciones de red (carpetas compartidas, SFTP y
  WebDAV a través de KDE) y vista previa de video y sonido (necesita `ffmpeg`).
- **Shot:** las mismas marcas que en Windows, con Impr Pant tomada del programa que la tenga y devuelta al apagar la
  opción. La selección puede abarcar varios monitores.
- Lo que falta, sobre todo **los atajos globales y el lanzador en escritorios que no sean Plasma**, está en el README de
  [Talis Shot](apps/shot/README.md#linux-in-progress) y en el de [Talis Files](apps/files/README.md#linux-in-progress), en inglés.

## Hoja de ruta

Ideas para más adelante, sin orden. Lo de cada programa está en su propio README, y la lista completa del proyecto
(Linux y macOS, entre otras) en el [README en inglés](README.md#roadmap).

## Instalar

1. Pulsá **Descargar** junto al programa que quieras: baja el instalador de su versión más nueva. **Más info** abre el
   README de ese programa.
2. Ejecutalo, elegí tus opciones y pulsá **Instalar**. Cada opción se puede cambiar después desde dentro del programa
   (sus Ajustes, o el menú de su ícono), sin volver a abrir el instalador.

Las versiones anteriores están en [Releases](https://github.com/juanigarciadev/talis/releases). Cada programa se
actualiza solo desde entonces y se desinstala desde *Aplicaciones instaladas* de Windows.

### Verificar tu instalador

Para comprobar que un instalador es el publicado acá, ejecutá en PowerShell:

```powershell
Get-FileHash .\TalisFiles-Setup.exe
```

El `Hash` que muestra debe ser igual al `sha256` que aparece junto a ese archivo en su
[release](https://github.com/juanigarciadev/talis/releases). Si difiere, no lo ejecutes.

Cada release trae además una firma `.minisig` junto al instalador, hecha con una clave que solo tiene quien
mantiene el proyecto (la mitad pública está en [`shared/src/update.rs`](shared/src/update.rs)). Los programas la
comprueban antes de instalar una actualización. Para comprobarla a mano, con [minisign](https://jedisct1.github.io/minisign/):

```powershell
minisign -Vm .\TalisFiles-Setup.exe -P RWRNVVm7bs+edPvyS0nENPz8ELTvNERWS7312Wh2HD04uNSdKbih90o3
```

Cómo informar de un problema y qué cambian los programas en tu sistema está en la [política de seguridad](SECURITY.md).

## Compilar y contribuir

Las instrucciones para compilar están en el [README en inglés](README.md#building-from-source), y cómo colaborar
en [CONTRIBUTING.md](CONTRIBUTING.md). El aspecto (colores, tipografía, tamaños, movimiento) se describe en [DESIGN.md](DESIGN.md).

## Licencia

[MIT](LICENSE).
