"""Genera assets/talis-files.ico: la insignia del instalador (acento, esquinas redondeadas y folder-open de Lucide).

    python -I build/icono.py <ruta a lucide.ttf>   (la trae el paquete lucide-icons en ~/.cargo/registry)
"""
import sys
from PIL import Image, ImageDraw, ImageFont

SIDE = 1024
image = Image.new("RGBA", (SIDE, SIDE))
draw = ImageDraw.Draw(image)
draw.rounded_rectangle((0, 0, SIDE - 1, SIDE - 1), radius=SIDE * 20 // 84, fill="#0a64c8")
# Algo más grande que en el instalador, para que se lea a 16 px.
font = ImageFont.truetype(sys.argv[1], int(SIDE * 0.6))
draw.text((SIDE / 2, SIDE / 2), "", font=font, fill="white", anchor="mm")
image = image.resize((256, 256), Image.LANCZOS)
image.save("assets/talis-files.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
image.save(sys.argv[2]) if len(sys.argv) > 2 else None
