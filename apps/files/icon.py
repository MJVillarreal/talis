"""Generates assets/talis-files.ico: the installer badge (accent, rounded corners and Lucide's folder-open).

    cd apps/files && python -I icon.py <path to lucide.ttf>   (the lucide-icons crate ships it in ~/.cargo/registry)
"""
import sys
from PIL import Image, ImageDraw, ImageFont

SIDE = 1024
image = Image.new("RGBA", (SIDE, SIDE))
draw = ImageDraw.Draw(image)
draw.rounded_rectangle((0, 0, SIDE - 1, SIDE - 1), radius=SIDE * 20 // 84, fill="#0a64c8")
# A bit bigger than in the installer, so it reads at 16 px.
font = ImageFont.truetype(sys.argv[1], int(SIDE * 0.6))
draw.text((SIDE / 2, SIDE / 2), chr(0xE247), font=font, fill="white", anchor="mm")
image = image.resize((256, 256), Image.LANCZOS)
image.save("assets/talis-files.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
