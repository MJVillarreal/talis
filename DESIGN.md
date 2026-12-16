# Sistema de diseño

Sobrio y al estilo de Apple: superficies neutras, un solo acento azul, esquinas redondeadas, sin adornos y
con animaciones cortas. Lo que sigue describe lo que hay en el código; si se cambia algo, se cambia aquí.

## Reglas

1. **Ningún color suelto en la interfaz.** Todo sale de `Palette` (`src/theme.rs`), en claro y oscuro.
2. **Contraste comprobado.** `contrastes_minimos` (en `cargo test`) falla si un par no llega: texto 4,5:1,
   gráficos 3:1, ratón encima ≥1,25:1 y selección ≥1,6:1 sobre su base.
3. **Lo que se pulsa se nota:** `hover` al pasar el ratón; mientras su menú contextual está abierto, sigue
   resaltado.
4. **Lo que se pulsa tiene nombre:** `Role::Button` y `aria_label`; un botón solo con icono, además, descripción.
5. **Se respeta "sin animaciones"** (de Windows o de la configuración): la duración pasa a 0.

## Color

| Token | Oscuro | Claro | Uso |
|-------|--------|-------|-----|
| `surface` | `#1c1c1e` | `#ffffff` | Contenido y barras |
| `chrome` | `#252527` | `#f2f2f7` | Panel lateral, pestañas, menús |
| `field` | `#303033` | `#e6e6ec` | Campos y tarjetas |
| `track` | `#101012` | `#c0c0c8` | Fondo de una barra de progreso |
| `hover` | `#3a3a3c` | `#d8d8da` | Ratón encima |
| `selected` | `#4c4c4e` | `#bebec0` | Elegido en paneles, barras y menús |
| `line` | `#38383c` | `#d2d2d8` | Bordes y separadores |
| `text` | `#f2f2f7` | `#1c1c1e` | Texto |
| `dim` | `#a8a8b0` | `#5a5a62` | Texto secundario |
| `accent` | `#0a64c8` | `#0a64c8` | Archivos seleccionados (con `on_accent`) y barras |
| `accent_text` | `#4aa3ff` | `#0a64c8` | Acento como texto, icono o línea |
| `on_accent` | `#ffffff` | `#ffffff` | Texto sobre `accent` |
| `danger` | `#ff5a50` | `#c8102e` | Acciones destructivas y errores |
| `danger_fill` | `#c42b1c` | `#c42b1c` | Fondo del botón de cerrar ventana |
| `git_staged` | `#8ab8ff` | `#1a55b0` | Git: preparado |
| `git_new` | `#5fd39a` | `#0d5e36` | Git: nuevo |
| `git_modified` | `#f0ac4c` | `#7a4700` | Git: modificado |
| `git_conflict` | `#ff8a80` | `#a00d24` | Git: conflicto |

**Etiquetas** (`tags::COLORS`, iguales en los dos temas): rojo `#E5484D`, naranja `#C96A1A`, verde `#259462`,
azul `#4A80E8`, violeta `#9D6CE8`.

Fuera de la paleta a propósito: los dibujos de carpeta y archivo (`theme.rs`), que son ilustraciones.

## Letra

Inter (Regular, Medium, SemiBold), incluida en el programa. Los iconos son Lucide.

| Tamaño | Uso |
|--------|-----|
| 20 SemiBold | Título de Configuración |
| 13,5 | Texto general (base del tema) |
| 12,5 | Botones con texto y texto de apoyo |
| 11,5 | Datos secundarios y atajos en los menús (al 60 %) |
| 10,5 | Marca de Git |

## Medidas

| | Valor |
|---|---|
| Radio normal (botones, filas, campos) | 8 |
| Radio grande (contenedores) | 12 |
| Lanzador: barra y panel / filas | 16 / 10 |
| Fila de la lista de archivos | 34 |
| Panel lateral: ancho / fila | 216 / 30 |
| Botón de icono | 32 × 30, icono de 16 |
| Botón con texto | 30 de alto (28 en Configuración) |
| Caja de búsqueda | 250 × 32 |
| Lanzador | 620 de ancho, barra de 58, filas de 46, 10 de separación |

Sin sombras en la ventana principal (`theme.shadow = false`); el lanzador, que flota solo, sí las lleva.

## Componentes

Reutilizar antes de crear:

| Componente | Función | Notas |
|------------|---------|-------|
| Botón de icono | `icon_button` (`ui.rs`) | Deshabilitado al 35 % |
| Botón con texto | `pill` (`ui.rs`), `small_button` (`settings.rs`) | |
| Fila de menú | `menu_item`, `menu_item_colored` (`ui.rs`) | Icono de 15, 12 de separación, atajo a la derecha |
| Orden de Windows en el menú | `shell_item` (`ui.rs`) | Icono de 15, 8 de separación |
| Punto de etiqueta | `tag_dot` (`ui.rs`) | 8 × 8 |
| Pestaña | en `title_bar` (`ui.rs`) | Inactiva `field`, con el ratón `hover`, actual `selected` |
| Marca de OneDrive | `cloud_mark` (`ui.rs`) | Icono de 13: nube, visto o doble visto |
| Título de grupo | en `detail_rows` (`ui.rs`) | Alto de fila, 12,5 SemiBold en `accent_text` |
| Icono de carpeta, archivo, disco | `theme::icon` | |
| Instalador | `setup::run` con un `Product` (`setup.rs`) | 460 × 560; insignia de 84, filas de opción con radio 12, botón principal de 40. Para toda la suite |

**Menús:** el icono va a la izquierda del texto; las destructivas, en `danger`. Los desplegables no admiten
dibujar su fila: su icono es un SVG incluido en `ui.rs` (`IMAGE_ICON`, `TAG_ICON`, `ARCHIVE_ICON`, `GROUP_ICON`), porque el paquete de
iconos de la librería no los trae todos y una ruta que falta se ve como un hueco.

## Movimiento

La base son **180 ms**, con salida suave (`1 - (1-t)³`).

| Qué | Duración |
|-----|----------|
| Lanzador (entrar, crecer, cambiar de modo) | base |
| Diálogos | 1,3 × base |
| Cambio de carpeta y cierre de un panel | 1,4 × base |
| Reordenar favoritos | 200 ms |

Al abrir la ventana no se anima la lista. Un mensaje que no cambia (p. ej. "Sin resultados") no se vuelve a
animar.
