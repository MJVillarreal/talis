# Compila los sombreadores HLSL de GPUI con la DLL de Windows, en lugar de fxc.exe (kit de Microsoft).
# Hay que repetirlo si cambia la versión de GPUI:
#   python build/sombreadores.py <registro de cargo>/gpui_renderer_d3d11-X.Y.Z/src/shaders.hlsl build/shaders
import ctypes as c, sys
from pathlib import Path

source = Path(sys.argv[1]).read_bytes()
out = Path(sys.argv[2])
compile_ = c.WinDLL("d3dcompiler_47").D3DCompile
compile_.argtypes = [c.c_char_p, c.c_size_t, c.c_char_p, c.c_void_p, c.c_void_p, c.c_char_p,
                     c.c_char_p, c.c_uint, c.c_uint, c.POINTER(c.c_void_p), c.POINTER(c.c_void_p)]

def blob_bytes(blob):
    table = c.cast(c.cast(blob, c.POINTER(c.c_void_p))[0], c.POINTER(c.c_void_p))
    pointer = c.WINFUNCTYPE(c.c_void_p, c.c_void_p)(table[3])(blob)
    size = c.WINFUNCTYPE(c.c_size_t, c.c_void_p)(table[4])(blob)
    return c.string_at(pointer, size)

for module in ["quad", "opaque_quad", "shadow", "path_tile", "underline",
               "monochrome_sprite", "subpixel_sprite", "polychrome_sprite"]:
    for stage, suffix in [("vertex", "vs"), ("fragment", "ps")]:
        code, errors = c.c_void_p(), c.c_void_p()
        result = compile_(source, len(source), b"shaders.hlsl", None, None,
                          f"{module}_{stage}".encode(), f"{suffix}_4_1".encode(),
                          1 << 15, 0, c.byref(code), c.byref(errors))
        if result < 0:
            sys.exit(f"{module}_{stage}: {blob_bytes(errors).decode() if errors else hex(result)}")
        (out / f"{module}_{suffix}.cso").write_bytes(blob_bytes(code))
print("ok")
