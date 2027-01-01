"""Makes native/data/poe2/runes.png from the pictures that build.mjs leaves in out/runes, which Node cannot
decode. The app compares the runes on the screen with it. Needs Pillow. Usage: python src/poe2/runes.py"""
from pathlib import Path

from PIL import Image

TOOL = Path(__file__).parents[2]
# The frame is drawn over the edge of each picture, so only the inner part is compared.
SIZE, EDGE, TILE = 68, 7, 24
# The colour of the page below the runes.
PAGE = (250, 245, 230, 255)

files = sorted((TOOL / 'out/runes').glob('*.dds'), key=lambda file: int(file.stem))
assert [int(file.stem) for file in files] == list(range(len(files)))
sheet = Image.new('L', (TILE, TILE * len(files)))
for index, file in enumerate(files):
    rune = Image.open(file).convert('RGBA').crop((0, 0, SIZE, SIZE))
    page = Image.new('RGBA', rune.size, PAGE)
    page.alpha_composite(rune)
    part = page.convert('L').crop((EDGE, EDGE, SIZE - EDGE, SIZE - EDGE))
    sheet.paste(part.resize((TILE, TILE), Image.Resampling.LANCZOS), (0, TILE * index))
sheet.save(TOOL.parents[1] / 'native/data/poe2/runes.png', optimize=True)
print('runes', len(files))
